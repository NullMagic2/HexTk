//! Module: hex_toolkit.css
//! Purpose: Parse CSS stylesheets and resolve explicit owned CSS node paths.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
pub(crate) use crate::css_image::{
    CssBackgroundBox, CssBackgroundBoxes, CssBackgroundImage, CssBackgroundInk, CssBackgroundSize,
    CssImage, CssImageServices, CssLinearGradient, CssPosition,
};
use crate::css_image::{
    CssBackgroundImageValue, CssBackgroundTexts, CssImageCompute, CssImageSpec, CssLengthContext,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{LogicalRect, PixelRect};
use crate::surface::RgbaPixel;
use crate::widget_paint::{WidgetPaintPadding, WidgetPaintPalette, WidgetPaintStyle};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

pub(crate) type CssError = ToolkitError;

fn css_err(kind: ErrorKind, tag: &'static str) -> CssError {
    ToolkitError::new(ErrorDomain::Style, kind, tag)
}
fn ctx_err() -> CssError { css_err(ErrorKind::InvalidText, "css: invalid context") }
fn syntax_err() -> CssError { css_err(ErrorKind::InvalidText, "css: syntax") }
fn unsup_err() -> CssError { css_err(ErrorKind::Unsupported, "css: unsupported") }
fn limit_err() -> CssError { css_err(ErrorKind::Overflow, "css: limit") }

const MAX_CSS_BOX_SHADOWS: usize = 16;
const CSS_TRANSFORM_MATRIX_COMPONENTS: usize = 6;
const FULL_TURN_DEG: f64 = 360.0;
const RAD_PER_TURN: f64 = 2.0 * std::f64::consts::PI;
const MAX_CSS_LENGTH: u32 = 65_536;
pub(crate) const DEFAULT_CSS_FONT_SIZE: f64 = CSS_INITIAL_FONT_SIZE_POINTS
    * crate::style_values::STYLE_FONT_DEFAULT_DPI
    / crate::style_values::STYLE_FONT_POINTS_PER_INCH;
const BOX_SIDES: usize = 4;
const CORNER_COUNT: usize = 4;
const BORDER_IMAGE_AXES: usize = 2;
const PROPERTY_COUNT: usize = TEXT_SHADOW + 1;
pub(crate) const BUTTON_FLAT_CLASS: &str = "flat";
const PERCENT_SCALE: f64 = 100.0;
const RESOURCE_URI_PREFIX: &str = "resource://";
const CSS_INITIAL_FONT_FAMILY: &str = "Sans";
const CSS_INITIAL_FONT_SIZE_POINTS: f64 = 10.0;

/// Explicit caller state, independent of native pointer/focus discovery.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CssState {
    pub disabled: bool,
    pub hover: bool,
    pub active: bool,
    pub focus: bool,
    pub selected: bool,
    pub checked: bool,
    pub indeterminate: bool,
    pub backdrop: bool,
    pub drop_active: bool,
    pub link: bool,
    pub visited: bool,
    pub dir_ltr: bool,
    pub dir_rtl: bool,
}

/// Explicit zero-based position among the caller's CSS siblings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CssSiblingPosition {
    index: u32,
    count: u32,
}

impl CssSiblingPosition {
    pub fn new(index: u32, count: u32) -> Result<Self, CssError> {
        if index >= count {
            return Err(ctx_err());
        }
        Ok(Self { index, count })
    }
    pub const fn index(self) -> u32 { self.index }
    pub const fn count(self) -> u32 { self.count }
}

/// Owned CSS identity in a root-to-leaf node path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CssNode {
    name: String,
    id: Option<String>,
    classes: Vec<String>,
    state: CssState,
    sibling_position: Option<CssSiblingPosition>,
    siblings: Option<Arc<[CssNode]>>,
}

impl CssNode {
    pub fn new(name: &str, id: Option<&str>, classes: &[&str], state: CssState) -> Result<Self, CssError> {
        let mut node = Self {
            name: owned_identifier(name)?,
            id: id.map(owned_node_id).transpose()?,
            classes: Vec::new(),
            state,
            sibling_position: None,
            siblings: None,
        };
        for class in classes {
            node.add_class(class)?;
        }
        Ok(node)
    }

    pub(crate) fn set_sibling_position(&mut self, position: Option<CssSiblingPosition>) {
        if self.sibling_position != position {
            self.siblings = None;
        }
        self.sibling_position = position;
    }

    pub(crate) fn set_siblings(&mut self, siblings: &[CssNode], index: usize) -> Result<(), CssError> {
        self.set_owned_siblings(siblings.to_vec(), index)
    }

    pub(crate) fn set_owned_siblings(&mut self, mut owned: Vec<CssNode>, index: usize) -> Result<(), CssError> {
        let count = u32::try_from(owned.len()).map_err(|_| ctx_err())?;
        if index >= owned.len() {
            return Err(ctx_err());
        }
        for (pos, node) in owned.iter_mut().enumerate() {
            node.siblings = None;
            node.sibling_position = Some(CssSiblingPosition::new(pos as u32, count)?);
        }
        self.sibling_position = Some(CssSiblingPosition::new(index as u32, count)?);
        self.siblings = Some(owned.into());
        Ok(())
    }

    pub(crate) fn inherit_siblings(&mut self, source: &Self) {
        self.sibling_position = source.sibling_position;
        self.siblings = source.siblings.clone();
    }

    pub fn name(&self) -> &str { &self.name }
    pub fn id(&self) -> Option<&str> { self.id.as_deref() }
    pub(crate) fn set_id(&mut self, id: Option<&str>) -> Result<(), CssError> {
        self.id = id.map(owned_node_id).transpose()?;
        Ok(())
    }
    pub fn classes(&self) -> &[String] { &self.classes }

    pub fn add_class(&mut self, class: &str) -> Result<bool, CssError> {
        if class.contains('\0') {
            return Err(ctx_err());
        }
        if self.classes.iter().any(|c| c == class) {
            return Ok(false);
        }
        self.classes.push(class.to_owned());
        Ok(true)
    }

    pub fn remove_class(&mut self, class: &str) -> bool {
        if let Some(i) = self.classes.iter().position(|c| c == class) {
            self.classes.remove(i);
            true
        } else {
            false
        }
    }

    pub const fn state(&self) -> CssState { self.state }
    pub(crate) fn set_state(&mut self, state: CssState) { self.state = state; }
}

// ---------------------------------------------------------------------------------------------
// Selectors & declarations

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Specificity { ids: u16, classes: u16, names: u16 }

#[derive(Clone, Copy, Debug)]
enum Relation { Child, Descendant, Adjacent, Sibling }

#[derive(Clone, Debug)]
enum Filter {
    Any,
    Name(String),
    Id(String),
    Class(String),
    State(StateFilter),
    Position(PositionFilter),
    Not(Box<Filter>),
}

#[derive(Clone, Copy, Debug)]
enum PositionFilter {
    Forward { a: i32, b: i32 },
    Backward { a: i32, b: i32 },
    Only,
    Sorted,
}

impl PositionFilter {
    fn matches(self, position: Option<CssSiblingPosition>) -> bool {
        let Some(pos) = position else { return false; };
        let (a, b, ord) = match self {
            Self::Only => return pos.count == 1,
            Self::Sorted => return false,
            Self::Forward { a, b } => (a, b, i64::from(pos.index) + 1),
            Self::Backward { a, b } => (a, b, i64::from(pos.count - pos.index)),
        };
        let (delta, a) = (ord - i64::from(b), i64::from(a));
        if a == 0 { delta == 0 } else { delta % a == 0 && delta / a >= 0 }
    }
}

#[derive(Clone, Copy, Debug)]
enum StateFilter {
    Disabled, Hover, Active, Focus, Selected, Checked, Indeterminate,
    Backdrop, DropActive, Link, Visited, DirLtr, DirRtl,
}

impl StateFilter {
    fn matches(self, s: CssState) -> bool {
        match self {
            Self::Disabled => s.disabled,
            Self::Hover => s.hover,
            Self::Active => s.active,
            Self::Focus => s.focus,
            Self::Selected => s.selected,
            Self::Checked => s.checked,
            Self::Indeterminate => s.indeterminate,
            Self::Backdrop => s.backdrop,
            Self::DropActive => s.drop_active,
            Self::Link => s.link,
            Self::Visited => s.visited,
            Self::DirLtr => s.dir_ltr,
            Self::DirRtl => s.dir_rtl,
        }
    }
}

#[derive(Clone, Debug)]
struct Part { name: Option<String>, filters: Vec<Filter>, from_previous: Relation }

#[derive(Clone, Debug)]
struct Selector { parts: Vec<Part>, specificity: Specificity }

#[derive(Clone, Copy, Debug)]
pub(crate) enum PaintColor { Fixed(ProfiledColor), Current, Expr(CssColorRef) }

#[derive(Clone, Copy, Debug)]
enum Declaration {
    Color(PaintColor),
    CaretColor { secondary: bool, value: PaintColor },
    Background(PaintColor),
    BackgroundImage(CssBackgroundImageId),
    BorderImage(CssBorderImageDeclaration),
    BorderImageSource(CssBorderImageValue<Option<CssImageSpecId>>),
    BorderImageSlice(CssBorderImageValue<CssBorderImageSlices>),
    BorderImageWidth(CssBorderImageValue<[CssBorderImageWidthValue; BOX_SIDES]>),
    BorderImageRepeat(CssBorderImageValue<[CssBorderImageRepeat; BORDER_IMAGE_AXES]>),
    Border([PaintColor; BOX_SIDES]),
    BorderSide(Side, PaintColor),
    BorderWidth([CssBorderWidthValue; BOX_SIDES]),
    BorderWidthSide(Side, CssBorderWidthValue),
    BorderStyle([CssBorderStyleValue; BOX_SIDES]),
    BorderStyleSide(Side, CssBorderStyleValue),
    Outline { color: CssOutlineColorValue, width: CssBorderWidthValue, style: CssBorderStyleValue },
    OutlineColor(CssOutlineColorValue),
    OutlineWidth(CssBorderWidthValue),
    OutlineOffset(CssBorderWidthValue),
    OutlineStyle(CssBorderStyleValue),
    OutlineCornerRadius(Corner, CssOutlineRadiusValue),
    OutlineRadii([CssOutlineRadiusValue; CORNER_COUNT]),
    BorderRadius(CssBorderRadii),
    CornerRadius(Corner, CssCornerRadius),
    MinWidth(CssBorderLength),
    MinHeight(CssBorderLength),
    Padding([CssBorderLength; BOX_SIDES]),
    PaddingSide(Side, CssBorderLength),
    Margin([CssBorderLength; BOX_SIDES]),
    MarginSide(Side, CssBorderLength),
    FontSize(CssFontSize),
    Font(CssFontValueId),
    Opacity(Option<f64>),
    Dpi(CssDpiValue),
    IconEffect(Option<CssIconEffect>),
    IconTransform(CssIconTransformId),
    IconSource(CssIconSourceId),
    KeyBindings(CssBindingValueId),
    BoxShadow(CssShadowValueId),
    IconShadow(CssShadowValueId),
    TextShadow(CssShadowValueId),
    Extra(CssExtraId),
}

#[derive(Clone, Copy, Debug)] struct CssFontValueId(usize);
#[derive(Clone, Copy, Debug)] struct CssIconTransformId(usize);
#[derive(Clone, Copy, Debug)] struct CssIconSourceId(usize);
#[derive(Clone, Copy, Debug)] struct CssImageSpecId(usize);
#[derive(Clone, Copy, Debug)] struct CssBackgroundImageId(usize);
#[derive(Clone, Copy, Debug)] pub(crate) struct CssImageUrlId(pub(crate) usize);
#[derive(Clone, Copy, Debug)] struct CssShadowValueId(usize);
#[derive(Clone, Copy, Debug)] struct CssBindingValueId(usize);
#[derive(Clone, Copy, Debug)] struct CssExtraId(usize);

#[derive(Clone, Debug)]
enum CssIconSourceValue { Builtin, None, Image(CssImageSpecId), Inherit }

#[derive(Clone, Debug)]
enum CssIconTransformValue { Operations(Vec<CssIconTransformOperation>), Inherit }

#[derive(Clone, Copy, Debug)]
enum CssIconTransformOperation {
    Matrix(crate::vector_transform::VectorTransform),
    Translate([CssBorderLength; 2]),
    Scale([f64; 2]),
    Rotate(CssTransformAngle),
    Skew([CssTransformAngle; 2]),
    SkewX(CssTransformAngle),
    SkewY(CssTransformAngle),
}

#[derive(Clone, Copy, Debug)]
enum CssTransformAngle { Degrees(f64), Radians(f64), Gradians(f64), Turns(f64) }

impl CssTransformAngle {
    fn degrees(self) -> f64 {
        match self {
            Self::Degrees(v) => v,
            Self::Radians(v) => v * FULL_TURN_DEG / RAD_PER_TURN,
            Self::Gradians(v) => v * 0.9,
            Self::Turns(v) => v * FULL_TURN_DEG,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum CssDpiValue { Number(f64), Initial, Inherit }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssBorderStyle {
    #[default]
    None, Hidden, Solid, Dotted, Dashed, Double, Groove, Ridge, Inset, Outset,
}

impl CssBorderStyle {
    fn suppresses_width(self) -> bool { matches!(self, Self::None | Self::Hidden) }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CssBorderStyles {
    pub top: CssBorderStyle,
    pub right: CssBorderStyle,
    pub bottom: CssBorderStyle,
    pub left: CssBorderStyle,
}

impl CssBorderStyles {
    pub fn sides(self) -> [CssBorderStyle; BOX_SIDES] { [self.top, self.right, self.bottom, self.left] }
    fn from_sides([top, right, bottom, left]: [CssBorderStyle; BOX_SIDES]) -> Self { Self { top, right, bottom, left } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssBorderWidths {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl CssBorderWidths {
    pub fn sides(self) -> [f64; BOX_SIDES] { [self.top, self.right, self.bottom, self.left] }
    fn from_sides([top, right, bottom, left]: [f64; BOX_SIDES]) -> Self { Self { top, right, bottom, left } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssBorderImageSlice { Pixels(f64), Percent(f64) }
impl CssBorderImageSlice {
    pub fn value(self) -> f64 { match self { Self::Pixels(v) | Self::Percent(v) => v } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssBorderImageWidth { Multiplier(f64), Pixels(f64), Percent(f64) }
impl CssBorderImageWidth {
    pub fn value(self) -> f64 { match self { Self::Multiplier(v) | Self::Pixels(v) | Self::Percent(v) => v } }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssBorderImageRepeat { #[default] Stretch, Repeat, Round, Space }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssBorderImageValues {
    pub slices: [CssBorderImageSlice; BOX_SIDES],
    pub widths: [CssBorderImageWidth; BOX_SIDES],
    pub repeat: [CssBorderImageRepeat; BORDER_IMAGE_AXES],
    pub fill: bool,
}

impl Default for CssBorderImageValues {
    fn default() -> Self {
        Self {
            slices: [CssBorderImageSlice::Percent(PERCENT_SCALE); BOX_SIDES],
            widths: [CssBorderImageWidth::Multiplier(1.0); BOX_SIDES],
            repeat: [CssBorderImageRepeat::Stretch; BORDER_IMAGE_AXES],
            fill: false,
        }
    }
}

#[derive(Clone, Copy, Debug)] enum CssBorderImageValue<T> { Value(T), Initial, Inherit }
#[derive(Clone, Copy, Debug)] struct CssBorderImageSlices { sides: [CssBorderImageSlice; BOX_SIDES], fill: bool }
#[derive(Clone, Copy, Debug)] enum CssBorderImageWidthValue { Multiplier(f64), Length(CssBorderLength), Percent(f64) }

#[derive(Clone, Copy, Debug)]
struct CssBorderImageDeclaration {
    source: CssBorderImageValue<Option<CssImageSpecId>>,
    slices: CssBorderImageValue<CssBorderImageSlices>,
    widths: CssBorderImageValue<[CssBorderImageWidthValue; BOX_SIDES]>,
    repeat: CssBorderImageValue<[CssBorderImageRepeat; BORDER_IMAGE_AXES]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CssImageReference { owner: crate::identity::OwnerId, index: usize }

#[derive(Clone, Debug, PartialEq)]
pub enum CssImageSource { Gradient(CssLinearGradient), Url(CssImageReference), Image(CssImage) }

pub(crate) use CssImageSource as CssBorderImageSource;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssIconImageReference { owner: crate::identity::OwnerId, index: usize, color: ProfiledColor }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssIconSource {
    Builtin { foreground: ProfiledColor, background: ProfiledColor },
    Image(CssIconImageReference),
}

impl CssImageSpecId {
    fn resolve(self, input: &CssImageCompute<'_, '_>) -> Result<CssImageSource, CssError> {
        let spec = input.sheet.images.get(self.0).ok_or_else(ctx_err)?;
        if let CssImageSpec::Url(id) = spec {
            return input.sheet.image_reference(*id).map(CssImageSource::Url);
        }
        Ok(match spec.compute(input)? {
            CssImage::Linear(g) => CssImageSource::Gradient(g),
            image => CssImageSource::Image(image),
        })
    }
}

#[derive(Clone, Debug)]
pub struct CssImageUrl {
    url: Arc<str>,
    base: Option<Arc<str>>,
    identity: crate::image::ImageSourceId,
    cache: crate::image::ImageSourceCache,
}

impl CssImageUrl {
    pub(crate) fn begin_load(
        &self,
        namespace: Option<&crate::image::ImageResourceNamespace>,
        options: crate::png::PngDecodeOptions,
    ) -> Result<crate::image::ImageCacheAdmission, crate::image::ImageError> {
        self.cache.begin(self.identity, if self.is_resource() { namespace } else { None }, options)
    }

    pub(crate) fn is_resource(&self) -> bool {
        self.scheme().is_some_and(|s| s.eq_ignore_ascii_case("resource"))
            || self.scheme().is_none()
                && self.base().and_then(css_uri_scheme).is_some_and(|s| s.eq_ignore_ascii_case("resource"))
    }

    pub fn url(&self) -> &str { &self.url }
    pub fn base(&self) -> Option<&str> { self.base.as_deref() }
    pub fn scheme(&self) -> Option<&str> { css_uri_scheme(&self.url) }
}

pub(crate) fn css_uri_scheme(value: &str) -> Option<&str> {
    let scheme = value.split_once(':')?.0;
    let mut bytes = scheme.bytes();
    bytes.next().filter(u8::is_ascii_alphabetic)?;
    bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')).then_some(scheme)
}

pub(crate) struct CssValueTables {
    image_urls: Vec<CssImageUrl>,
    images: Vec<CssImageSpec>,
    background_images: Vec<CssBackgroundImageValue>,
    image_cache: crate::image::ImageSourceCache,
    binding_values: Vec<CssBindingValue>,
    shadow_values: Vec<CssShadowValue>,
    font_values: Vec<CssFontValue>,
    icon_transforms: Vec<CssIconTransformValue>,
    icon_sources: Vec<CssIconSourceValue>,
    colors: CssColorTable,
    defined_colors: Vec<(String, CssColorExpr)>,
    extras: Vec<CssExtraValue>,
    keyframes: Vec<CssKeyframes>,
}

impl Default for CssValueTables {
    fn default() -> Self {
        Self {
            image_urls: Vec::new(),
            images: Vec::new(),
            background_images: Vec::new(),
            image_cache: crate::image::ImageSourceCache::new(),
            binding_values: Vec::new(),
            shadow_values: Vec::new(),
            font_values: Vec::new(),
            icon_transforms: Vec::new(),
            icon_sources: Vec::new(),
            colors: CssColorTable { owner: crate::identity::OwnerId::new(), exprs: RefCell::new(Vec::new()) },
            defined_colors: Vec::new(),
            extras: Vec::new(),
            keyframes: Vec::new(),
        }
    }
}

impl CssValueTables {
    pub(crate) fn colors(&self) -> &CssColorTable { &self.colors }

    pub(crate) fn push_image_url(&mut self, url: String, base: Option<&Arc<str>>) -> CssImageUrlId {
        let relative = css_uri_scheme(&url).is_none() && !url.starts_with('/');
        let base = match base {
            Some(b) => Some(b.clone()),
            None if relative => std::env::current_dir()
                .ok()
                .and_then(|d| crate::file_chooser::FileLocation::from_path(&d).ok())
                .map(|l| Arc::from(format!("{}/", l.uri().trim_end_matches('/')))),
            None => None,
        };
        self.image_urls.push(CssImageUrl {
            url: Arc::from(url),
            base,
            identity: crate::image::ImageSourceId::new(),
            cache: self.image_cache.clone(),
        });
        CssImageUrlId(self.image_urls.len() - 1)
    }

    fn push_image(&mut self, image: CssImageSpec) -> CssImageSpecId {
        self.images.push(image);
        CssImageSpecId(self.images.len() - 1)
    }
}

// ---------------------------------------------------------------------------------------------
// Lengths & calc()

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CssBorderLength {
    Pixels(f64), Points(f64), Picas(f64), Inches(f64), Centimeters(f64),
    Millimeters(f64), Em(f64), Ex(f64), Rem(f64), Calc(CssCalc),
}

const IN_PER_CM: f64 = 0.39370078740157477;
const IN_PER_MM: f64 = 0.039370078740157477;

impl CssBorderLength {
    fn resolve(self, font_size: f64, default_size: f64, dpi: f64) -> Result<f64, CssError> {
        let v = self.resolve_signed(font_size, default_size, dpi)?;
        if v >= 0.0 {
            Ok(v)
        } else if matches!(self, Self::Calc(_)) {
            Ok(0.0)
        } else {
            Err(css_err(ErrorKind::InvalidGeometry, "css: invalid border geometry"))
        }
    }

    fn resolve_signed(self, font_size: f64, default_size: f64, dpi: f64) -> Result<f64, CssError> {
        let pt = dpi / crate::style_values::STYLE_FONT_POINTS_PER_INCH;
        let v = match self {
            Self::Pixels(v) => v,
            Self::Points(v) => v * pt,
            Self::Picas(v) => v * pt * 12.0,
            Self::Inches(v) => v * dpi,
            Self::Centimeters(v) => v * dpi * IN_PER_CM,
            Self::Millimeters(v) => v * dpi * IN_PER_MM,
            Self::Em(v) => v * font_size,
            Self::Ex(v) => v * 0.5 * font_size,
            Self::Rem(v) => v * default_size,
            Self::Calc(c) => c.length_percent(font_size, default_size, dpi)?.pixels,
        };
        if v.is_finite() && v.abs() <= f64::from(MAX_CSS_LENGTH) {
            Ok(v)
        } else {
            Err(css_err(ErrorKind::InvalidGeometry, "css: invalid border geometry"))
        }
    }
}

const CALC_UNITS: [&str; 17] = [
    "px", "pt", "pc", "in", "cm", "mm", "rem", "em", "ex", "%", "deg", "grad", "rad", "turn", "ms", "s", "",
];
const CALC_LEN: std::ops::Range<usize> = 0..9;
const CALC_PCT: usize = 9;
const CALC_ANG: std::ops::Range<usize> = 10..14;
const CALC_TIME: std::ops::Range<usize> = 14..16;
const CALC_NUM: usize = 16;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CssNumberFlags {
    pub length: bool,
    pub percent: bool,
    pub angle: bool,
    pub time: bool,
    pub number: bool,
}

impl CssNumberFlags {
    pub(crate) const LENGTH: Self = Self { length: true, percent: false, angle: false, time: false, number: false };
    pub(crate) const LENGTH_PERCENT: Self = Self { percent: true, ..Self::LENGTH };
    pub(crate) const ANGLE: Self = Self { length: false, percent: false, angle: true, time: false, number: false };
    pub(crate) const TIME: Self = Self { length: false, percent: false, angle: false, time: true, number: false };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssCalc { terms: [f64; 17], used: u32 }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssLengthPercent { pub pixels: f64, pub percent: f64 }

impl CssLengthPercent {
    pub fn resolve(self, reference: f64) -> f64 { self.pixels + self.percent / PERCENT_SCALE * reference }
}

impl CssCalc {
    const fn single(unit: usize, value: f64) -> Self {
        let mut terms = [0.0; 17];
        terms[unit] = value;
        Self { terms, used: 1 << unit }
    }
    pub const fn percent(value: f64) -> Self { Self::single(CALC_PCT, value) }
    pub(crate) fn has_percent(self) -> bool { self.used & (1 << CALC_PCT) != 0 }
    fn uses(self, r: std::ops::Range<usize>) -> bool { r.into_iter().any(|u| self.used & (1 << u) != 0) }
    fn is_number(self) -> bool { self.used == 1 << CALC_NUM }

    fn scaled(mut self, factor: f64) -> Self {
        for t in &mut self.terms { *t *= factor; }
        self
    }

    fn sum(mut self, other: Self, sign: f64) -> Self {
        for (t, v) in self.terms.iter_mut().zip(other.terms) { *t += sign * v; }
        self.used |= other.used;
        self
    }

    fn admitted(self, f: CssNumberFlags) -> bool {
        let (l, p, a, t, n) = (self.uses(CALC_LEN), self.has_percent(), self.uses(CALC_ANG), self.uses(CALC_TIME), self.used & (1 << CALC_NUM) != 0);
        [l || p, a, t, n].into_iter().filter(|x| *x).count() <= 1
            && (!l || f.length) && (!p || f.percent) && (!a || f.angle) && (!t || f.time) && (!n || f.number)
            && self.terms.iter().all(|v| v.is_finite())
    }

    pub(crate) fn is_negative_literal(self) -> bool {
        self.used.count_ones() == 1 && self.terms.iter().any(|v| *v < 0.0)
    }

    pub(crate) fn length_percent(self, font_size: f64, default_size: f64, dpi: f64) -> Result<CssLengthPercent, CssError> {
        let pt = dpi / crate::style_values::STYLE_FONT_POINTS_PER_INCH;
        let pixels: f64 = CALC_LEN
            .map(|u| {
                self.terms[u]
                    * match CALC_UNITS[u] {
                        "pt" => pt,
                        "pc" => pt * 12.0,
                        "in" => dpi,
                        "cm" => dpi * IN_PER_CM,
                        "mm" => dpi * IN_PER_MM,
                        "rem" => default_size,
                        "em" => font_size,
                        "ex" => 0.5 * font_size,
                        _ => 1.0,
                    }
            })
            .sum();
        let percent = self.terms[CALC_PCT];
        if pixels.is_finite() && percent.is_finite()
            && pixels.abs() <= f64::from(MAX_CSS_LENGTH)
            && percent.abs() <= f64::from(MAX_CSS_LENGTH)
        {
            Ok(CssLengthPercent { pixels, percent })
        } else {
            Err(css_err(ErrorKind::InvalidGeometry, "css: invalid border geometry"))
        }
    }

    pub(crate) fn degrees(self) -> f64 {
        CALC_ANG
            .map(|u| {
                self.terms[u]
                    * match CALC_UNITS[u] {
                        "grad" => 0.9,
                        "rad" => FULL_TURN_DEG / RAD_PER_TURN,
                        "turn" => FULL_TURN_DEG,
                        _ => 1.0,
                    }
            })
            .sum()
    }

    pub(crate) fn seconds(self) -> f64 { self.terms[CALC_TIME.start] * 0.001 + self.terms[CALC_TIME.start + 1] }
    pub(crate) fn number(self) -> f64 { self.terms[CALC_NUM] + self.terms[CALC_PCT] / PERCENT_SCALE }
}

fn css_is_calc(v: &str) -> bool { v.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("calc(")) }

pub(crate) fn parse_css_numeric(value: &str, _offset: usize, flags: CssNumberFlags) -> Result<CssCalc, CssError> {
    let value = value.trim();
    let calc = if css_is_calc(value) {
        let mut p = CssCalcParser { bytes: value.as_bytes(), pos: 5, flags };
        let c = p.sum()?;
        p.skip_space();
        if p.bytes.get(p.pos) != Some(&b')') || p.pos + 1 != p.bytes.len() {
            return Err(syntax_err());
        }
        c
    } else {
        css_dimension(value, flags)?
    };
    if calc.admitted(flags) { Ok(calc) } else { Err(unsup_err()) }
}

fn css_dimension(token: &str, flags: CssNumberFlags) -> Result<CssCalc, CssError> {
    let lower = token.to_ascii_lowercase();
    let unit = CALC_UNITS
        .iter()
        .position(|u| {
            !u.is_empty()
                && lower.ends_with(u)
                && lower[..lower.len() - u.len()].bytes().last().is_some_and(|b| b.is_ascii_digit() || b == b'.')
        })
        .unwrap_or(CALC_NUM);
    let num = decimal_number(&lower[..lower.len() - CALC_UNITS[unit].len()])?;
    let unit = if unit == CALC_NUM && flags.length && !flags.number { 0 } else { unit };
    Ok(CssCalc::single(unit, num))
}

struct CssCalcParser<'b> { bytes: &'b [u8], pos: usize, flags: CssNumberFlags }

impl CssCalcParser<'_> {
    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_whitespace) { self.pos += 1; }
        self.pos != start
    }

    fn sum(&mut self) -> Result<CssCalc, CssError> {
        let mut v = self.product()?;
        loop {
            let spaced = self.skip_space();
            let sign = match self.bytes.get(self.pos) {
                Some(b'+') => 1.0,
                Some(b'-') => -1.0,
                _ => return Ok(v),
            };
            self.pos += 1;
            if !spaced || !self.skip_space() {
                return Err(syntax_err());
            }
            v = v.sum(self.product()?, sign);
        }
    }

    fn product(&mut self) -> Result<CssCalc, CssError> {
        let mut v = self.value()?;
        loop {
            let before = self.pos;
            self.skip_space();
            let mul = match self.bytes.get(self.pos) {
                Some(b'*') => true,
                Some(b'/') => false,
                _ => { self.pos = before; return Ok(v); }
            };
            self.pos += 1;
            self.skip_space();
            let o = self.value()?;
            v = if mul && o.is_number() {
                v.scaled(o.number())
            } else if mul && v.is_number() {
                o.scaled(v.number())
            } else if !mul && o.is_number() && o.number() != 0.0 {
                v.scaled(o.number().recip())
            } else {
                return Err(syntax_err());
            };
        }
    }

    fn value(&mut self) -> Result<CssCalc, CssError> {
        self.skip_space();
        let rest = &self.bytes[self.pos..];
        let nested = if rest.first() == Some(&b'(') {
            1
        } else if rest.get(..5).is_some_and(|p| p.eq_ignore_ascii_case(b"calc(")) {
            5
        } else {
            0
        };
        if nested != 0 {
            self.pos += nested;
            let v = self.sum()?;
            self.skip_space();
            if self.bytes.get(self.pos) != Some(&b')') {
                return Err(syntax_err());
            }
            self.pos += 1;
            return Ok(v);
        }
        let start = self.pos;
        if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) { self.pos += 1; }
        while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'%')) {
            self.pos += 1;
        }
        let token = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| syntax_err())?;
        css_dimension(token, CssNumberFlags { number: true, ..self.flags })
    }
}

// ---------------------------------------------------------------------------------------------
// Font, shadow, corner, transform, and computed style types

#[derive(Clone, Copy, Debug)] enum CssBorderWidthValue { Length(CssBorderLength), Initial, Inherit }
#[derive(Clone, Copy, Debug)] enum CssBorderStyleValue { Style(CssBorderStyle), Initial, Inherit }
#[derive(Clone, Copy, Debug)] enum CssOutlineColorValue { Color(PaintColor), Inherit, Initial }
#[derive(Clone, Copy, Debug)] enum CssOutlineRadiusValue { Radius(CssCornerRadius), Inherit, Initial }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CssFontSize {
    Pixels(f64), Points(f64), Length(CssBorderLength), Keyword(f64), Parent(f64), Calc(CssCalc),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CssFontInputs {
    pub family: String,
    pub size: f64,
    pub absolute_size: bool,
    pub dpi: Option<f64>,
    pub legacy_size: Option<CssFontSize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CssStyleInputs {
    pub font: CssFontInputs,
    pub legacy_border_width: Option<u32>,
}

impl Default for CssFontInputs {
    fn default() -> Self {
        Self { family: CSS_INITIAL_FONT_FAMILY.to_owned(), size: CSS_INITIAL_FONT_SIZE_POINTS, absolute_size: false, dpi: None, legacy_size: None }
    }
}

impl CssFontInputs {
    fn pixels(&self, dpi: f64) -> Result<f64, CssError> {
        if self.absolute_size { CssFontSize::Pixels(self.size) } else { CssFontSize::Points(self.size) }.pixels(dpi)
    }
}

const FONT_SIZE_KEYWORDS: [(&str, f64); 7] = [
    ("xx-small", 3.0 / 5.0), ("x-small", 3.0 / 4.0), ("small", 8.0 / 9.0),
    ("medium", 1.0), ("large", 6.0 / 5.0), ("x-large", 3.0 / 2.0), ("xx-large", 2.0),
];

fn font_size_value(value: &str) -> Result<CssFontSize, CssError> {
    let lower = value.to_ascii_lowercase();
    if let Some((_, f)) = FONT_SIZE_KEYWORDS.iter().find(|(n, _)| *n == lower) {
        return Ok(CssFontSize::Keyword(*f));
    }
    match lower.as_str() {
        "smaller" => return Ok(CssFontSize::Parent(1.0 / 1.2)),
        "larger" => return Ok(CssFontSize::Parent(1.2)),
        _ => {}
    }
    if css_is_calc(value) {
        return Ok(CssFontSize::Calc(parse_css_numeric(value, 0, CssNumberFlags::LENGTH_PERCENT)?));
    }
    if let Some(num) = lower.strip_suffix('%') {
        let pct = unitless_number(num)?;
        if pct < 0.0 { return Err(limit_err()); }
        return Ok(CssFontSize::Parent(pct / PERCENT_SCALE));
    }
    Ok(match box_length(value, false)? {
        CssBorderLength::Pixels(s) => CssFontSize::Pixels(s),
        CssBorderLength::Points(s) => CssFontSize::Points(s),
        l => CssFontSize::Length(l),
    })
}

impl CssFontSize {
    fn resolve(self, dpi: f64, parent: f64, default: f64) -> Result<f64, CssError> {
        let px = match self {
            Self::Keyword(f) => default * f,
            Self::Parent(f) => parent * f,
            Self::Length(l) => l.resolve(parent, default, dpi)?,
            Self::Calc(c) => c.length_percent(parent, default, dpi)?.resolve(parent).max(0.0),
            _ => return self.pixels(dpi),
        };
        if !px.is_finite() || px < 0.0 { return Err(ctx_err()); }
        Ok(px)
    }

    fn pixels(self, dpi: f64) -> Result<f64, CssError> {
        let px = match self {
            Self::Pixels(v) => v,
            Self::Points(v) => v * dpi / crate::style_values::STYLE_FONT_POINTS_PER_INCH,
            _ => return Err(ctx_err()),
        };
        if !px.is_finite() || px < 0.0 { return Err(ctx_err()); }
        Ok(px)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CssFontProperty { Family, Style, Variant, Weight, Stretch }
impl CssFontProperty {
    const NAMES: [&'static str; 5] = ["font-family", "font-style", "font-variant", "font-weight", "font-stretch"];
    fn index(self) -> usize { self as usize }
}

#[derive(Clone, Debug)]
enum CssFontValue {
    Family(Arc<str>),
    Style(crate::text_attributes::TextFontStyle),
    Variant(crate::text_attributes::TextFontVariant),
    Weight(i32),
    RelativeWeight { bolder: bool },
    Stretch(crate::text_attributes::TextFontStretch),
    Initial(CssFontProperty),
    Inherit(CssFontProperty),
}

impl CssFontValue {
    fn property(&self) -> CssFontProperty {
        match self {
            Self::Family(_) => CssFontProperty::Family,
            Self::Style(_) => CssFontProperty::Style,
            Self::Variant(_) => CssFontProperty::Variant,
            Self::Weight(_) | Self::RelativeWeight { .. } => CssFontProperty::Weight,
            Self::Stretch(_) => CssFontProperty::Stretch,
            Self::Initial(p) | Self::Inherit(p) => *p,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CssFontProperties {
    pub family: Option<String>,
    pub style: Option<crate::text_attributes::TextFontStyle>,
    pub variant: Option<crate::text_attributes::TextFontVariant>,
    pub weight: Option<i32>,
    pub stretch: Option<crate::text_attributes::TextFontStretch>,
    pub relative_weight: Option<bool>,
    pub inherited_fields: u8,
}

impl CssFontProperties {
    fn copy_property(&mut self, p: CssFontProperty, f: &crate::text_attributes::TextFontDescription) {
        match p {
            CssFontProperty::Family => self.family = f.family.clone(),
            CssFontProperty::Style => self.style = Some(f.style),
            CssFontProperty::Variant => self.variant = Some(f.variant),
            CssFontProperty::Weight => self.weight = Some(f.weight),
            CssFontProperty::Stretch => self.stretch = Some(f.stretch),
        }
    }

    pub(crate) fn apply(&self, font: &mut crate::text_attributes::TextFontDescription) {
        if let Some(f) = &self.family { font.family = Some(f.clone()); }
        if let Some(s) = self.style { font.style = s; }
        if let Some(v) = self.variant { font.variant = v; }
        if let Some(w) = self.weight { font.weight = w; }
        if let Some(s) = self.stretch { font.stretch = s; }
    }
}

pub(crate) struct CssFontOverride { pub priority: u32, pub provider: usize, pub properties: CssFontProperties }
impl CssFontOverride {
    fn rank(&self) -> Rank {
        CssPropertyOverride { priority: self.priority, provider: self.provider, color: None, background: None, font_size: None }.rank()
    }
}

#[derive(Clone, Debug)] enum CssShadowValue { Inherit, Parsed(Vec<ShadowComponents>) }
#[derive(Clone, Copy, Eq, PartialEq)] enum CssShadowKind { Box, Icon }
#[derive(Clone, Copy, Debug)] struct ShadowComponents { geometry: [CssBorderLength; 4], color: PaintColor, inset: bool }
#[derive(Clone, Debug)] enum CssBindingValue { Inherit, Names(Vec<String>) }
#[derive(Clone, Copy, Debug)] enum Corner { TopLeft, TopRight, BottomRight, BottomLeft }
impl Corner { fn index(self) -> usize { self as usize } }

#[derive(Clone, Copy, Debug)]
pub(crate) enum Side { Top, Right, Bottom, Left }
impl Side {
    const ALL: [Self; BOX_SIDES] = [Self::Top, Self::Right, Self::Bottom, Self::Left];
    fn border_color_index(self) -> usize { [BORDER, BORDER_RIGHT_COLOR, BORDER_BOTTOM_COLOR, BORDER_LEFT_COLOR][self.index()] }
    fn border_width_index(self) -> usize { [BORDER_WIDTH, BORDER_RIGHT_WIDTH, BORDER_BOTTOM_WIDTH, BORDER_LEFT_WIDTH][self.index()] }
    pub fn index(self) -> usize { self as usize }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssRadiusLength { Pixels(f64), Percent(f64), Mixed(CssLengthPercent), Calc(CssCalc) }

impl CssRadiusLength {
    pub fn resolve(self, extent: f64) -> f64 {
        match self {
            Self::Pixels(v) => v,
            Self::Percent(v) => v / PERCENT_SCALE * extent,
            Self::Mixed(l) => l.resolve(extent).max(0.0),
            Self::Calc(c) => Self::computed(c, CssLengthContext::DEFAULT).resolve(extent),
        }
    }
    fn is_zero(self) -> bool {
        match self {
            Self::Pixels(v) | Self::Percent(v) => v <= 0.0,
            Self::Mixed(l) => l.pixels <= 0.0 && l.percent <= 0.0,
            Self::Calc(_) => false,
        }
    }
    fn computed(calc: CssCalc, lengths: CssLengthContext) -> Self {
        let l = calc.length_percent(lengths.font_size, lengths.default_size, lengths.dpi).unwrap_or_default();
        if l.percent == 0.0 { Self::Pixels(l.pixels.max(0.0)) }
        else if l.pixels == 0.0 { Self::Percent(l.percent.max(0.0)) }
        else { Self::Mixed(l) }
    }
    fn compute(self, lengths: CssLengthContext) -> Self {
        match self { Self::Calc(c) => Self::computed(c, lengths), v => v }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssCornerRadius { pub x: CssRadiusLength, pub y: CssRadiusLength }

impl CssCornerRadius {
    pub const ZERO: Self = Self { x: CssRadiusLength::Pixels(0.0), y: CssRadiusLength::Pixels(0.0) };
    pub(crate) fn is_right_angle(self) -> bool { self.x.is_zero() && self.y.is_zero() }
    fn compute(self, lengths: CssLengthContext) -> Self { Self { x: self.x.compute(lengths), y: self.y.compute(lengths) } }
}
impl Default for CssCornerRadius { fn default() -> Self { Self::ZERO } }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssBorderRadii {
    pub top_left: CssCornerRadius,
    pub top_right: CssCornerRadius,
    pub bottom_right: CssCornerRadius,
    pub bottom_left: CssCornerRadius,
}

impl CssBorderRadii {
    pub(crate) fn is_right_angled(self) -> bool { self.corners().into_iter().all(CssCornerRadius::is_right_angle) }
    fn corners(self) -> [CssCornerRadius; CORNER_COUNT] { [self.top_left, self.top_right, self.bottom_right, self.bottom_left] }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssOutline {
    pub width: f64,
    pub offset: f64,
    pub style: CssBorderStyle,
    pub color: ProfiledColor,
    pub radii: CssBorderRadii,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssIconEffect { #[default] None, Highlight, Dim }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssTransformFunction {
    Matrix([f64; 6]), Translate([f64; 2]), Scale([f64; 2]), Rotate(f64),
    Skew([f64; 2]), SkewX(f64), SkewY(f64),
}

impl CssTransformFunction {
    pub fn identity(self) -> Self {
        match self {
            Self::Matrix(_) => Self::Matrix(crate::vector_transform::VectorTransform::IDENTITY.coefficients()),
            Self::Translate(_) => Self::Translate([0.0; 2]),
            Self::Scale(_) => Self::Scale([1.0; 2]),
            Self::Rotate(_) => Self::Rotate(0.0),
            Self::Skew(_) => Self::Skew([0.0; 2]),
            Self::SkewX(_) => Self::SkewX(0.0),
            Self::SkewY(_) => Self::SkewY(0.0),
        }
    }

    fn matrix(self) -> Result<crate::vector_transform::VectorTransform, ToolkitError> {
        use crate::vector_transform::VectorTransform as V;
        match self {
            Self::Matrix([xx, xy, yx, yy, dx, dy]) => V::new(xx, xy, yx, yy, dx, dy),
            Self::Translate([x, y]) => V::translation(x, y),
            Self::Scale([x, y]) => V::scaling(x, y),
            Self::Rotate(deg) => V::rotation(deg * RAD_PER_TURN / FULL_TURN_DEG),
            Self::Skew([x, y]) => V::new(1.0, y.tan(), x.tan(), 1.0, 0.0, 0.0),
            Self::SkewX(x) => V::new(1.0, 0.0, x.tan(), 1.0, 0.0, 0.0),
            Self::SkewY(y) => V::new(1.0, y.tan(), 0.0, 1.0, 0.0, 0.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssIconTransform {
    matrix: Option<crate::vector_transform::VectorTransform>,
    functions: Arc<[CssTransformFunction]>,
}

impl Default for CssIconTransform {
    fn default() -> Self {
        Self { matrix: Some(crate::vector_transform::VectorTransform::IDENTITY), functions: Arc::from([]) }
    }
}

impl CssIconTransform {
    pub fn matrix(&self) -> Option<crate::vector_transform::VectorTransform> { self.matrix }
    pub fn functions(&self) -> &[CssTransformFunction] { &self.functions }

    fn resolve(ops: &[CssIconTransformOperation], fs: f64, ds: f64, dpi: f64) -> Result<Self, CssError> {
        let mut fns = Vec::with_capacity(ops.len());
        for op in ops {
            fns.push(match *op {
                CssIconTransformOperation::Matrix(m) => CssTransformFunction::Matrix(m.coefficients()),
                CssIconTransformOperation::Translate([x, y]) => CssTransformFunction::Translate([
                    x.resolve_signed(fs, ds, dpi)?, y.resolve_signed(fs, ds, dpi)?,
                ]),
                CssIconTransformOperation::Scale(s) => CssTransformFunction::Scale(s),
                CssIconTransformOperation::Rotate(a) => CssTransformFunction::Rotate(a.degrees()),
                CssIconTransformOperation::Skew([x, y]) => CssTransformFunction::Skew([x.degrees(), y.degrees()]),
                CssIconTransformOperation::SkewX(x) => CssTransformFunction::SkewX(x.degrees()),
                CssIconTransformOperation::SkewY(y) => CssTransformFunction::SkewY(y.degrees()),
            });
        }
        Ok(Self::from_functions(fns.into()))
    }

    pub(crate) fn from_functions(functions: Arc<[CssTransformFunction]>) -> Self {
        let matrix = css_transform_product(&functions).filter(|m| {
            let [xx, xy, yx, yy, _, _] = m.coefficients();
            if xy == 0.0 && yx == 0.0 { xx != 0.0 && yy != 0.0 }
            else { let det = xx * yy - yx * xy; det.is_finite() && det != 0.0 }
        });
        Self { matrix, functions }
    }
}

pub(crate) fn css_transform_product(functions: &[CssTransformFunction]) -> Option<crate::vector_transform::VectorTransform> {
    let mut m = crate::vector_transform::VectorTransform::IDENTITY;
    for f in functions {
        m = f.matrix().and_then(|step| step.then(m)).ok()?;
    }
    Some(m)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssBoxShadow {
    pub horizontal_offset: f64,
    pub vertical_offset: f64,
    pub blur_radius: f64,
    pub spread: f64,
    pub color: ProfiledColor,
    pub inset: bool,
}

impl Default for CssBoxShadow {
    fn default() -> Self {
        Self {
            horizontal_offset: 0.0, vertical_offset: 0.0, blur_radius: 0.0, spread: 0.0,
            color: ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb), inset: false,
        }
    }
}

impl CssBoxShadow {
    fn validate(&self) -> Result<(), CssError> {
        if [self.horizontal_offset, self.vertical_offset, self.blur_radius, self.spread]
            .into_iter().any(|v| !v.is_finite() || v.abs() > f64::from(MAX_CSS_LENGTH))
            || self.blur_radius < 0.0
        {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: invalid shadow geometry"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CssShadowExtents { pub top: i32, pub right: i32, pub bottom: i32, pub left: i32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssBoxShadows { values: [CssBoxShadow; MAX_CSS_BOX_SHADOWS], count: usize }

impl Default for CssBoxShadows {
    fn default() -> Self { Self { values: [CssBoxShadow::default(); MAX_CSS_BOX_SHADOWS], count: 0 } }
}

impl CssBoxShadows {
    pub fn new(values: &[CssBoxShadow]) -> Result<Self, CssError> {
        if values.len() > MAX_CSS_BOX_SHADOWS { return Err(limit_err()); }
        let mut res = Self::default();
        for (i, v) in values.iter().enumerate() {
            v.validate()?;
            res.values[i] = *v;
        }
        res.count = values.len();
        Ok(res)
    }
    pub fn shadows(&self) -> &[CssBoxShadow] { &self.values[..self.count] }
    pub const fn is_empty(&self) -> bool { self.count == 0 }

    pub fn extents(&self) -> Result<CssShadowExtents, CssError> {
        let mut res = CssShadowExtents::default();
        let sh_err = || css_err(ErrorKind::InvalidGeometry, "css: invalid shadow geometry");
        for s in self.shadows() {
            s.validate()?;
            if s.inset { continue; }
            let r = f64::from(crate::surface::AlphaBlurKernel::new(s.blur_radius).map_err(|_| sh_err())?.padding());
            let ext = |off: f64| {
                let v = (r + s.spread + off).ceil().max(0.0);
                if v <= f64::from(i16::MAX) { Ok(v as i32) } else { Err(sh_err()) }
            };
            res.top = res.top.max(ext(-s.vertical_offset)?);
            res.right = res.right.max(ext(s.horizontal_offset)?);
            res.bottom = res.bottom.max(ext(s.vertical_offset)?);
            res.left = res.left.max(ext(-s.horizontal_offset)?);
        }
        Ok(res)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssIconShadows(CssBoxShadows);

impl CssIconShadows {
    pub fn new(shadows: &[CssBoxShadow]) -> Result<Self, CssError> {
        if shadows.iter().any(|s| s.inset || s.spread != 0.0) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: invalid shadow geometry"));
        }
        CssBoxShadows::new(shadows).map(Self)
    }
    pub fn shadows(&self) -> &[CssBoxShadow] { self.0.shadows() }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn extents(&self) -> Result<CssShadowExtents, CssError> { self.0.extents() }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CssInsets { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }

impl CssInsets {
    pub const fn horizontal(self) -> i64 { self.left as i64 + self.right as i64 }
    pub const fn vertical(self) -> i64 { self.top as i64 + self.bottom as i64 }

    pub(crate) fn inner_rectangle(self, rect: crate::geometry::GdkRectangle) -> crate::geometry::GdkRectangle {
        let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        crate::geometry::GdkRectangle {
            x: clamp(i64::from(rect.x) + i64::from(self.left)),
            y: clamp(i64::from(rect.y) + i64::from(self.top)),
            width: clamp((i64::from(rect.width) - self.horizontal()).max(0)),
            height: clamp((i64::from(rect.height) - self.vertical()).max(0)),
        }
    }

    pub(crate) fn inner_box(self, margin_box: PixelRect) -> Result<PixelRect, ToolkitError> {
        let w = (i64::from(margin_box.width()) - self.horizontal()).max(0);
        let h = (i64::from(margin_box.height()) - self.vertical()).max(0);
        let err = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "geometry: dimension too large");
        PixelRect::new(
            margin_box.x() + i64::from(self.left),
            margin_box.y() + i64::from(self.top),
            u32::try_from(w).map_err(|_| err())?,
            u32::try_from(h).map_err(|_| err())?,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssTextDecorationLine { #[default] None, Underline, LineThrough }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssTextDecorationStyle { #[default] Solid, Double, Wavy }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssTextDecoration {
    pub line: CssTextDecorationLine,
    pub style: CssTextDecorationStyle,
    pub color: ProfiledColor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssComputedStyle {
    pub minimum_width: u32,
    pub minimum_height: u32,
    pub color: ProfiledColor,
    pub caret_color: ProfiledColor,
    pub secondary_caret_color: ProfiledColor,
    pub background: ProfiledColor,
    pub background_image: Option<CssBackgroundImage>,
    pub background_clip: CssBackgroundBox,
    pub box_shadows: CssBoxShadows,
    pub border: ProfiledColor,
    pub border_right: ProfiledColor,
    pub border_bottom: ProfiledColor,
    pub border_left: ProfiledColor,
    pub border_width: u32,
    pub border_widths: CssBorderWidths,
    pub border_styles: CssBorderStyles,
    pub border_radii: CssBorderRadii,
    pub border_image: CssBorderImageValues,
    pub border_image_source: Option<CssBorderImageSource>,
    pub outline: CssOutline,
    pub padding: WidgetPaintPadding,
    pub margin: CssInsets,
    pub font_size: f64,
    pub dpi: f64,
    pub opacity: f64,
    pub icon_effect: CssIconEffect,
    pub icon_transform: CssIconTransform,
    pub icon_source: Option<CssIconSource>,
    pub icon_shadows: CssIconShadows,
    pub text_shadows: CssIconShadows,
    pub text_decoration: CssTextDecoration,
    pub letter_spacing: f64,
    pub font_features: Option<Arc<str>>,
    pub transitions: Arc<[crate::css_animation::CssTransition]>,
    pub animations: Arc<[crate::css_animation::CssAnimation]>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CssStyleChange {
    pub size: bool, pub clip: bool, pub redraw: bool, pub alpha: bool, pub font: bool, pub text: bool,
}

impl CssComputedStyle {
    pub(crate) fn border_colors(&self) -> [ProfiledColor; BOX_SIDES] {
        [self.border, self.border_right, self.border_bottom, self.border_left]
    }

    pub(crate) fn check_uniform_border_paint(&self) -> Result<(), CssError> {
        if self.border_image_source.is_some() {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: border image requires frame paint"));
        }
        if !self.border_colors().iter().all(|c| *c == self.border) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: asymmetric border requires side paint"));
        }
        let widths = self.border_widths.sides();
        if widths.iter().any(|w| !w.is_finite() || *w < 0.0 || *w > f64::from(MAX_CSS_LENGTH)) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: invalid border geometry"));
        }
        if widths.iter().any(|w| *w != self.border_widths.top) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: asymmetric border requires side paint"));
        }
        if self.border_widths.top != f64::from(self.border_width) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: fractional border requires fractional paint"));
        }
        if self.border_width > 0 && self.border_styles.sides().iter().any(|s| *s != CssBorderStyle::Solid) {
            return Err(css_err(ErrorKind::InvalidGeometry, "css: border style requires style paint"));
        }
        Ok(())
    }

    pub(crate) fn changes_from(&self, b: &Self) -> CssStyleChange {
        let font = self.font_size != b.font_size || self.dpi != b.dpi;
        CssStyleChange {
            size: font || self.minimum_width != b.minimum_width || self.minimum_height != b.minimum_height
                || self.border_widths != b.border_widths || self.padding != b.padding || self.margin != b.margin,
            clip: self.box_shadows != b.box_shadows || self.icon_shadows != b.icon_shadows
                || self.text_shadows != b.text_shadows || self.icon_transform != b.icon_transform
                || self.border_image != b.border_image || self.border_image_source != b.border_image_source
                || self.outline.width != b.outline.width || self.outline.offset != b.outline.offset
                || self.outline.style != b.outline.style,
            redraw: self.color != b.color || self.background != b.background || self.background_image != b.background_image
                || self.background_clip != b.background_clip || self.box_shadows != b.box_shadows
                || self.border_colors() != b.border_colors() || self.border_widths != b.border_widths
                || self.border_styles != b.border_styles || self.border_radii != b.border_radii
                || self.border_image != b.border_image || self.border_image_source != b.border_image_source
                || self.outline != b.outline || self.icon_effect != b.icon_effect
                || self.icon_transform != b.icon_transform || self.icon_source != b.icon_source
                || self.icon_shadows != b.icon_shadows || self.text_shadows != b.text_shadows
                || self.caret_color != b.caret_color || self.secondary_caret_color != b.secondary_caret_color
                || self.text_decoration != b.text_decoration,
            alpha: self.opacity != b.opacity,
            font,
            text: font || self.letter_spacing != b.letter_spacing || self.font_features != b.font_features,
        }
    }

    pub(crate) fn apply_to_paint(&self, mut base: WidgetPaintStyle) -> Result<WidgetPaintStyle, CssError> {
        if self.background_image.is_some() {
            return Err(css_err(ErrorKind::Render, "css: background image requires mixed paint"));
        }
        self.check_uniform_border_paint()?;
        if !self.box_shadows.is_empty() {
            return Err(css_err(ErrorKind::Render, "css: box shadows require shadow paint"));
        }
        if !self.border_radii.is_right_angled() {
            return Err(css_err(ErrorKind::Render, "css: rounded corners require rounded paint"));
        }
        let palette = WidgetPaintPalette { background: self.background, border: self.border, text: self.color };
        base.normal = palette; base.disabled = palette; base.active = palette; base.active_disabled = palette;
        base.border_width = self.border_width;
        base.padding = self.padding;
        base.font_size = self.font_size;
        Ok(base)
    }

    pub fn text_attributes(&self) -> Option<crate::text_attributes::TextTagStyle> {
        use crate::text_attributes::{TextAttributeKey, TextUnderline};
        let mut style = crate::text_attributes::TextTagStyle::default();
        let dec = self.text_decoration;
        let distinct = (dec.color != self.color).then_some(dec.color);
        match dec.line {
            CssTextDecorationLine::Underline => {
                style.values.underline = match dec.style {
                    CssTextDecorationStyle::Solid => TextUnderline::Single,
                    CssTextDecorationStyle::Double => TextUnderline::Double,
                    CssTextDecorationStyle::Wavy => TextUnderline::Error,
                };
                style.set_enabled(TextAttributeKey::Underline, true);
                style.values.underline_color = distinct;
                style.set_enabled(TextAttributeKey::UnderlineColor, distinct.is_some());
            }
            CssTextDecorationLine::LineThrough => {
                style.values.strikethrough = true;
                style.set_enabled(TextAttributeKey::Strikethrough, true);
                style.values.strikethrough_color = distinct;
                style.set_enabled(TextAttributeKey::StrikethroughColor, distinct.is_some());
            }
            CssTextDecorationLine::None => {}
        }
        let spacing = self.letter_spacing.trunc() as i32;
        if spacing != 0 {
            style.values.letter_spacing = spacing.saturating_mul(crate::text_attributes::TEXT_FONT_SCALE);
            style.set_enabled(TextAttributeKey::LetterSpacing, true);
        }
        if let Some(features) = &self.font_features {
            style.values.font_features = Some(features.to_string());
            style.set_enabled(TextAttributeKey::FontFeatures, true);
        }
        (dec.line != CssTextDecorationLine::None || spacing != 0 || self.font_features.is_some()).then_some(style)
    }

    fn background_boxes(&self, border_box: LogicalRect) -> CssBackgroundBoxes {
        let p = self.padding;
        CssBackgroundBoxes::new(border_box, self.border_widths.sides(), [p.top, p.right, p.bottom, p.left].map(f64::from))
    }

    pub(crate) fn background_layers(&self, border_box: LogicalRect) -> Result<Vec<CssBackgroundInk>, ToolkitError> {
        crate::css_image::css_background_inks(
            self.background, self.background_clip, self.background_image.as_ref(), &self.background_boxes(border_box),
        )
    }

    pub(crate) fn background_image_layers(&self, border_box: LogicalRect) -> Result<Vec<CssBackgroundInk>, ToolkitError> {
        crate::css_image::css_background_inks(
            ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb),
            self.background_clip,
            self.background_image.as_ref(),
            &self.background_boxes(border_box),
        )
    }

    pub(crate) fn background_fills(
        &self,
        border_box: PixelRect,
        clip: Option<crate::vector_render::VectorClipRect>,
    ) -> Result<Vec<crate::vector_render::VectorClippedPaintFill>, ToolkitError> {
        let area = LogicalRect {
            x: border_box.x() as f64, y: border_box.y() as f64,
            width: f64::from(border_box.width()), height: f64::from(border_box.height()),
        };
        crate::css_image::css_background_fills(self.background_layers(area)?, clip)
    }
}

// ---------------------------------------------------------------------------------------------
// Stylesheet & cascade resolution

#[derive(Clone, Debug)]
struct Rule {
    selectors: Vec<Selector>,
    declarations: Vec<Declaration>,
}

/// Immutable parsed CSS stylesheet.
#[derive(Clone, Debug)]
pub struct CssStylesheet {
    image_owner: crate::identity::OwnerId,
    image_urls: Arc<[CssImageUrl]>,
    images: Arc<[CssImageSpec]>,
    background_images: Arc<[CssBackgroundImageValue]>,
    rules: Arc<[Rule]>,
    binding_values: Arc<[CssBindingValue]>,
    shadow_values: Arc<[CssShadowValue]>,
    font_values: Arc<[CssFontValue]>,
    icon_transforms: Arc<[CssIconTransformValue]>,
    icon_sources: Arc<[CssIconSourceValue]>,
    color_exprs: Arc<[CssColorExpr]>,
    defined_colors: Arc<[(String, CssColorExpr)]>,
    extras: Arc<[CssExtraValue]>,
    keyframes: Arc<[CssKeyframes]>,
    priority: u32,
    uses_sibling_nodes: bool,
    uses_sibling_position: bool,
    uses_opacity: bool,
    pub(crate) styles_meter_children: bool,
}

impl Filter {
    fn uses_sibling_position(&self) -> bool {
        match self {
            Self::Position(_) => true,
            Self::Not(inner) => inner.uses_sibling_position(),
            _ => false,
        }
    }

    fn matches(&self, node: &CssNode) -> bool {
        match self {
            Self::Any => true,
            Self::Name(n) => n == &node.name,
            Self::Id(id) => node.id.as_ref() == Some(id),
            Self::Class(c) => node.classes.contains(c),
            Self::State(s) => s.matches(node.state),
            Self::Position(p) => p.matches(node.sibling_position),
            Self::Not(f) => !f.matches(node),
        }
    }
}

impl Part {
    fn matches(&self, node: &CssNode) -> bool {
        self.name.as_ref().is_none_or(|n| n == &node.name) && self.filters.iter().all(|f| f.matches(node))
    }
}

impl Selector {
    fn uses_sibling_nodes(&self) -> bool {
        self.parts.iter().skip(1).any(|p| matches!(p.from_previous, Relation::Adjacent | Relation::Sibling))
    }

    fn uses_sibling_position(&self) -> bool {
        self.parts.iter().any(|p| p.filters.iter().any(Filter::uses_sibling_position))
    }

    fn matches(&self, path: &[CssNode]) -> bool {
        !path.is_empty() && self.matches_from(self.parts.len() - 1, path, path.len() - 1, None)
    }

    fn matches_from(&self, part: usize, path: &[CssNode], depth: usize, sibling: Option<usize>) -> bool {
        let original = &path[depth];
        let node = match sibling {
            Some(i) => match original.siblings.as_ref().and_then(|n| n.get(i)) {
                Some(n) => n,
                None => return false,
            },
            None => original,
        };
        if !self.parts[part].matches(node) {
            return false;
        }
        if part == 0 {
            return true;
        }
        match self.parts[part].from_previous {
            Relation::Child => depth.checked_sub(1).is_some_and(|d| self.matches_from(part - 1, path, d, None)),
            Relation::Descendant => (0..depth).rev().any(|d| self.matches_from(part - 1, path, d, None)),
            rel @ (Relation::Adjacent | Relation::Sibling) => {
                let idx = sibling.or(original.sibling_position.map(|p| p.index as usize));
                let Some(idx) = idx.filter(|_| original.siblings.is_some()) else { return false; };
                let start = if matches!(rel, Relation::Adjacent) { idx.saturating_sub(1) } else { 0 };
                (start..idx).rev().any(|s| self.matches_from(part - 1, path, depth, Some(s)))
            }
        }
    }
}

impl Rule {
    fn specificity(&self, path: &[CssNode]) -> Option<Specificity> {
        self.selectors.iter().filter(|s| s.matches(path)).map(|s| s.specificity).max()
    }
}

type ImportLoader<'l> = dyn FnMut(&str, Option<&str>) -> Result<(String, String), String> + 'l;

impl CssStylesheet {
    /// Strict parse: the first error refuses the whole sheet; `@import` requires a provider load.
    pub fn parse(source: &str, priority: u32) -> Result<Self, CssError> {
        let (sheet, issues) = Self::parse_recovering(source, priority, None, None);
        match issues.into_iter().next() {
            Some(err) => Err(err),
            None => Ok(sheet),
        }
    }

    fn parse_recovering(
        source: &str,
        priority: u32,
        file: Option<&str>,
        loader: Option<&mut ImportLoader<'_>>,
    ) -> (Self, Vec<CssError>) {
        let tables = CssValueTables::default();
        let owner = tables.colors.owner;
        let mut doc = CssDocumentParser { tables, rules: Vec::new(), issues: Vec::new(), files: Vec::new(), loader };
        doc.parse_document(source, file.map(Arc::from));
        let tables = doc.tables;
        let uses_sibling_nodes = doc.rules.iter().any(|r| r.selectors.iter().any(Selector::uses_sibling_nodes));
        let uses_sibling_position = doc.rules.iter().any(|r| r.selectors.iter().any(Selector::uses_sibling_position));
        let uses_opacity = doc.rules.iter().any(|r| r.declarations.iter().any(|d| matches!(d, Declaration::Opacity(_))))
            || tables.keyframes.iter().any(|kf| kf.frames.iter().any(|(_, ds)| ds.iter().any(|d| matches!(d, Declaration::Opacity(_)))));
        let styles_meter_children = doc.rules.iter().flat_map(|r| &r.selectors)
            .any(|s| s.parts.iter().any(|p| p.name.as_deref() == Some("block"))
                || s.parts.iter().rev().skip(1).any(|p| p.name.as_deref() == Some("levelbar")));
        let sheet = Self {
            styles_meter_children,
            image_owner: owner,
            image_urls: Arc::from(tables.image_urls),
            images: Arc::from(tables.images),
            background_images: Arc::from(tables.background_images),
            rules: Arc::from(doc.rules),
            binding_values: Arc::from(tables.binding_values),
            shadow_values: Arc::from(tables.shadow_values),
            font_values: Arc::from(tables.font_values),
            icon_transforms: Arc::from(tables.icon_transforms),
            icon_sources: Arc::from(tables.icon_sources),
            color_exprs: Arc::from(tables.colors.exprs.into_inner()),
            defined_colors: Arc::from(tables.defined_colors),
            extras: Arc::from(tables.extras),
            keyframes: Arc::from(tables.keyframes),
            priority,
            uses_sibling_nodes,
            uses_sibling_position,
            uses_opacity,
        };
        (sheet, doc.issues)
    }

    pub(crate) fn uses_sibling_nodes(&self) -> bool { self.uses_sibling_nodes }
    pub(crate) fn uses_sibling_position(&self) -> bool { self.uses_sibling_position }
    pub(crate) fn uses_opacity(&self) -> bool { self.uses_opacity }
    pub(crate) fn has_style_properties(&self) -> bool {
        self.extras.iter().any(|e| matches!(e.name, CssExtraName::Style(_)))
    }
    fn defined_color(&self, name: &str) -> Option<&CssColorExpr> {
        self.defined_colors.iter().rev().find_map(|(n, c)| (n == name).then_some(c))
    }

    pub fn keyframes(&self, name: &str) -> Option<Vec<(Vec<f64>, usize)>> {
        let kf = self.keyframes.iter().rev().find(|f| f.name == name)?;
        Some(kf.frames.iter().map(|(offs, decls)| (offs.clone(), decls.len())).collect())
    }

    pub(crate) fn keyframe_sheets(&self, name: &str) -> Option<Vec<(f64, CssStylesheet, Vec<crate::css_animation::CssAnimatedProperty>)>> {
        let kf = self.keyframes.iter().rev().find(|f| f.name == name)?;
        let universal = vec![Selector {
            parts: vec![Part { name: None, filters: Vec::new(), from_previous: Relation::Descendant }],
            specificity: Specificity { ids: 0, classes: 0, names: 0 },
        }];
        let mut sheets = Vec::new();
        for (offsets, declarations) in &kf.frames {
            let props: Vec<_> = declarations.iter().flat_map(|d| self.animated_properties(d)).collect();
            let rule = Rule { selectors: universal.clone(), declarations: declarations.clone() };
            let sheet = Self { rules: Arc::from(vec![rule]), priority: u32::MAX, ..self.clone() };
            for &off in offsets {
                sheets.push((off, sheet.clone(), props.clone()));
            }
        }
        sheets.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(sheets)
    }

    fn animated_properties(&self, decl: &Declaration) -> Vec<crate::css_animation::CssAnimatedProperty> {
        use crate::css_animation::CssAnimatedProperty as P;
        match decl {
            Declaration::Color(_) => vec![P::Color],
            Declaration::Background(_) => vec![P::BackgroundColor],
            Declaration::BackgroundImage(_) => vec![P::BackgroundImage],
            Declaration::Border(_) | Declaration::BorderSide(..) => vec![P::BorderColors],
            Declaration::BorderWidth(_) | Declaration::BorderWidthSide(..) => vec![P::BorderWidths],
            Declaration::BorderRadius(_) | Declaration::CornerRadius(..) => vec![P::BorderRadii],
            Declaration::Outline { .. } => vec![P::OutlineColor, P::OutlineWidth],
            Declaration::OutlineColor(_) => vec![P::OutlineColor],
            Declaration::OutlineWidth(_) => vec![P::OutlineWidth],
            Declaration::OutlineOffset(_) => vec![P::OutlineOffset],
            Declaration::Padding(_) | Declaration::PaddingSide(..) => vec![P::Padding],
            Declaration::Margin(_) | Declaration::MarginSide(..) => vec![P::Margin],
            Declaration::MinWidth(_) => vec![P::MinWidth],
            Declaration::MinHeight(_) => vec![P::MinHeight],
            Declaration::Opacity(_) => vec![P::Opacity],
            Declaration::FontSize(_) => vec![P::FontSize],
            Declaration::Dpi(_) => vec![P::Dpi],
            Declaration::BoxShadow(_) => vec![P::BoxShadow],
            Declaration::TextShadow(_) => vec![P::TextShadow],
            Declaration::IconShadow(_) => vec![P::IconShadow],
            Declaration::IconTransform(_) => vec![P::IconTransform],
            Declaration::CaretColor { secondary, .. } => vec![if *secondary { P::SecondaryCaretColor } else { P::CaretColor }],
            Declaration::Extra(id) => match self.extras.get(id.0).map(|e| &e.name) {
                Some(CssExtraName::Known(i)) => P::ALL.into_iter().filter(|p| p.named(CSS_EXTRA_PROPERTIES[*i].name)).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    pub const fn priority(&self) -> u32 { self.priority }
    pub(crate) fn with_priority(&self, priority: u32) -> Self { Self { priority, ..self.clone() } }

    pub(crate) fn image_url(&self, reference: CssImageReference) -> Option<&CssImageUrl> {
        (reference.owner == self.image_owner).then(|| self.image_urls.get(reference.index)).flatten()
    }

    pub(crate) fn image_reference(&self, id: CssImageUrlId) -> Result<CssImageReference, CssError> {
        self.image_urls.get(id.0).ok_or_else(ctx_err)?;
        Ok(CssImageReference { owner: self.image_owner, index: id.0 })
    }

    pub(crate) fn icon_image_source(&self, reference: CssIconImageReference) -> Option<Result<CssImageSource, CssError>> {
        if reference.owner != self.image_owner {
            return None;
        }
        let Some(CssIconSourceValue::Image(id)) = self.icon_sources.get(reference.index) else {
            return Some(Err(ctx_err()));
        };
        let scope = CssColorScope::new(&[self]);
        let palette = crate::css_image::css_palette("default", reference.color, &scope);
        Some(id.resolve(&CssImageCompute {
            sheet: self,
            color: reference.color,
            scope: &scope,
            lengths: CssLengthContext::DEFAULT,
            palette: &palette,
        }))
    }

    pub(crate) fn rule_count(&self) -> usize { self.rules.len() }
}

pub(crate) fn resolve_css_bindings_scoped(scopes: &[&[&CssStylesheet]], path: &[CssNode]) -> Result<Vec<String>, CssError> {
    if path.is_empty() || scopes.len() != path.len() {
        return Err(ctx_err());
    }
    let mut selected: &[String] = &[];
    for (depth, scope) in scopes.iter().enumerate() {
        let mut winner: Option<(Rank, &CssBindingValue)> = None;
        for (pi, provider) in scope.iter().enumerate() {
            for (ri, rule) in provider.rules.iter().enumerate() {
                if !rule.declarations.iter().any(|d| matches!(d, Declaration::KeyBindings(_))) {
                    continue;
                }
                let Some(spec) = rule.specificity(&path[..=depth]) else { continue; };
                for (di, decl) in rule.declarations.iter().enumerate() {
                    if let Declaration::KeyBindings(id) = decl {
                        let rank = Rank { priority: provider.priority, provider: pi, specificity: spec, rule: ri, declaration: di };
                        if winner.as_ref().is_none_or(|(old, _)| rank >= *old) {
                            winner = Some((rank, &provider.binding_values[id.0]));
                        }
                    }
                }
            }
        }
        selected = match winner {
            Some((_, CssBindingValue::Inherit)) => selected,
            Some((_, CssBindingValue::Names(names))) => names,
            None => &[],
        };
    }
    Ok(selected.to_vec())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CssPropertyOverride {
    pub priority: u32,
    pub provider: usize,
    pub color: Option<ProfiledColor>,
    pub background: Option<ProfiledColor>,
    pub font_size: Option<f64>,
}

impl CssPropertyOverride {
    fn rank(self) -> Rank {
        Rank { priority: self.priority, provider: self.provider, specificity: Specificity { ids: 0, classes: 0, names: 0 }, rule: 0, declaration: 0 }
    }
}

#[derive(Clone)]
pub(crate) struct CssCascade {
    depth: usize,
    result: CssComputedStyle,
    color: ProfiledColor,
    size: f64,
    extras: Vec<Arc<str>>,
    layer_images: Vec<Option<CssImage>>,
}

impl CssCascade {
    pub(crate) fn depth(&self) -> usize { self.depth }
    pub(crate) fn computed(&self) -> &CssComputedStyle { &self.result }
}

pub(crate) fn resolve_css_scoped_resuming(
    providers: &[&[&CssStylesheet]],
    overrides: &[Option<CssPropertyOverride>],
    style_inputs: &[CssStyleInputs],
    path: &[CssNode],
    resume: Option<&CssCascade>,
) -> Result<CssCascade, CssError> {
    if providers.len() != path.len() || overrides.len() != path.len() || style_inputs.len() != path.len() {
        return Err(ctx_err());
    }
    resolve_css_cascade(&[], Some(providers), Some(overrides), Some(style_inputs), path, resume)
}

pub(crate) fn resolve_css_font_properties(
    providers: &[&CssStylesheet],
    path: &[CssNode],
    inherited: &crate::text_attributes::TextFontDescription,
    initial: &CssFontInputs,
    override_: Option<&CssFontOverride>,
) -> Result<CssFontProperties, CssError> {
    if path.is_empty() { return Err(ctx_err()); }
    let mut winners: [Option<(Rank, &CssFontValue)>; 5] = [None; 5];
    for (pi, provider) in providers.iter().enumerate() {
        for (ri, rule) in provider.rules.iter().enumerate() {
            if !rule.declarations.iter().any(|d| matches!(d, Declaration::Font(_))) { continue; }
            let Some(spec) = rule.specificity(path) else { continue; };
            for (di, decl) in rule.declarations.iter().enumerate() {
                if let Declaration::Font(id) = decl {
                    let val = &provider.font_values[id.0];
                    let rank = Rank { priority: provider.priority, provider: pi, specificity: spec, rule: ri, declaration: di };
                    let slot = &mut winners[val.property().index()];
                    if slot.as_ref().is_none_or(|(prev, _)| rank >= *prev) {
                        *slot = Some((rank, val));
                    }
                }
            }
        }
    }
    let mut props = CssFontProperties::default();
    for (_, val) in winners.iter().flatten() {
        match val {
            CssFontValue::Family(f) => props.family = Some(f.to_string()),
            CssFontValue::Style(s) => props.style = Some(*s),
            CssFontValue::Variant(v) => props.variant = Some(*v),
            CssFontValue::Weight(w) => props.weight = Some(*w),
            CssFontValue::Stretch(s) => props.stretch = Some(*s),
            CssFontValue::RelativeWeight { bolder } => {
                props.relative_weight = Some(*bolder);
                props.weight = Some(if *bolder {
                    if inherited.weight < 400 { 400 } else if inherited.weight < 600 { 700 } else { 900 }
                } else if inherited.weight > 700 { 700 } else if inherited.weight > 500 { 400 } else { 100 });
            }
            CssFontValue::Initial(p) => props.copy_property(*p, &crate::text_attributes::TextFontDescription {
                family: Some(initial.family.clone()), ..Default::default()
            }),
            CssFontValue::Inherit(p) => {
                props.inherited_fields |= 1 << p.index();
                props.copy_property(*p, inherited);
            }
        }
    }
    if let Some(ov) = override_ {
        if ov.provider >= providers.len() { return Err(ctx_err()); }
        let rank = ov.rank();
        let applies = |p: CssFontProperty| winners[p.index()].as_ref().is_none_or(|(prev, _)| rank >= *prev);
        if ov.properties.family.is_some() && applies(CssFontProperty::Family) {
            props.family = ov.properties.family.clone();
            props.inherited_fields &= !(1 << CssFontProperty::Family.index());
        }
        if ov.properties.style.is_some() && applies(CssFontProperty::Style) {
            props.style = ov.properties.style;
            props.inherited_fields &= !(1 << CssFontProperty::Style.index());
        }
        if ov.properties.variant.is_some() && applies(CssFontProperty::Variant) {
            props.variant = ov.properties.variant;
            props.inherited_fields &= !(1 << CssFontProperty::Variant.index());
        }
        if ov.properties.weight.is_some() && applies(CssFontProperty::Weight) {
            props.weight = ov.properties.weight;
            props.relative_weight = None;
            props.inherited_fields &= !(1 << CssFontProperty::Weight.index());
        }
        if ov.properties.stretch.is_some() && applies(CssFontProperty::Stretch) {
            props.stretch = ov.properties.stretch;
            props.inherited_fields &= !(1 << CssFontProperty::Stretch.index());
        }
    }
    Ok(props)
}

const COLOR: usize = 0;
const BACKGROUND: usize = 1;
const BORDER: usize = 2;
const BORDER_WIDTH: usize = 3;
const FONT_SIZE: usize = 4;
const BACKGROUND_IMAGE: usize = 5;
const PADDING_FIRST: usize = 6;
const MARGIN_FIRST: usize = PADDING_FIRST + BOX_SIDES;
const MIN_WIDTH: usize = MARGIN_FIRST + BOX_SIDES;
const MIN_HEIGHT: usize = MIN_WIDTH + 1;
const RADIUS_FIRST: usize = MIN_HEIGHT + 1;
const ICON_EFFECT: usize = RADIUS_FIRST + CORNER_COUNT;
const CARET_COLOR: usize = ICON_EFFECT + 1;
const SECONDARY_CARET_COLOR: usize = CARET_COLOR + 1;
const BOX_SHADOW: usize = SECONDARY_CARET_COLOR + 1;
const OPACITY: usize = BOX_SHADOW + 1;
const DPI: usize = OPACITY + 1;
const BORDER_RIGHT_COLOR: usize = DPI + 1;
const BORDER_BOTTOM_COLOR: usize = BORDER_RIGHT_COLOR + 1;
const BORDER_LEFT_COLOR: usize = BORDER_BOTTOM_COLOR + 1;
const BORDER_RIGHT_WIDTH: usize = BORDER_LEFT_COLOR + 1;
const BORDER_BOTTOM_WIDTH: usize = BORDER_RIGHT_WIDTH + 1;
const BORDER_LEFT_WIDTH: usize = BORDER_BOTTOM_WIDTH + 1;
const BORDER_STYLE_FIRST: usize = BORDER_LEFT_WIDTH + 1;
const OUTLINE_COLOR: usize = BORDER_STYLE_FIRST + BOX_SIDES;
const OUTLINE_WIDTH: usize = OUTLINE_COLOR + 1;
const OUTLINE_OFFSET: usize = OUTLINE_WIDTH + 1;
const OUTLINE_STYLE: usize = OUTLINE_OFFSET + 1;
const OUTLINE_RADIUS_FIRST: usize = OUTLINE_STYLE + 1;
const BORDER_IMAGE_SLICE: usize = OUTLINE_RADIUS_FIRST + CORNER_COUNT;
const BORDER_IMAGE_WIDTH: usize = BORDER_IMAGE_SLICE + 1;
const BORDER_IMAGE_REPEAT: usize = BORDER_IMAGE_WIDTH + 1;
const BORDER_IMAGE_SOURCE: usize = BORDER_IMAGE_REPEAT + 1;
const ICON_TRANSFORM: usize = BORDER_IMAGE_SOURCE + 1;
const ICON_SOURCE: usize = ICON_TRANSFORM + 1;
const ICON_SHADOW: usize = ICON_SOURCE + 1;
const TEXT_SHADOW: usize = ICON_SHADOW + 1;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Rank { priority: u32, provider: usize, specificity: Specificity, rule: usize, declaration: usize }

#[derive(Clone, Copy)]
enum Value {
    Color(PaintColor),
    Length(CssBorderLength),
    BorderWidth(CssBorderWidthValue),
    BorderStyle(CssBorderStyleValue),
    FontSize(CssFontSize),
    Opacity(Option<f64>),
    Dpi(CssDpiValue),
    Image,
    BorderImageSource,
    BorderImageSlice(CssBorderImageValue<CssBorderImageSlices>),
    BorderImageWidth(CssBorderImageValue<[CssBorderImageWidthValue; BOX_SIDES]>),
    BorderImageRepeat(CssBorderImageValue<[CssBorderImageRepeat; BORDER_IMAGE_AXES]>),
    Radius(CssCornerRadius),
    OutlineRadius(CssOutlineRadiusValue),
    OutlineColor(CssOutlineColorValue),
    IconEffect(Option<CssIconEffect>),
    IconTransform(CssIconTransformId),
    IconSource(CssIconSourceId),
    BoxShadow(CssShadowValueId),
    IconShadow(CssShadowValueId),
    TextShadow(CssShadowValueId),
}

#[derive(Clone, Copy)]
struct Winner { rank: Rank, value: Value }

fn winning_declaration<'a>(w: Winner, providers: &[&'a CssStylesheet]) -> &'a Declaration {
    &providers[w.rank.provider].rules[w.rank.rule].declarations[w.rank.declaration]
}

fn set_winner(slot: &mut Option<Winner>, cand: Winner) {
    if slot.as_ref().is_none_or(|w| cand.rank >= w.rank) { *slot = Some(cand); }
}

fn winner_color(scope: &CssColorScope<'_>, w: Option<Winner>, cur: ProfiledColor, unset: ProfiledColor, init: ProfiledColor) -> ProfiledColor {
    match w.map(|w| w.value) {
        Some(Value::Color(c)) => scope.paint(c, cur).unwrap_or(init),
        _ => unset,
    }
}

fn winner_radius(w: Option<Winner>, lengths: CssLengthContext) -> CssCornerRadius {
    match w.map(|w| w.value) { Some(Value::Radius(v)) => v.compute(lengths), _ => CssCornerRadius::ZERO }
}

fn winner_margin(w: Option<Winner>, l: CssLengthContext) -> Result<i32, CssError> {
    match w.map(|w| w.value) {
        Some(Value::Length(v)) => {
            let lim = f64::from(MAX_CSS_LENGTH);
            Ok(v.resolve_signed(l.font_size, l.default_size, l.dpi)?.round().clamp(-lim, lim) as i32)
        }
        _ => Ok(0),
    }
}

fn winner_length(w: Option<Winner>, fs: f64, ds: f64, dpi: f64) -> Result<u32, CssError> {
    match w.map(|w| w.value) {
        Some(Value::Length(v)) => Ok(v.resolve_signed(fs, ds, dpi)?.round().clamp(0.0, f64::from(MAX_CSS_LENGTH)) as u32),
        _ => Ok(0),
    }
}

fn resolve_css_cascade(
    providers: &[&CssStylesheet],
    scopes: Option<&[&[&CssStylesheet]]>,
    overrides: Option<&[Option<CssPropertyOverride>]>,
    style_inputs: Option<&[CssStyleInputs]>,
    path: &[CssNode],
    resume: Option<&CssCascade>,
) -> Result<CssCascade, CssError> {
    if path.is_empty() { return Err(ctx_err()); }
    let black = ProfiledColor::from_pixel(RgbaPixel::BLACK, RgbProfile::Srgb);
    let transparent = ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb);
    let mut inherited_color = black;
    let mut inherited_size = DEFAULT_CSS_FONT_SIZE;
    let mut inherited_opacity = 1.0;
    let mut inherited_dpi = crate::style_values::STYLE_FONT_DEFAULT_DPI;
    let mut inherited_icon_effect = CssIconEffect::None;
    let mut inherited_caret_colors: Option<[ProfiledColor; 2]> = None;
    let mut inherited_shadows = CssBoxShadows::default();
    let mut result = CssComputedStyle {
        minimum_width: 0, minimum_height: 0, color: black, caret_color: black, secondary_caret_color: black,
        background: transparent, background_image: None, background_clip: CssBackgroundBox::Border,
        box_shadows: CssBoxShadows::default(), border: black, border_right: black, border_bottom: black,
        border_left: black, border_width: 0, border_widths: CssBorderWidths::default(),
        border_styles: CssBorderStyles::default(), border_radii: CssBorderRadii::default(),
        border_image: CssBorderImageValues::default(), border_image_source: None,
        outline: CssOutline { width: 0.0, offset: 0.0, style: CssBorderStyle::None, color: black, radii: CssBorderRadii::default() },
        padding: WidgetPaintPadding::default(), margin: CssInsets::default(),
        font_size: inherited_size, dpi: inherited_dpi, opacity: 1.0,
        icon_effect: inherited_icon_effect, icon_transform: CssIconTransform::default(),
        icon_source: Some(CssIconSource::Builtin { foreground: black, background: transparent }),
        icon_shadows: CssIconShadows::default(), text_shadows: CssIconShadows::default(),
        text_decoration: CssTextDecoration { line: CssTextDecorationLine::None, style: CssTextDecorationStyle::Solid, color: black },
        letter_spacing: 0.0, font_features: None, transitions: Vec::new().into(), animations: Vec::new().into(),
    };
    let initial_extras = css_extra_initial_values();
    let mut extras = initial_extras.clone();
    let mut inherited_layer_images: Vec<Option<CssImage>> = vec![None];
    let mut first = 1;
    if let Some(res) = resume.filter(|r| (1..path.len()).contains(&r.depth)) {
        first = res.depth + 1;
        result = res.result.clone();
        inherited_color = res.color;
        inherited_size = res.size;
        inherited_dpi = result.dpi;
        inherited_opacity = result.opacity;
        inherited_icon_effect = result.icon_effect;
        inherited_shadows = result.box_shadows;
        inherited_caret_colors = Some([result.caret_color, result.secondary_caret_color]);
        extras = res.extras.clone();
        inherited_layer_images = res.layer_images.clone();
    }
    for depth in first..=path.len() {
        let providers = scopes.map_or(providers, |c| c[depth - 1]);
        let color_scope = CssColorScope::new(providers);
        let mut winners: [Option<Winner>; PROPERTY_COUNT] = [None; PROPERTY_COUNT];
        let mut extra_winners: Vec<Option<(Rank, &CssExtraSpecified)>> = vec![None; CSS_EXTRA_PROPERTIES.len()];
        for (pi, provider) in providers.iter().enumerate() {
            for (ri, rule) in provider.rules.iter().enumerate() {
                let Some(spec) = rule.specificity(&path[..depth]) else { continue; };
                for (di, decl) in rule.declarations.iter().copied().enumerate() {
                    let rank = Rank { priority: provider.priority, provider: pi, specificity: spec, rule: ri, declaration: di };
                    let mut set = |idx: usize, value: Value| set_winner(&mut winners[idx], Winner { rank, value });
                    match decl {
                        Declaration::KeyBindings(_) | Declaration::Font(_) => {}
                        Declaration::Extra(id) => {
                            if let Some(CssExtraValue { name: CssExtraName::Known(i), value }) = provider.extras.get(id.0)
                                && extra_winners[*i].is_none_or(|(old, _)| rank >= old) {
                                    extra_winners[*i] = Some((rank, value));
                                }
                        }
                        Declaration::BoxShadow(v) => set(BOX_SHADOW, Value::BoxShadow(v)),
                        Declaration::IconShadow(v) => set(ICON_SHADOW, Value::IconShadow(v)),
                        Declaration::TextShadow(v) => set(TEXT_SHADOW, Value::TextShadow(v)),
                        Declaration::Padding(p) => for (i, v) in p.into_iter().enumerate() { set(PADDING_FIRST + i, Value::Length(v)); },
                        Declaration::PaddingSide(s, v) => set(PADDING_FIRST + s.index(), Value::Length(v)),
                        Declaration::Margin(m) => for (i, v) in m.into_iter().enumerate() { set(MARGIN_FIRST + i, Value::Length(v)); },
                        Declaration::MarginSide(s, v) => set(MARGIN_FIRST + s.index(), Value::Length(v)),
                        Declaration::BorderRadius(r) => for (i, v) in r.corners().into_iter().enumerate() { set(RADIUS_FIRST + i, Value::Radius(v)); },
                        Declaration::CornerRadius(c, v) => set(RADIUS_FIRST + c.index(), Value::Radius(v)),
                        Declaration::Color(v) => set(COLOR, Value::Color(v)),
                        Declaration::CaretColor { secondary, value } => set(if secondary { SECONDARY_CARET_COLOR } else { CARET_COLOR }, Value::Color(value)),
                        Declaration::Background(v) => set(BACKGROUND, Value::Color(v)),
                        Declaration::BackgroundImage(_) => set(BACKGROUND_IMAGE, Value::Image),
                        Declaration::BorderImage(v) => {
                            set(BORDER_IMAGE_SOURCE, Value::BorderImageSource);
                            set(BORDER_IMAGE_SLICE, Value::BorderImageSlice(v.slices));
                            set(BORDER_IMAGE_WIDTH, Value::BorderImageWidth(v.widths));
                            set(BORDER_IMAGE_REPEAT, Value::BorderImageRepeat(v.repeat));
                        }
                        Declaration::BorderImageSlice(v) => set(BORDER_IMAGE_SLICE, Value::BorderImageSlice(v)),
                        Declaration::BorderImageSource(_) => set(BORDER_IMAGE_SOURCE, Value::BorderImageSource),
                        Declaration::BorderImageWidth(v) => set(BORDER_IMAGE_WIDTH, Value::BorderImageWidth(v)),
                        Declaration::BorderImageRepeat(v) => set(BORDER_IMAGE_REPEAT, Value::BorderImageRepeat(v)),
                        Declaration::Border(cs) => for (s, c) in Side::ALL.into_iter().zip(cs) { set(s.border_color_index(), Value::Color(c)); },
                        Declaration::BorderSide(s, c) => set(s.border_color_index(), Value::Color(c)),
                        Declaration::BorderWidth(vs) => for (s, v) in Side::ALL.into_iter().zip(vs) { set(s.border_width_index(), Value::BorderWidth(v)); },
                        Declaration::BorderWidthSide(s, v) => set(s.border_width_index(), Value::BorderWidth(v)),
                        Declaration::Outline { color, width, style } => {
                            set(OUTLINE_COLOR, Value::OutlineColor(color));
                            set(OUTLINE_WIDTH, Value::BorderWidth(width));
                            set(OUTLINE_STYLE, Value::BorderStyle(style));
                        }
                        Declaration::OutlineColor(v) => set(OUTLINE_COLOR, Value::OutlineColor(v)),
                        Declaration::OutlineWidth(v) => set(OUTLINE_WIDTH, Value::BorderWidth(v)),
                        Declaration::OutlineOffset(v) => set(OUTLINE_OFFSET, Value::BorderWidth(v)),
                        Declaration::OutlineStyle(v) => set(OUTLINE_STYLE, Value::BorderStyle(v)),
                        Declaration::OutlineRadii(vs) => for (i, v) in vs.into_iter().enumerate() { set(OUTLINE_RADIUS_FIRST + i, Value::OutlineRadius(v)); },
                        Declaration::OutlineCornerRadius(c, v) => set(OUTLINE_RADIUS_FIRST + c.index(), Value::OutlineRadius(v)),
                        Declaration::BorderStyle(vs) => for (i, v) in vs.into_iter().enumerate() { set(BORDER_STYLE_FIRST + i, Value::BorderStyle(v)); },
                        Declaration::BorderStyleSide(s, v) => set(BORDER_STYLE_FIRST + s.index(), Value::BorderStyle(v)),
                        Declaration::MinWidth(v) => set(MIN_WIDTH, Value::Length(v)),
                        Declaration::MinHeight(v) => set(MIN_HEIGHT, Value::Length(v)),
                        Declaration::FontSize(v) => set(FONT_SIZE, Value::FontSize(v)),
                        Declaration::Opacity(v) => set(OPACITY, Value::Opacity(v)),
                        Declaration::Dpi(v) => set(DPI, Value::Dpi(v)),
                        Declaration::IconEffect(v) => set(ICON_EFFECT, Value::IconEffect(v)),
                        Declaration::IconTransform(id) => set(ICON_TRANSFORM, Value::IconTransform(id)),
                        Declaration::IconSource(id) => set(ICON_SOURCE, Value::IconSource(id)),
                    }
                }
            }
        }
        if let Some(ov) = overrides.and_then(|o| o[depth - 1]) {
            if ov.provider >= providers.len() { return Err(ctx_err()); }
            let rank = ov.rank();
            if let Some(size) = ov.font_size {
                if !size.is_finite() || size < 0.0 { return Err(ctx_err()); }
                set_winner(&mut winners[FONT_SIZE], Winner { rank, value: Value::FontSize(CssFontSize::Pixels(size)) });
            }
            for (prop, col) in [(COLOR, ov.color), (BACKGROUND, ov.background)] {
                if let Some(col) = col {
                    set_winner(&mut winners[prop], Winner { rank, value: Value::Color(PaintColor::Fixed(col)) });
                }
            }
        }
        let color = winner_color(&color_scope, winners[COLOR], inherited_color, inherited_color, black);
        let cur_input = style_inputs.and_then(|i| i.get(depth - 1));
        let initial_dpi = cur_input.and_then(|i| i.font.dpi).unwrap_or(crate::style_values::STYLE_FONT_DEFAULT_DPI);
        let dpi = match winners[DPI].map(|w| w.value) {
            Some(Value::Dpi(CssDpiValue::Number(v))) => v,
            Some(Value::Dpi(CssDpiValue::Initial)) => initial_dpi,
            _ if depth == 1 => initial_dpi,
            _ => inherited_dpi,
        };
        let default_font_size = cur_input.cloned().unwrap_or_default().font.pixels(dpi)?;
        let parent_size = if depth == 1 { default_font_size } else { inherited_size };
        let mut font_size = match winners[FONT_SIZE].map(|w| w.value) {
            Some(Value::FontSize(v)) => v.resolve(dpi, parent_size, default_font_size)?,
            _ if depth == 1 => default_font_size,
            _ => inherited_size,
        };
        let modifier_size = overrides.and_then(|o| o.get(depth - 1)).and_then(Option::as_ref).and_then(|o| o.font_size);
        if modifier_size.is_none()
            && let Some(legacy) = cur_input.and_then(|i| i.font.legacy_size) {
                font_size = legacy.pixels(dpi)?;
            }
        let lengths = CssLengthContext { font_size, default_size: default_font_size, dpi };
        let mut border_styles = [CssBorderStyle::None; BOX_SIDES];
        let mut border_widths = [0.0; BOX_SIDES];
        let inherited_widths = result.border_widths.sides();
        for side in Side::ALL {
            let i = side.index();
            border_styles[i] = match winners[BORDER_STYLE_FIRST + i].map(|w| w.value) {
                Some(Value::BorderStyle(CssBorderStyleValue::Style(s))) => s,
                Some(Value::BorderStyle(CssBorderStyleValue::Inherit)) => result.border_styles.sides()[i],
                _ => CssBorderStyle::None,
            };
            if !border_styles[i].suppresses_width() {
                border_widths[i] = if let Some(w) = cur_input.and_then(|inp| inp.legacy_border_width) {
                    f64::from(w)
                } else {
                    match winners[side.border_width_index()].map(|w| w.value) {
                        Some(Value::BorderWidth(CssBorderWidthValue::Length(l))) => l.resolve(font_size, default_font_size, dpi)?,
                        Some(Value::BorderWidth(CssBorderWidthValue::Inherit)) => inherited_widths[i],
                        _ => 0.0,
                    }
                };
            }
        }
        let border_widths = CssBorderWidths::from_sides(border_widths);
        let outline_style = match winners[OUTLINE_STYLE].map(|w| w.value) {
            Some(Value::BorderStyle(CssBorderStyleValue::Style(s))) => s,
            Some(Value::BorderStyle(CssBorderStyleValue::Inherit)) => result.outline.style,
            _ => CssBorderStyle::None,
        };
        let outline_width = if outline_style.suppresses_width() { 0.0 } else {
            match winners[OUTLINE_WIDTH].map(|w| w.value) {
                Some(Value::BorderWidth(CssBorderWidthValue::Length(v))) => v.resolve(font_size, default_font_size, dpi)?,
                Some(Value::BorderWidth(CssBorderWidthValue::Inherit)) => result.outline.width,
                _ => 0.0,
            }
        };
        let outline_offset = match winners[OUTLINE_OFFSET].map(|w| w.value) {
            Some(Value::BorderWidth(CssBorderWidthValue::Length(v))) => v.resolve_signed(font_size, default_font_size, dpi)?,
            Some(Value::BorderWidth(CssBorderWidthValue::Inherit)) => result.outline.offset,
            _ => 0.0,
        };
        let outline_color = match winners[OUTLINE_COLOR].map(|w| w.value) {
            Some(Value::OutlineColor(CssOutlineColorValue::Color(v))) => color_scope.paint(v, color).unwrap_or(color),
            Some(Value::OutlineColor(CssOutlineColorValue::Inherit)) => result.outline.color,
            _ => color,
        };
        let outline_corner = |c: Corner| match winners[OUTLINE_RADIUS_FIRST + c.index()].map(|w| w.value) {
            Some(Value::OutlineRadius(CssOutlineRadiusValue::Radius(v))) => v.compute(lengths),
            Some(Value::OutlineRadius(CssOutlineRadiusValue::Inherit)) => result.outline.radii.corners()[c.index()],
            _ => CssCornerRadius::ZERO,
        };
        let outline = CssOutline {
            width: outline_width, offset: outline_offset, style: outline_style, color: outline_color,
            radii: CssBorderRadii {
                top_left: outline_corner(Corner::TopLeft), top_right: outline_corner(Corner::TopRight),
                bottom_right: outline_corner(Corner::BottomRight), bottom_left: outline_corner(Corner::BottomLeft),
            },
        };
        let resolve_shadow_winner = |w: Winner, inh| {
            let (Value::BoxShadow(id) | Value::IconShadow(id) | Value::TextShadow(id)) = w.value else { return Err(ctx_err()); };
            resolve_shadows(&providers[w.rank.provider].shadow_values[id.0], inh, color, font_size, default_font_size, dpi, &color_scope)
        };
        let box_shadows = match winners[BOX_SHADOW] { Some(w) => resolve_shadow_winner(w, inherited_shadows)?, None => CssBoxShadows::default() };
        let icon_shadows = match winners[ICON_SHADOW] { Some(w) => CssIconShadows::new(resolve_shadow_winner(w, result.icon_shadows.0)?.shadows())?, None => result.icon_shadows };
        let text_shadows = match winners[TEXT_SHADOW] { Some(w) => CssIconShadows::new(resolve_shadow_winner(w, result.text_shadows.0)?.shadows())?, None => result.text_shadows };
        let mut border_image = CssBorderImageValues::default();
        match winners[BORDER_IMAGE_SLICE].map(|w| w.value) {
            Some(Value::BorderImageSlice(CssBorderImageValue::Value(s))) => { border_image.slices = s.sides; border_image.fill = s.fill; }
            Some(Value::BorderImageSlice(CssBorderImageValue::Inherit)) => { border_image.slices = result.border_image.slices; border_image.fill = result.border_image.fill; }
            _ => {}
        }
        border_image.widths = match winners[BORDER_IMAGE_WIDTH].map(|w| w.value) {
            Some(Value::BorderImageWidth(CssBorderImageValue::Value(ws))) => {
                let mut out = border_image.widths;
                for (dst, v) in out.iter_mut().zip(ws) {
                    *dst = match v {
                        CssBorderImageWidthValue::Multiplier(m) => CssBorderImageWidth::Multiplier(m),
                        CssBorderImageWidthValue::Percent(p) => CssBorderImageWidth::Percent(p),
                        CssBorderImageWidthValue::Length(l) => CssBorderImageWidth::Pixels(l.resolve(font_size, default_font_size, dpi)?),
                    };
                }
                out
            }
            Some(Value::BorderImageWidth(CssBorderImageValue::Inherit)) => result.border_image.widths,
            _ => border_image.widths,
        };
        border_image.repeat = match winners[BORDER_IMAGE_REPEAT].map(|w| w.value) {
            Some(Value::BorderImageRepeat(CssBorderImageValue::Value(r))) => r,
            Some(Value::BorderImageRepeat(CssBorderImageValue::Inherit)) => result.border_image.repeat,
            _ => border_image.repeat,
        };
        extras = css_cascade_extras(&extra_winners, &extras, &initial_extras);
        let palette = crate::css_image::css_palette(css_extra_text(&extras, "-gtk-icon-palette"), color, &color_scope);
        let img_in = |rank: Rank| CssImageCompute { sheet: providers[rank.provider], color, scope: &color_scope, lengths, palette: &palette };
        let layer_images = match winners[BACKGROUND_IMAGE] {
            Some(w) => match winning_declaration(w, providers) {
                Declaration::BackgroundImage(id) => match providers[w.rank.provider].background_images.get(id.0) {
                    Some(CssBackgroundImageValue::Layers(layers)) => {
                        let input = img_in(w.rank);
                        layers.iter().map(|l| l.as_ref().map(|img| img.compute(&input)).transpose()).collect::<Result<Vec<_>, _>>()?
                    }
                    Some(CssBackgroundImageValue::Inherit) => inherited_layer_images.clone(),
                    Some(CssBackgroundImageValue::Initial) => vec![None],
                    None => return Err(ctx_err()),
                },
                _ => return Err(ctx_err()),
            },
            None => vec![None],
        };
        let (background_image, background_clip) = crate::css_image::css_background_layers(
            layer_images.clone(),
            &CssBackgroundTexts {
                position: css_extra_text(&extras, "background-position"),
                size: css_extra_text(&extras, "background-size"),
                repeat: css_extra_text(&extras, "background-repeat"),
                origin: css_extra_text(&extras, "background-origin"),
                clip: css_extra_text(&extras, "background-clip"),
            },
            lengths,
        )?;
        inherited_layer_images = layer_images;
        let text = |name| css_extra_text(&extras, name);
        let (transitions, animations) = crate::css_animation::css_animation_lists(&crate::css_animation::CssAnimationTexts {
            transition_property: text("transition-property"),
            transition_duration: text("transition-duration"),
            transition_timing: text("transition-timing-function"),
            transition_delay: text("transition-delay"),
            animation_name: text("animation-name"),
            animation_duration: text("animation-duration"),
            animation_timing: text("animation-timing-function"),
            animation_iterations: text("animation-iteration-count"),
            animation_direction: text("animation-direction"),
            animation_play_state: text("animation-play-state"),
            animation_delay: text("animation-delay"),
            animation_fill: text("animation-fill-mode"),
        });
        let letter_spacing = match css_extra_index("letter-spacing").and_then(|i| extra_winners[i]).map(|(_, v)| v) {
            Some(CssExtraSpecified::Value(t)) => parse_css_numeric(t, 0, CssNumberFlags::LENGTH)
                .and_then(|c| c.length_percent(font_size, default_font_size, dpi))
                .map_or(0.0, |l| l.pixels),
            Some(CssExtraSpecified::Initial) => 0.0,
            _ => result.letter_spacing,
        };
        let border_image_source = match winners[BORDER_IMAGE_SOURCE] {
            Some(w) => {
                let val = match winning_declaration(w, providers) {
                    Declaration::BorderImageSource(v) => v,
                    Declaration::BorderImage(v) => &v.source,
                    _ => return Err(ctx_err()),
                };
                match val {
                    CssBorderImageValue::Value(img) => img.map(|id| id.resolve(&img_in(w.rank))).transpose()?,
                    CssBorderImageValue::Inherit => result.border_image_source.clone(),
                    CssBorderImageValue::Initial => None,
                }
            }
            None => None,
        };
        let background = winner_color(&color_scope, winners[BACKGROUND], color, transparent, transparent);
        let builtin_icon = Some(CssIconSource::Builtin { foreground: color, background });
        let icon_source = match winners[ICON_SOURCE] {
            Some(Winner { rank, value: Value::IconSource(id) }) => {
                let sheet = providers[rank.provider];
                match &sheet.icon_sources[id.0] {
                    CssIconSourceValue::None => None,
                    CssIconSourceValue::Image(_) => Some(CssIconSource::Image(CssIconImageReference { owner: sheet.image_owner, index: id.0, color })),
                    CssIconSourceValue::Inherit if depth > 1 => result.icon_source,
                    CssIconSourceValue::Builtin | CssIconSourceValue::Inherit => builtin_icon,
                }
            }
            _ => builtin_icon,
        };
        let icon_transform = match winners[ICON_TRANSFORM] {
            Some(Winner { rank, value: Value::IconTransform(id) }) => match &providers[rank.provider].icon_transforms[id.0] {
                CssIconTransformValue::Inherit => result.icon_transform.clone(),
                CssIconTransformValue::Operations(ops) => CssIconTransform::resolve(ops, font_size, default_font_size, dpi)?,
            },
            _ => CssIconTransform::default(),
        };
        result = CssComputedStyle {
            minimum_width: winner_length(winners[MIN_WIDTH], font_size, default_font_size, dpi)?,
            minimum_height: winner_length(winners[MIN_HEIGHT], font_size, default_font_size, dpi)?,
            color,
            caret_color: winner_color(&color_scope, winners[CARET_COLOR], color, inherited_caret_colors.map_or(color, |c| c[0]), color),
            secondary_caret_color: winner_color(&color_scope, winners[SECONDARY_CARET_COLOR], color, inherited_caret_colors.map_or(color, |c| c[1]), color),
            background, background_image, background_clip, box_shadows,
            border: winner_color(&color_scope, winners[BORDER], color, color, color),
            border_right: winner_color(&color_scope, winners[BORDER_RIGHT_COLOR], color, color, color),
            border_bottom: winner_color(&color_scope, winners[BORDER_BOTTOM_COLOR], color, color, color),
            border_left: winner_color(&color_scope, winners[BORDER_LEFT_COLOR], color, color, color),
            border_width: border_widths.top.round() as u32,
            border_widths, border_styles: CssBorderStyles::from_sides(border_styles),
            border_image, border_image_source, outline,
            border_radii: CssBorderRadii {
                top_left: winner_radius(winners[RADIUS_FIRST], lengths),
                top_right: winner_radius(winners[RADIUS_FIRST + 1], lengths),
                bottom_right: winner_radius(winners[RADIUS_FIRST + 2], lengths),
                bottom_left: winner_radius(winners[RADIUS_FIRST + 3], lengths),
            },
            padding: WidgetPaintPadding {
                top: winner_length(winners[PADDING_FIRST], font_size, default_font_size, dpi)?,
                right: winner_length(winners[PADDING_FIRST + 1], font_size, default_font_size, dpi)?,
                bottom: winner_length(winners[PADDING_FIRST + 2], font_size, default_font_size, dpi)?,
                left: winner_length(winners[PADDING_FIRST + 3], font_size, default_font_size, dpi)?,
            },
            margin: CssInsets {
                top: winner_margin(winners[MARGIN_FIRST], lengths)?,
                right: winner_margin(winners[MARGIN_FIRST + 1], lengths)?,
                bottom: winner_margin(winners[MARGIN_FIRST + 2], lengths)?,
                left: winner_margin(winners[MARGIN_FIRST + 3], lengths)?,
            },
            font_size, dpi,
            opacity: match winners[OPACITY].map(|w| w.value) {
                Some(Value::Opacity(None)) => inherited_opacity,
                Some(Value::Opacity(Some(v))) => v,
                _ => 1.0,
            },
            icon_effect: match winners[ICON_EFFECT].map(|w| w.value) {
                Some(Value::IconEffect(Some(e))) => e,
                _ => inherited_icon_effect,
            },
            icon_transform, icon_source, icon_shadows, text_shadows,
            text_decoration: css_text_decoration(&extras, color, &color_scope),
            letter_spacing,
            font_features: css_font_features(&extras),
            transitions, animations,
        };
        inherited_color = color;
        inherited_size = font_size;
        inherited_dpi = result.dpi;
        inherited_opacity = result.opacity;
        inherited_icon_effect = result.icon_effect;
        inherited_shadows = result.box_shadows;
        inherited_caret_colors = Some([result.caret_color, result.secondary_caret_color]);
    }
    Ok(CssCascade { depth: path.len(), result, color: inherited_color, size: inherited_size, extras, layer_images: inherited_layer_images })
}

fn resolve_shadows(
    value: &CssShadowValue,
    inherited: CssBoxShadows,
    color: ProfiledColor,
    font_size: f64,
    default_size: f64,
    dpi: f64,
    scope: &CssColorScope<'_>,
) -> Result<CssBoxShadows, CssError> {
    let transparent = ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb);
    match value {
        CssShadowValue::Inherit => Ok(inherited),
        CssShadowValue::Parsed(values) => {
            let mut resolved = CssBoxShadows::default();
            for (i, v) in values.iter().enumerate() {
                if i >= MAX_CSS_BOX_SHADOWS { return Err(ctx_err()); }
                let [hx, vy, blur, spread] = v.geometry;
                let len = |l: CssBorderLength| l.resolve_signed(font_size, default_size, dpi)
                    .map_err(|_| css_err(ErrorKind::InvalidGeometry, "css: invalid shadow geometry"));
                let sh = CssBoxShadow {
                    horizontal_offset: len(hx)?, vertical_offset: len(vy)?, blur_radius: len(blur)?,
                    spread: len(spread)?, color: scope.paint(v.color, color).unwrap_or(transparent), inset: v.inset,
                };
                sh.validate()?;
                resolved.values[i] = sh;
                resolved.count += 1;
            }
            Ok(resolved)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Color expressions & @define-color scope

#[derive(Clone, Copy, Debug)]
pub(crate) struct CssColorRef { owner: crate::identity::OwnerId, index: usize }

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CssColorExpr {
    Fixed(ProfiledColor),
    Current,
    Name(String),
    Shade(Box<Self>, f64),
    Alpha(Box<Self>, f64),
    Mix(Box<Self>, Box<Self>, f64),
}

#[derive(Debug)]
pub(crate) struct CssColorTable { owner: crate::identity::OwnerId, exprs: RefCell<Vec<CssColorExpr>> }

impl CssColorTable {
    fn intern(&self, expr: CssColorExpr) -> PaintColor {
        match expr {
            CssColorExpr::Fixed(c) => PaintColor::Fixed(c),
            CssColorExpr::Current => PaintColor::Current,
            e => {
                let mut exprs = self.exprs.borrow_mut();
                exprs.push(e);
                PaintColor::Expr(CssColorRef { owner: self.owner, index: exprs.len() - 1 })
            }
        }
    }
}

pub(crate) struct CssColorScope<'a> { sheets: Vec<&'a CssStylesheet> }

impl<'a> CssColorScope<'a> {
    pub fn new(providers: &[&'a CssStylesheet]) -> Self {
        let mut sheets: Vec<_> = providers.iter().copied().enumerate().collect();
        sheets.sort_by(|(li, l), (ri, r)| (r.priority, ri).cmp(&(l.priority, li)));
        Self { sheets: sheets.into_iter().map(|(_, s)| s).collect() }
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&'a CssColorExpr> {
        self.lookup_with_priority(name).map(|(_, e)| e)
    }

    pub(crate) fn lookup_with_priority(&self, name: &str) -> Option<(u32, &'a CssColorExpr)> {
        self.sheets.iter().find_map(|s| Some((s.priority, s.defined_color(name)?)))
    }

    pub(crate) fn paint(&self, color: PaintColor, current: ProfiledColor) -> Option<ProfiledColor> {
        match color {
            PaintColor::Fixed(c) => Some(c),
            PaintColor::Current => Some(current),
            PaintColor::Expr(r) => {
                let sheet = self.sheets.iter().find(|s| s.image_owner == r.owner)?;
                self.evaluate(sheet.color_exprs.get(r.index)?, current, &mut Vec::new())
            }
        }
    }

    pub(crate) fn evaluate(&self, expr: &CssColorExpr, current: ProfiledColor, names: &mut Vec<String>) -> Option<ProfiledColor> {
        let rgba = |c: ProfiledColor| {
            let c = c.convert(RgbProfile::Srgb).color;
            let [r, g, b] = c.channels();
            crate::color::GdkRgba::new(r, g, b, c.alpha())
        };
        let prof = |c: crate::color::GdkRgba| c.to_profiled(RgbProfile::Srgb).ok();
        match expr {
            CssColorExpr::Fixed(c) => Some(*c),
            CssColorExpr::Current => Some(current),
            CssColorExpr::Name(name) => {
                if names.iter().any(|n| n == name) { return None; }
                names.push(name.clone());
                let res = self.evaluate(self.lookup(name)?, current, names);
                names.pop();
                res
            }
            CssColorExpr::Shade(inner, f) => prof(crate::style_values::shade(rgba(self.evaluate(inner, current, names)?), *f)),
            CssColorExpr::Alpha(inner, f) => {
                let mut c = rgba(self.evaluate(inner, current, names)?);
                c.alpha = (c.alpha * f).clamp(0.0, 1.0);
                prof(c)
            }
            CssColorExpr::Mix(a, b, f) => {
                let (a, b) = (rgba(self.evaluate(a, current, names)?), rgba(self.evaluate(b, current, names)?));
                let m = |x: f64, y: f64| (x + (y - x) * f).clamp(0.0, 1.0);
                prof(crate::color::GdkRgba::new(m(a.red, b.red), m(a.green, b.green), m(a.blue, b.blue), m(a.alpha, b.alpha)))
            }
        }
    }
}

#[derive(Clone, Debug)]
struct CssKeyframes { name: String, frames: Vec<(Vec<f64>, Vec<Declaration>)> }

// ---------------------------------------------------------------------------------------------
// Extra CSS properties & font features

#[derive(Clone, Debug, PartialEq)] enum CssExtraSpecified { Inherit, Initial, Unset, Value(Arc<str>) }
#[derive(Clone, Debug, PartialEq)] enum CssExtraName { Known(usize), Style(Arc<str>) }
#[derive(Clone, Debug, PartialEq)] struct CssExtraValue { name: CssExtraName, value: CssExtraSpecified }

#[derive(Clone, Copy, Debug)]
enum CssExtraGrammar {
    Keyword(&'static [&'static str]),
    KeywordList(&'static [&'static str]),
    KeywordSet(&'static [&'static str]),
    BackgroundSize, BackgroundPosition, BackgroundRepeat,
    Length, Color, Times, Timings,
    Names { all: bool }, Iterations, Features { numeric: bool }, IconTheme, Palette, Engine,
}

struct CssExtraProperty { name: &'static str, inherited: bool, initial: &'static str, grammar: CssExtraGrammar }

const fn extra(name: &'static str, inherited: bool, initial: &'static str, grammar: CssExtraGrammar) -> CssExtraProperty {
    CssExtraProperty { name, inherited, initial, grammar }
}

const CSS_BOX_KEYWORDS: &[&str] = &["border-box", "padding-box", "content-box"];
const CSS_BLEND_MODES: &[&str] = &[
    "normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn",
    "hard-light", "soft-light", "difference", "exclusion", "color", "hue", "saturation", "luminosity",
];
const CSS_DECORATION_LINES: &[&str] = &["none", "underline", "line-through"];
const CSS_DECORATION_STYLES: &[&str] = &["solid", "double", "wavy"];
const CSS_DIRECTIONS: &[&str] = &["normal", "reverse", "alternate", "alternate-reverse"];
const CSS_PLAY_STATES: &[&str] = &["running", "paused"];
const CSS_FILL_MODES: &[&str] = &["none", "forwards", "backwards", "both"];
const CSS_TIMING_KEYWORDS: &[&str] = &["ease", "linear", "ease-in", "ease-out", "ease-in-out", "step-start", "step-end"];
const CSS_BORDER_STYLE_KEYWORDS: &[&str] = &["none", "hidden", "solid", "inset", "outset", "dotted", "dashed", "double", "groove", "ridge"];
const CSS_FONT_STYLES: &[&str] = &["normal", "italic", "oblique"];
const CSS_FONT_VARIANTS: &[&str] = &["normal", "small-caps"];
const CSS_FONT_WEIGHTS: &[&str] = &["normal", "bold", "bolder", "lighter", "100", "200", "300", "400", "500", "600", "700", "800", "900"];
const CSS_FONT_STRETCHES: &[&str] = &[
    "normal", "ultra-condensed", "extra-condensed", "condensed", "semi-condensed",
    "semi-expanded", "expanded", "extra-expanded", "ultra-expanded",
];

const CSS_EXTRA_PROPERTIES: &[CssExtraProperty] = &[
    extra("background-clip", false, "border-box", CssExtraGrammar::KeywordList(CSS_BOX_KEYWORDS)),
    extra("background-origin", false, "padding-box", CssExtraGrammar::KeywordList(CSS_BOX_KEYWORDS)),
    extra("background-size", false, "auto", CssExtraGrammar::BackgroundSize),
    extra("background-position", false, "left top", CssExtraGrammar::BackgroundPosition),
    extra("background-repeat", false, "repeat", CssExtraGrammar::BackgroundRepeat),
    extra("background-blend-mode", false, "normal", CssExtraGrammar::KeywordList(CSS_BLEND_MODES)),
    extra("letter-spacing", true, "0", CssExtraGrammar::Length),
    extra("text-decoration-line", false, "none", CssExtraGrammar::Keyword(CSS_DECORATION_LINES)),
    extra("text-decoration-color", false, "currentColor", CssExtraGrammar::Color),
    extra("text-decoration-style", false, "solid", CssExtraGrammar::Keyword(CSS_DECORATION_STYLES)),
    extra("font-kerning", true, "auto", CssExtraGrammar::Keyword(&["auto", "normal", "none"])),
    extra("font-variant-ligatures", true, "normal", CssExtraGrammar::KeywordSet(&[
        "normal", "none", "common-ligatures", "no-common-ligatures", "discretionary-ligatures",
        "no-discretionary-ligatures", "historical-ligatures", "no-historical-ligatures", "contextual", "no-contextual",
    ])),
    extra("font-variant-position", true, "normal", CssExtraGrammar::Keyword(&["normal", "sub", "super"])),
    extra("font-variant-caps", true, "normal", CssExtraGrammar::Keyword(&[
        "normal", "small-caps", "all-small-caps", "petite-caps", "all-petite-caps", "unicase", "titling-caps",
    ])),
    extra("font-variant-numeric", true, "normal", CssExtraGrammar::KeywordSet(&[
        "normal", "lining-nums", "oldstyle-nums", "proportional-nums", "tabular-nums",
        "diagonal-fractions", "stacked-fractions", "ordinal", "slashed-zero",
    ])),
    extra("font-variant-alternates", true, "normal", CssExtraGrammar::Keyword(&["normal", "historical-forms"])),
    extra("font-variant-east-asian", true, "normal", CssExtraGrammar::KeywordSet(&[
        "normal", "jis78", "jis83", "jis90", "jis04", "simplified", "traditional", "full-width", "proportional-width", "ruby",
    ])),
    extra("font-feature-settings", true, "normal", CssExtraGrammar::Features { numeric: false }),
    extra("font-variation-settings", true, "normal", CssExtraGrammar::Features { numeric: true }),
    extra("-gtk-icon-style", true, "requested", CssExtraGrammar::Keyword(&["requested", "full", "regular", "symbolic"])),
    extra("-gtk-icon-theme", true, "initial", CssExtraGrammar::IconTheme),
    extra("-gtk-icon-palette", true, "default", CssExtraGrammar::Palette),
    extra("transition-property", false, "all", CssExtraGrammar::Names { all: true }),
    extra("transition-duration", false, "0s", CssExtraGrammar::Times),
    extra("transition-timing-function", false, "ease", CssExtraGrammar::Timings),
    extra("transition-delay", false, "0s", CssExtraGrammar::Times),
    extra("animation-name", false, "none", CssExtraGrammar::Names { all: false }),
    extra("animation-duration", false, "0s", CssExtraGrammar::Times),
    extra("animation-timing-function", false, "ease", CssExtraGrammar::Timings),
    extra("animation-iteration-count", false, "1", CssExtraGrammar::Iterations),
    extra("animation-direction", false, "normal", CssExtraGrammar::KeywordList(CSS_DIRECTIONS)),
    extra("animation-play-state", false, "running", CssExtraGrammar::KeywordList(CSS_PLAY_STATES)),
    extra("animation-delay", false, "0s", CssExtraGrammar::Times),
    extra("animation-fill-mode", false, "none", CssExtraGrammar::KeywordList(CSS_FILL_MODES)),
    extra("engine", false, "none", CssExtraGrammar::Engine),
];

fn css_extra_index(property: &str) -> Option<usize> {
    CSS_EXTRA_PROPERTIES.iter().position(|e| e.name == property)
}

pub(crate) fn css_property_is_untyped(property: &str) -> bool {
    css_extra_index(property).is_some_and(|_| property != "engine")
        || matches!(
            property,
            "background" | "border" | "border-top" | "border-right" | "border-bottom" | "border-left"
                | "transition" | "animation" | "text-decoration" | "text-shadow"
                | "-gtk-icon-shadow" | "-gtk-icon-source" | "-gtk-icon-transform" | "-gtk-icon-effect"
                | "border-image" | "border-image-repeat"
        )
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CssExtraStyle {
    values: Vec<Arc<str>>,
    style_properties: BTreeMap<String, (Arc<str>, u32)>,
}

impl CssExtraStyle {
    pub fn value(&self, property: &str) -> Option<&str> {
        css_extra_index(property).and_then(|i| self.values.get(i).map(|v| &**v))
    }

    pub(crate) fn style_property_with_priority(&self, name: &str) -> Option<(&str, u32)> {
        self.style_properties.get(name).map(|(v, p)| (&**v, *p))
    }
}

fn css_extra_initial_values() -> Vec<Arc<str>> {
    CSS_EXTRA_PROPERTIES.iter().map(|p| Arc::from(p.initial)).collect()
}

fn css_cascade_extras(winners: &[Option<(Rank, &CssExtraSpecified)>], parent: &[Arc<str>], initial: &[Arc<str>]) -> Vec<Arc<str>> {
    winners
        .iter()
        .enumerate()
        .map(|(i, w)| match w.map(|(_, v)| v) {
            Some(CssExtraSpecified::Value(t)) => t.clone(),
            Some(CssExtraSpecified::Inherit) => parent[i].clone(),
            Some(CssExtraSpecified::Unset) | None if CSS_EXTRA_PROPERTIES[i].inherited => parent[i].clone(),
            _ => initial[i].clone(),
        })
        .collect()
}

fn css_extra_text<'v>(values: &'v [Arc<str>], property: &str) -> &'v str {
    css_extra_index(property).map_or("", |i| &values[i])
}

fn css_text_decoration(extras: &[Arc<str>], color: ProfiledColor, scope: &CssColorScope<'_>) -> CssTextDecoration {
    let line = match css_extra_text(extras, "text-decoration-line") {
        t if t.eq_ignore_ascii_case("underline") => CssTextDecorationLine::Underline,
        t if t.eq_ignore_ascii_case("line-through") => CssTextDecorationLine::LineThrough,
        _ => CssTextDecorationLine::None,
    };
    let style = match css_extra_text(extras, "text-decoration-style") {
        t if t.eq_ignore_ascii_case("double") => CssTextDecorationStyle::Double,
        t if t.eq_ignore_ascii_case("wavy") => CssTextDecorationStyle::Wavy,
        _ => CssTextDecorationStyle::Solid,
    };
    let color = parse_color_expr(css_extra_text(extras, "text-decoration-color"), 0)
        .ok()
        .and_then(|e| scope.evaluate(&e, color, &mut Vec::new()))
        .unwrap_or(color);
    CssTextDecoration { line, style, color }
}

fn css_font_features(extras: &[Arc<str>]) -> Option<Arc<str>> {
    const FEATURES: &[(&str, &str, &str)] = &[
        ("font-kerning", "normal", "kern 1"),
        ("font-kerning", "none", "kern 0"),
        ("font-variant-ligatures", "none", "liga 0, clig 0, dlig 0, hlig 0, calt 0"),
        ("font-variant-ligatures", "common-ligatures", "liga 1, clig 1"),
        ("font-variant-ligatures", "no-common-ligatures", "liga 0, clig 0"),
        ("font-variant-ligatures", "discretionary-ligatures", "dlig 1"),
        ("font-variant-ligatures", "no-discretionary-ligatures", "dlig 0"),
        ("font-variant-ligatures", "historical-ligatures", "hlig 1"),
        ("font-variant-ligatures", "no-historical-ligatures", "hlig 0"),
        ("font-variant-ligatures", "contextual", "calt 1"),
        ("font-variant-ligatures", "no-contextual", "calt 0"),
        ("font-variant-position", "sub", "subs 1"),
        ("font-variant-position", "super", "sups 1"),
        ("font-variant-caps", "small-caps", "smcp 1"),
        ("font-variant-caps", "all-small-caps", "c2sc 1, smcp 1"),
        ("font-variant-caps", "petite-caps", "pcap 1"),
        ("font-variant-caps", "all-petite-caps", "c2pc 1, pcap 1"),
        ("font-variant-caps", "unicase", "unic 1"),
        ("font-variant-caps", "titling-caps", "titl 1"),
        ("font-variant-numeric", "lining-nums", "lnum 1"),
        ("font-variant-numeric", "oldstyle-nums", "onum 1"),
        ("font-variant-numeric", "proportional-nums", "pnum 1"),
        ("font-variant-numeric", "tabular-nums", "tnum 1"),
        ("font-variant-numeric", "diagonal-fractions", "frac 1"),
        ("font-variant-numeric", "stacked-fractions", "afrc 1"),
        ("font-variant-numeric", "ordinal", "ordn 1"),
        ("font-variant-numeric", "slashed-zero", "zero 1"),
        ("font-variant-alternates", "historical-forms", "hist 1"),
        ("font-variant-east-asian", "jis78", "jp78 1"),
        ("font-variant-east-asian", "jis83", "jp83 1"),
        ("font-variant-east-asian", "jis90", "jp90 1"),
        ("font-variant-east-asian", "jis04", "jp04 1"),
        ("font-variant-east-asian", "simplified", "smpl 1"),
        ("font-variant-east-asian", "traditional", "trad 1"),
        ("font-variant-east-asian", "full-width", "fwid 1"),
        ("font-variant-east-asian", "proportional-width", "pwid 1"),
        ("font-variant-east-asian", "ruby", "ruby 1"),
    ];
    let mut parts: Vec<String> = FEATURES
        .iter()
        .filter(|(prop, kw, _)| css_extra_text(extras, prop).split_whitespace().any(|w| w.eq_ignore_ascii_case(kw)))
        .map(|(_, _, f)| (*f).to_owned())
        .collect();
    let settings = css_extra_text(extras, "font-feature-settings");
    if !settings.eq_ignore_ascii_case("normal") {
        for item in css_comma_items(settings, 0).unwrap_or_default() {
            let mut words = item.split_whitespace();
            let tag = words.next().unwrap_or_default();
            let val = match words.next() {
                Some(w) if w.eq_ignore_ascii_case("off") => "0",
                Some(w) if w.eq_ignore_ascii_case("on") => "1",
                Some(w) => w,
                None => "1",
            };
            parts.push(format!("{tag} {val}"));
        }
    }
    (!parts.is_empty()).then(|| Arc::from(parts.join(", ")))
}

pub(crate) fn resolve_css_extras(scopes: &[&[&CssStylesheet]], path: &[CssNode]) -> Result<CssExtraStyle, CssError> {
    if path.is_empty() || scopes.len() != path.len() { return Err(ctx_err()); }
    let initial = css_extra_initial_values();
    let mut values = initial.clone();
    let mut style_properties = BTreeMap::new();
    for depth in 1..=path.len() {
        let mut winners: Vec<Option<(Rank, &CssExtraSpecified)>> = vec![None; CSS_EXTRA_PROPERTIES.len()];
        let mut style_winners: BTreeMap<&str, (Rank, &Arc<str>)> = BTreeMap::new();
        for (pi, provider) in scopes[depth - 1].iter().enumerate() {
            for (ri, rule) in provider.rules.iter().enumerate() {
                let Some(spec) = rule.specificity(&path[..depth]) else { continue; };
                for (di, decl) in rule.declarations.iter().enumerate() {
                    let Declaration::Extra(id) = decl else { continue; };
                    let Some(extra) = provider.extras.get(id.0) else { continue; };
                    let rank = Rank { priority: provider.priority, provider: pi, specificity: spec, rule: ri, declaration: di };
                    match (&extra.name, &extra.value) {
                        (CssExtraName::Known(i), val) => {
                            if winners[*i].is_none_or(|(old, _)| rank >= old) { winners[*i] = Some((rank, val)); }
                        }
                        (CssExtraName::Style(n), CssExtraSpecified::Value(t)) => {
                            if style_winners.get(&**n).is_none_or(|(old, _)| rank >= *old) { style_winners.insert(&**n, (rank, t)); }
                        }
                        _ => {}
                    }
                }
            }
        }
        values = css_cascade_extras(&winners, &values, &initial);
        if depth == path.len() {
            style_properties = style_winners.into_iter().map(|(n, (r, t))| (n.to_owned(), (t.clone(), r.priority))).collect();
        }
    }
    Ok(CssExtraStyle { values, style_properties })
}

// ---------------------------------------------------------------------------------------------
// Document & declaration parser

struct CssDocumentParser<'l, 'f> {
    tables: CssValueTables,
    rules: Vec<Rule>,
    issues: Vec<CssError>,
    files: Vec<Arc<str>>,
    loader: Option<&'l mut ImportLoader<'f>>,
}

impl CssDocumentParser<'_, '_> {
    fn parse_document(&mut self, source: &str, file: Option<Arc<str>>) {
        let pushed = file.clone().map(|f| self.files.push(f)).is_some();
        let mut parser = Parser { source, offset: 0 };
        loop {
            if let Err(err) = parser.trivia() {
                self.issues.push(err);
                break;
            }
            let Some(byte) = parser.peek() else { break; };
            let res = if byte == b'@' {
                self.at_rule(&mut parser, file.as_deref())
            } else {
                self.ruleset(&mut parser)
            };
            if let Err(err) = res {
                parser.resync_statement();
                self.issues.push(err);
            }
        }
        if pushed { self.files.pop(); }
    }

    fn ruleset(&mut self, parser: &mut Parser<'_>) -> Result<(), CssError> {
        let mut selectors = Vec::new();
        loop {
            selectors.push(parser.selector()?);
            parser.trivia()?;
            if parser.consume(b',') {
                parser.trivia()?;
                continue;
            }
            parser.require(b'{')?;
            break;
        }
        let declarations = self.declaration_block(parser);
        self.rules.push(Rule { selectors, declarations });
        Ok(())
    }

    fn declaration_block(&mut self, parser: &mut Parser<'_>) -> Vec<Declaration> {
        let mut declarations = Vec::new();
        loop {
            if let Err(err) = parser.trivia() {
                self.issues.push(err);
                parser.offset = parser.source.len();
                break;
            }
            match parser.peek() {
                None => {
                    self.issues.push(syntax_err());
                    break;
                }
                Some(b'}') => { parser.offset += 1; break; }
                Some(b';') => { parser.offset += 1; continue; }
                Some(_) => {}
            }
            match self.declaration_entry(parser) {
                Ok(items) => {
                    declarations.extend(items);
                    parser.consume(b';');
                }
                Err(err) => {
                    parser.resync_declaration();
                    self.issues.push(err);
                }
            }
        }
        declarations
    }

    fn declaration_entry(&mut self, parser: &mut Parser<'_>) -> Result<Vec<Declaration>, CssError> {
        let property = parser.identifier()?;
        parser.trivia()?;
        parser.require(b':')?;
        parser.trivia()?;
        let value = parser.value()?;
        let base = self.files.last().cloned();
        declarations_for(&property, &value, &mut self.tables, base.as_ref())
    }

    fn at_rule(&mut self, parser: &mut Parser<'_>, file: Option<&str>) -> Result<(), CssError> {
        parser.offset += 1;
        match parser.identifier()?.as_str() {
            "import" => self.import(parser, file),
            "define-color" => {
                parser.trivia()?;
                let name = parser.identifier()?;
                let value = Self::statement_value(parser)?;
                self.tables.defined_colors.push((name, parse_color_expr(&value, 0)?));
                Ok(())
            }
            "binding-set" => {
                parser.trivia()?;
                let _ = parser.identifier()?;
                parser.trivia()?;
                parser.require(b'{')?;
                parser.offset -= 1;
                parser.skip_group();
                Ok(())
            }
            "keyframes" => self.keyframes(parser),
            _ => Err(css_err(ErrorKind::InvalidText, "css: unknown at rule")),
        }
    }

    fn statement_value(parser: &mut Parser<'_>) -> Result<String, CssError> {
        parser.trivia()?;
        let value = parser.value()?;
        parser.require(b';')?;
        Ok(value.trim().to_owned())
    }

    fn import(&mut self, parser: &mut Parser<'_>, current_file: Option<&str>) -> Result<(), CssError> {
        let value = Self::statement_value(parser)?;
        let url = if value.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
            css_url_text(&value, 0)?
        } else {
            css_string_text(&value, 0)?
        };
        let fail = |msg: String| {
            ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("css: import (url={url:?}, message={msg:?})"))
        };
        let Some(loader) = self.loader.as_deref_mut() else {
            return Err(fail("imports require a provider load".to_owned()));
        };
        let (source, file) = loader(&url, current_file).map_err(fail)?;
        if self.files.iter().any(|k| **k == *file) {
            return Err(fail(format!("loading '{file}' would recurse")));
        }
        self.parse_document(&source, Some(Arc::from(file)));
        Ok(())
    }

    fn keyframes(&mut self, parser: &mut Parser<'_>) -> Result<(), CssError> {
        parser.trivia()?;
        let name = parser.identifier()?;
        parser.trivia()?;
        parser.require(b'{')?;
        let mut frames = Vec::new();
        loop {
            parser.trivia()?;
            match parser.peek() {
                None => return Err(syntax_err()),
                Some(b'}') => { parser.offset += 1; break; }
                Some(_) => {}
            }
            let mut offsets = Vec::new();
            loop {
                parser.trivia()?;
                let off = parser.offset;
                let sel = if parser.peek().is_some_and(|b| b.is_ascii_digit()) {
                    let digits = parser.source[off..]
                        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                        .unwrap_or(parser.source.len() - off);
                    parser.offset += digits;
                    parser.require(b'%')?;
                    let pct = decimal_number(&parser.source[off..off + digits])?;
                    if pct > PERCENT_SCALE { return Err(limit_err()); }
                    pct / PERCENT_SCALE
                } else {
                    match parser.identifier()?.to_ascii_lowercase().as_str() {
                        "from" => 0.0,
                        "to" => 1.0,
                        _ => return Err(syntax_err()),
                    }
                };
                offsets.push(sel);
                parser.trivia()?;
                if !parser.consume(b',') { break; }
            }
            parser.require(b'{')?;
            let before = self.issues.len();
            let decls = self.declaration_block(parser);
            if self.issues.len() != before {
                let err = self.issues[before].clone();
                self.issues.truncate(before);
                return Err(err);
            }
            frames.push((offsets, decls));
        }
        self.tables.keyframes.push(CssKeyframes { name, frames });
        Ok(())
    }
}

pub(crate) fn css_string_text(value: &str, _offset: usize) -> Result<String, CssError> {
    let mut chars = value.chars().peekable();
    let quote = chars.next().filter(|c| matches!(*c, '\'' | '"')).ok_or_else(syntax_err)?;
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c == quote {
            if chars.any(|c| !css_font_space(c)) { return Err(syntax_err()); }
            return Ok(text);
        }
        if c == '\\' {
            if let Some(d) = css_font_escape(&mut chars, true)? { text.push(d); }
        } else if c.is_control() {
            return Err(syntax_err());
        } else {
            text.push(c);
        }
    }
    Err(syntax_err())
}

pub(crate) fn css_url_text(value: &str, offset: usize) -> Result<String, CssError> {
    let body = value
        .get(4..value.len().saturating_sub(1))
        .filter(|_| value.len() > 4 && value.ends_with(')'))
        .ok_or_else(syntax_err)?
        .trim();
    if body.starts_with(['\'', '"']) {
        return css_string_text(body, offset);
    }
    if body.is_empty() || body.chars().any(|c| matches!(c, '\'' | '"' | '(' | ')') || css_font_space(c)) {
        return Err(syntax_err());
    }
    let mut chars = body.chars().peekable();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' { text.extend(css_font_escape(&mut chars, false)?); }
        else { text.push(c); }
    }
    Ok(text)
}

pub(crate) fn css_comma_items(value: &str, _offset: usize) -> Result<Vec<&str>, CssError> {
    let (mut items, mut depth, mut quote, mut esc, mut start) = (Vec::new(), 0_usize, None, false, 0);
    for (pos, byte) in value.bytes().enumerate() {
        if esc { esc = false; }
        else if byte == b'\\' { esc = true; }
        else if let Some(q) = quote { if byte == q { quote = None; } }
        else {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => depth += 1,
                b')' => depth = depth.checked_sub(1).ok_or_else(syntax_err)?,
                b',' if depth == 0 => { items.push(value[start..pos].trim()); start = pos + 1; }
                _ => {}
            }
        }
    }
    items.push(value[start..].trim());
    if items.iter().any(|i| i.is_empty()) { return Err(syntax_err()); }
    Ok(items)
}

pub(crate) fn css_function(value: &str) -> Option<(&str, &str)> {
    let open = value.find('(')?;
    let name = &value[..open];
    if name.is_empty() || !value.ends_with(')') || name.contains(char::is_whitespace) { return None; }
    Some((name, &value[open + 1..value.len() - 1]))
}

pub(crate) fn parse_color_expr(value: &str, _offset: usize) -> Result<CssColorExpr, CssError> {
    let value = value.trim();
    if let Some(name) = value.strip_prefix('@') {
        let mut p = Parser { source: name, offset: 0 };
        let parsed = p.identifier().map_err(|_| syntax_err())?;
        if p.offset != name.len() { return Err(syntax_err()); }
        return Ok(CssColorExpr::Name(parsed));
    }
    if let Some((func, args)) = css_function(value) {
        let func = func.to_ascii_lowercase();
        if matches!(func.as_str(), "lighter" | "darker" | "shade" | "alpha" | "mix") {
            let items = css_comma_items(args, 0)?;
            let col = |i: usize| parse_color_expr(items[i], 0).map(Box::new);
            let num = |i: usize| decimal_number(items[i]);
            let need = |n: usize| (items.len() == n).then_some(()).ok_or_else(syntax_err);
            return Ok(match func.as_str() {
                "lighter" => { need(1)?; CssColorExpr::Shade(col(0)?, 1.3) }
                "darker" => { need(1)?; CssColorExpr::Shade(col(0)?, 0.7) }
                "shade" => { need(2)?; CssColorExpr::Shade(col(0)?, num(1)?) }
                "alpha" => { need(2)?; CssColorExpr::Alpha(col(0)?, num(1)?) }
                _ => { need(3)?; CssColorExpr::Mix(col(0)?, col(1)?, num(2)?) }
            });
        }
    }
    match parse_literal_color(value) {
        Ok(PaintColor::Fixed(c)) => Ok(CssColorExpr::Fixed(c)),
        Ok(_) => Ok(CssColorExpr::Current),
        Err(err) => crate::color::GdkRgba::parse(value)
            .ok()
            .and_then(|c| c.to_profiled(RgbProfile::Srgb).ok())
            .map(CssColorExpr::Fixed)
            .ok_or(err),
    }
}

fn css_length_token(token: &str, negative: bool) -> bool {
    if token == "0" { return true; }
    if css_is_calc(token) { return parse_css_numeric(token, 0, CssNumberFlags::LENGTH_PERCENT).is_ok(); }
    let units = ["px", "pt", "pc", "in", "cm", "mm", "rem", "em", "ex", "%"];
    let Some(num) = units.iter().find_map(|u| {
        token.get(token.len().saturating_sub(u.len())..)
            .filter(|s| s.eq_ignore_ascii_case(u))
            .map(|_| &token[..token.len() - u.len()])
    }) else {
        return token.parse::<f64>().is_ok_and(|n| n == 0.0);
    };
    num.parse::<f64>().is_ok_and(|n| n.is_finite() && (negative || n >= 0.0))
}

fn css_time_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    lower.strip_suffix("ms").or_else(|| lower.strip_suffix('s')).is_some_and(|n| n.parse::<f64>().is_ok_and(f64::is_finite))
}

fn css_timing_token(token: &str) -> Result<bool, CssError> {
    if css_keyword(token, CSS_TIMING_KEYWORDS) { return Ok(true); }
    let Some((func, args)) = css_function(token) else { return Ok(false); };
    let items = css_comma_items(args, 0)?;
    Ok(match func.to_ascii_lowercase().as_str() {
        "steps" => items.len() <= 2 && items[0].parse::<u32>().is_ok_and(|s| s > 0)
            && items.get(1).is_none_or(|p| css_keyword(p, &["start", "end"])),
        "cubic-bezier" => items.len() == 4 && items.iter().enumerate().all(|(i, s)| {
            s.parse::<f64>().is_ok_and(|n| n.is_finite() && (i % 2 == 1 || (0.0..=1.0).contains(&n)))
        }),
        _ => false,
    })
}

fn css_keyword(token: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|k| k.eq_ignore_ascii_case(token))
}

fn css_name_token(token: &str) -> bool {
    let mut p = Parser { source: token, offset: 0 };
    p.identifier().is_ok() && p.offset == token.len()
}

fn css_image_token(token: &str) -> bool {
    token.eq_ignore_ascii_case("none")
        || css_function(token).is_some_and(|(f, _)| matches!(
            f.to_ascii_lowercase().as_str(),
            "url" | "linear-gradient" | "repeating-linear-gradient" | "radial-gradient"
                | "repeating-radial-gradient" | "-gtk-icontheme"
        ))
}

pub(crate) fn css_words(item: &str, _offset: usize) -> Result<Vec<&str>, CssError> {
    css_separated_components(item, 64, false)
}

fn css_extra_valid(grammar: CssExtraGrammar, value: &str) -> Result<bool, CssError> {
    Ok(match grammar {
        CssExtraGrammar::Keyword(kw) => css_keyword(value, kw),
        CssExtraGrammar::KeywordList(kw) => css_comma_items(value, 0)?.iter().all(|i| css_keyword(i, kw)),
        CssExtraGrammar::KeywordSet(kw) => {
            let toks = css_words(value, 0)?;
            (toks.len() == 1 && css_keyword(toks[0], &["normal", "none"]))
                || toks.iter().enumerate().all(|(i, t)| {
                    css_keyword(t, kw) && !css_keyword(t, &["normal", "none"])
                        && !toks[..i].iter().any(|p| p.eq_ignore_ascii_case(t))
                })
        }
        CssExtraGrammar::BackgroundSize => css_comma_items(value, 0)?.iter().all(|i| crate::css_image::parse_size(i, 0).is_ok()),
        CssExtraGrammar::BackgroundPosition => {
            let mut ok = true;
            for i in css_comma_items(value, 0)? {
                ok &= crate::css_image::parse_position(&css_words(i, 0)?, 0).is_ok();
            }
            ok
        }
        CssExtraGrammar::BackgroundRepeat => {
            let mut ok = true;
            for i in css_comma_items(value, 0)? {
                ok &= crate::css_image::parse_repeat(i).is_some();
            }
            ok
        }
        CssExtraGrammar::Length => css_length_token(value, true),
        CssExtraGrammar::Color => parse_color_expr(value, 0).is_ok(),
        CssExtraGrammar::Times => css_comma_items(value, 0)?.iter().all(|i| css_time_token(i)),
        CssExtraGrammar::Timings => {
            let mut ok = true;
            for i in css_comma_items(value, 0)? { ok &= css_timing_token(i)?; }
            ok
        }
        CssExtraGrammar::Names { all } => {
            let items = css_comma_items(value, 0)?;
            (items.len() == 1 && (items[0].eq_ignore_ascii_case("none") || all && items[0].eq_ignore_ascii_case("all")))
                || items.iter().all(|i| css_name_token(i))
        }
        CssExtraGrammar::Iterations => css_comma_items(value, 0)?.iter().all(|i| {
            i.eq_ignore_ascii_case("infinite") || i.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.0)
        }),
        CssExtraGrammar::Features { numeric } => {
            if value.eq_ignore_ascii_case("normal") { return Ok(true); }
            let mut ok = true;
            for i in css_comma_items(value, 0)? {
                let toks = css_words(i, 0)?;
                let tag = toks.first().and_then(|t| css_string_text(t, 0).ok())
                    .is_some_and(|t| t.len() == 4 && t.bytes().all(|b| b.is_ascii_graphic()));
                let val = if numeric {
                    toks.len() == 2 && toks[1].parse::<f64>().is_ok_and(f64::is_finite)
                } else {
                    toks.len() == 1 || toks.len() == 2 && (css_keyword(toks[1], &["on", "off"]) || toks[1].parse::<u32>().is_ok())
                };
                ok &= tag && val;
            }
            ok
        }
        CssExtraGrammar::IconTheme => css_string_text(value, 0).is_ok() || css_name_token(value),
        CssExtraGrammar::Palette => {
            if value.eq_ignore_ascii_case("default") { return Ok(true); }
            css_comma_items(value, 0)?.iter().all(|i| {
                let (n, c) = i.split_once(char::is_whitespace).unwrap_or((i, ""));
                css_name_token(n) && parse_color_expr(c, 0).is_ok()
            })
        }
        CssExtraGrammar::Engine => value.eq_ignore_ascii_case("none") || css_name_token(value),
    })
}

fn css_extra_declaration(
    name: CssExtraName,
    grammar: Option<CssExtraGrammar>,
    value: &str,
    tables: &mut CssValueTables,
) -> Result<Declaration, CssError> {
    let specified = match (grammar, value.to_ascii_lowercase().as_str()) {
        (Some(_), "inherit") => CssExtraSpecified::Inherit,
        (Some(_), "initial") => CssExtraSpecified::Initial,
        (Some(_), "unset") => CssExtraSpecified::Unset,
        (Some(g), _) => {
            if !css_extra_valid(g, value)? { return Err(unsup_err()); }
            CssExtraSpecified::Value(Arc::from(value))
        }
        (None, _) => CssExtraSpecified::Value(Arc::from(value)),
    };
    tables.extras.push(CssExtraValue { name, value: specified });
    Ok(Declaration::Extra(CssExtraId(tables.extras.len() - 1)))
}

fn css_shorthand(property: &str, value: &str) -> Result<Option<Vec<(String, String)>>, CssError> {
    let kw = value.to_ascii_lowercase();
    let global = matches!(kw.as_str(), "inherit" | "initial" | "unset");
    let fb = |part: Option<String>, init: &str| part.unwrap_or_else(|| if global { value.to_owned() } else { init.to_owned() });
    Ok(Some(match property {
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (mut width, mut style, mut color) = (None, None, None);
            if !global {
                for t in css_words(value, 0)? {
                    if style.is_none() && css_keyword(t, CSS_BORDER_STYLE_KEYWORDS) { style = Some(t.to_owned()); }
                    else if width.is_none() && css_length_token(t, false) { width = Some(t.to_owned()); }
                    else if color.is_none() && parse_color_expr(t, 0).is_ok() { color = Some(t.to_owned()); }
                    else { return Err(syntax_err()); }
                }
            }
            let side = property.strip_prefix("border").unwrap_or("");
            let nm = |s: &str| if side.is_empty() { format!("border-{s}") } else { format!("border{side}-{s}") };
            vec![(nm("width"), fb(width, "0")), (nm("style"), fb(style, "none")), (nm("color"), fb(color, "currentColor"))]
        }
        "font" => {
            let names = ["font-style", "font-variant", "font-weight", "font-stretch", "font-size", "font-family"];
            if global {
                return Ok(Some(names.iter().map(|n| ((*n).to_owned(), value.to_owned())).collect()));
            }
            let toks = css_words(value, 0)?;
            let sets = [CSS_FONT_STYLES, CSS_FONT_VARIANTS, CSS_FONT_WEIGHTS, CSS_FONT_STRETCHES];
            let mut slots: [Option<&str>; 4] = [None; 4];
            let mut i = 0;
            while i < toks.len() {
                let Some(s) = (0..4).find(|s| slots[*s].is_none() && css_keyword(toks[i], sets[*s])) else { break; };
                slots[s] = Some(toks[i]);
                i += 1;
            }
            let size = *toks.get(i).ok_or_else(syntax_err)?;
            let fam = value[size.as_ptr() as usize - value.as_ptr() as usize + size.len()..].trim();
            if fam.is_empty() { return Err(syntax_err()); }
            let vals = [
                slots[0].unwrap_or("normal"), slots[1].unwrap_or("normal"),
                slots[2].unwrap_or("normal"), slots[3].unwrap_or("normal"), size, fam,
            ];
            names.into_iter().zip(vals).map(|(n, v)| (n.to_owned(), v.to_owned())).collect()
        }
        "text-decoration" => {
            let (mut line, mut style, mut color) = (None, None, None);
            if !global {
                for t in css_words(value, 0)? {
                    if line.is_none() && css_keyword(t, CSS_DECORATION_LINES) { line = Some(t.to_owned()); }
                    else if style.is_none() && css_keyword(t, CSS_DECORATION_STYLES) { style = Some(t.to_owned()); }
                    else if color.is_none() && parse_color_expr(t, 0).is_ok() { color = Some(t.to_owned()); }
                    else { return Err(syntax_err()); }
                }
            }
            vec![
                ("text-decoration-line".to_owned(), fb(line, "none")),
                ("text-decoration-style".to_owned(), fb(style, "solid")),
                ("text-decoration-color".to_owned(), fb(color, "currentColor")),
            ]
        }
        "transition" | "animation" => {
            let anim = property == "animation";
            let names: &[&str] = if anim {
                &["animation-name", "animation-duration", "animation-timing-function", "animation-delay",
                  "animation-iteration-count", "animation-direction", "animation-play-state", "animation-fill-mode"]
            } else {
                &["transition-property", "transition-duration", "transition-timing-function", "transition-delay"]
            };
            if global {
                return Ok(Some(names.iter().map(|n| ((*n).to_owned(), value.to_owned())).collect()));
            }
            let mut layers: Vec<Vec<String>> = vec![Vec::new(); names.len()];
            for item in css_comma_items(value, 0)? {
                let mut parts: Vec<Option<String>> = vec![None; names.len()];
                let mut times = 0;
                for t in css_words(item, 0)? {
                    let slot = if css_time_token(t) { times += 1; Some(if times == 1 { 1 } else { 3 }) }
                        else if css_timing_token(t)? { Some(2) }
                        else if anim && (t.eq_ignore_ascii_case("infinite") || t.parse::<f64>().is_ok()) { Some(4) }
                        else if anim && css_keyword(t, CSS_DIRECTIONS) && parts[5].is_none() { Some(5) }
                        else if anim && css_keyword(t, CSS_PLAY_STATES) { Some(6) }
                        else if anim && css_keyword(t, CSS_FILL_MODES) && parts[7].is_none() { Some(7) }
                        else if css_name_token(t) { Some(0) }
                        else { None };
                    match slot {
                        Some(s) if parts[s].is_none() => parts[s] = Some(t.to_owned()),
                        _ => return Err(syntax_err()),
                    }
                }
                for (s, part) in parts.into_iter().enumerate() {
                    let init = CSS_EXTRA_PROPERTIES[css_extra_index(names[s]).expect("listed")].initial;
                    layers[s].push(part.unwrap_or_else(|| init.to_owned()));
                }
            }
            names.iter().zip(layers).map(|(n, l)| ((*n).to_owned(), l.join(", "))).collect()
        }
        "background" => {
            const NAMES: [&str; 7] = [
                "background-image", "background-position", "background-size",
                "background-repeat", "background-origin", "background-clip", "background-color",
            ];
            if global {
                return Ok(Some(NAMES.iter().map(|n| ((*n).to_owned(), value.to_owned())).collect()));
            }
            let items = css_comma_items(value, 0)?;
            let mut layers: [Vec<String>; 6] = Default::default();
            let mut color = None;
            for (li, item) in items.iter().enumerate() {
                let (mut img, mut pos, mut size, mut rep, mut boxes) = (None, Vec::new(), None, Vec::new(), Vec::new());
                let toks = css_separated_components(item, 64, true)?;
                let mut i = 0;
                while i < toks.len() {
                    let t = toks[i];
                    if img.is_none() && css_image_token(t) { img = Some(t.to_owned()); }
                    else if css_keyword(t, &["repeat", "repeat-x", "repeat-y", "space", "round", "no-repeat"]) { rep.push(t); }
                    else if css_keyword(t, CSS_BOX_KEYWORDS) { boxes.push(t); }
                    else if css_keyword(t, &["left", "right", "top", "bottom", "center"]) || css_length_token(t, true) { pos.push(t); }
                    else if t == "/" && !pos.is_empty() && size.is_none() {
                        let mut parts = Vec::new();
                        while let Some(&n) = toks.get(i + 1) {
                            if parts.len() < 2 && (css_keyword(n, &["auto", "cover", "contain"]) || css_length_token(n, false)) {
                                parts.push(n); i += 1;
                            } else { break; }
                        }
                        if parts.is_empty() { return Err(syntax_err()); }
                        size = Some(parts.join(" "));
                    } else if li + 1 == items.len() && color.is_none() && parse_color_expr(t, 0).is_ok() {
                        color = Some(t.to_owned());
                    } else {
                        return Err(syntax_err());
                    }
                    i += 1;
                }
                if boxes.len() > 2 || rep.len() > 2 || pos.len() > 2 { return Err(syntax_err()); }
                let origin = boxes.first().copied().unwrap_or("padding-box");
                let clip = boxes.get(1).or(boxes.first()).copied().unwrap_or("border-box");
                let parts = [
                    img.unwrap_or_else(|| "none".to_owned()),
                    if pos.is_empty() { "left top".to_owned() } else { pos.join(" ") },
                    size.unwrap_or_else(|| "auto".to_owned()),
                    if rep.is_empty() { "repeat".to_owned() } else { rep.join(" ") },
                    origin.to_owned(), clip.to_owned(),
                ];
                for (dst, p) in layers.iter_mut().zip(parts) { dst.push(p); }
            }
            let mut out: Vec<_> = NAMES[..6].iter().zip(layers).map(|(n, l)| ((*n).to_owned(), l.join(", "))).collect();
            out.push((NAMES[6].to_owned(), color.unwrap_or_else(|| "transparent".to_owned())));
            out
        }
        _ => return Ok(None),
    }))
}

fn declarations_for(
    property: &str,
    value: &str,
    tables: &mut CssValueTables,
    base: Option<&Arc<str>>,
) -> Result<Vec<Declaration>, CssError> {
    let trimmed = value.trim();
    if let Some(longhands) = css_shorthand(property, trimmed)? {
        let mut out = Vec::new();
        for (name, part) in longhands {
            out.extend(declarations_for(&name, &part, tables, base)?);
        }
        return Ok(out);
    }
    if let Some(i) = css_extra_index(property) {
        return Ok(vec![css_extra_declaration(CssExtraName::Known(i), Some(CSS_EXTRA_PROPERTIES[i].grammar), trimmed, tables)?]);
    }
    match declaration(property, value, tables, base) {
        Err(ref err) if err.has_tag("css: unknown property") && property.starts_with('-') => {
            Ok(vec![css_extra_declaration(CssExtraName::Style(Arc::from(property)), None, trimmed, tables)?])
        }
        res => res.map(|d| vec![d]),
    }
}

struct Parser<'a> { source: &'a str, offset: usize }

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> { self.source.as_bytes().get(self.offset).copied() }
    fn consume(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) { self.offset += 1; true } else { false }
    }
    fn require(&mut self, byte: u8) -> Result<(), CssError> {
        if self.consume(byte) { Ok(()) } else { Err(syntax_err()) }
    }

    fn comment(&mut self) -> Result<bool, CssError> {
        if !self.source.as_bytes()[self.offset..].starts_with(b"/*") { return Ok(false); }
        let end = self.source[self.offset + 2..].find("*/").ok_or_else(syntax_err)?;
        self.offset += end + 4;
        Ok(true)
    }

    fn trivia(&mut self) -> Result<bool, CssError> {
        let mut ws = false;
        loop {
            if self.peek().is_some_and(|b| b.is_ascii_whitespace()) { ws = true; self.offset += 1; }
            else if !self.comment()? { break; }
        }
        Ok(ws)
    }

    fn identifier(&mut self) -> Result<String, CssError> {
        let mut name = String::new();
        if self.consume(b'-') { name.push('-'); }
        let mut first = true;
        while let Some(c) = self.source[self.offset..].chars().next() {
            if c == '\\' {
                let mut chars = self.source[self.offset + 1..].chars().peekable();
                let decoded = css_font_escape(&mut chars, false)?.ok_or_else(syntax_err)?;
                self.offset = self.source.len() - chars.map(char::len_utf8).sum::<usize>();
                name.push(decoded);
                first = false;
                continue;
            }
            if !(c == '_' || !c.is_ascii() || c.is_ascii_alphabetic() || !first && (c.is_ascii_digit() || c == '-')) {
                break;
            }
            name.push(c);
            self.offset += c.len_utf8();
            first = false;
        }
        if first { return Err(syntax_err()); }
        Ok(name)
    }

    fn at_identifier(&self) -> bool {
        let rest = &self.source.as_bytes()[self.offset..];
        let name = rest.strip_prefix(b"-").unwrap_or(rest);
        name.first().is_some_and(|b| (identifier_start(*b) && *b != b'-') || *b == b'\\' || !b.is_ascii())
    }

    fn nth_position(&mut self, mut backward: bool) -> Result<PositionFilter, CssError> {
        self.trivia()?; self.require(b'(')?; self.trivia()?;
        let (a, b) = if self.peek().is_some_and(|b| b.is_ascii_alphabetic()) && self.peek() != Some(b'n') {
            match self.identifier()?.as_str() {
                "even" => (2, 0),
                "odd" => (2, 1),
                "first" if !backward => (0, 1),
                "last" if !backward => { backward = true; (0, 1) }
                _ => return Err(syntax_err()),
            }
        } else {
            let sign = if self.consume(b'-') { -1 } else { self.consume(b'+'); 1 };
            self.trivia()?;
            let coef = self.position_magnitude()?;
            self.trivia()?;
            if self.consume(b'n') {
                self.trivia()?;
                let osign = if self.consume(b'-') { -1 } else { self.consume(b'+'); 1 };
                self.trivia()?;
                (sign * coef.unwrap_or(1), osign * self.position_magnitude()?.unwrap_or(0))
            } else {
                (0, sign * coef.ok_or_else(syntax_err)?)
            }
        };
        self.trivia()?; self.require(b')')?;
        Ok(if backward { PositionFilter::Backward { a, b } } else { PositionFilter::Forward { a, b } })
    }

    fn position_magnitude(&mut self) -> Result<Option<i32>, CssError> {
        let start = self.offset;
        let mut v = 0_i32;
        while let Some(b) = self.peek().filter(u8::is_ascii_digit) {
            v = v.checked_mul(10).and_then(|v| v.checked_add(i32::from(b - b'0'))).ok_or_else(limit_err)?;
            self.offset += 1;
        }
        Ok((self.offset != start).then_some(v))
    }

    fn selector_filter(&mut self, spec: &mut Specificity, allow_not: bool) -> Result<Option<Filter>, CssError> {
        let filter = match self.peek() {
            Some(b'#') => { self.offset += 1; spec.ids += 1; Filter::Id(self.identifier()?) }
            Some(b'.') => { self.offset += 1; spec.classes += 1; Filter::Class(self.identifier()?) }
            Some(b':') => {
                self.offset += 1;
                let pseudo = self.identifier()?;
                if pseudo == "not" {
                    if !allow_not { return Err(unsup_err()); }
                    self.require(b'(')?; self.trivia()?;
                    let inner = if self.consume(b'*') { Filter::Any }
                        else if self.at_identifier() { spec.names += 1; Filter::Name(self.identifier()?) }
                        else { self.selector_filter(spec, false)?.ok_or_else(syntax_err)? };
                    self.trivia()?; self.require(b')')?;
                    return Ok(Some(Filter::Not(Box::new(inner))));
                }
                spec.classes += 1;
                match pseudo.as_str() {
                    "first-child" => Filter::Position(PositionFilter::Forward { a: 0, b: 1 }),
                    "last-child" => Filter::Position(PositionFilter::Backward { a: 0, b: 1 }),
                    "only-child" => Filter::Position(PositionFilter::Only),
                    "sorted" => Filter::Position(PositionFilter::Sorted),
                    "nth-child" => Filter::Position(self.nth_position(false)?),
                    "nth-last-child" => Filter::Position(self.nth_position(true)?),
                    _ => Filter::State(match pseudo.as_str() {
                        "disabled" | "insensitive" => StateFilter::Disabled,
                        "hover" | "prelight" => StateFilter::Hover,
                        "active" => StateFilter::Active,
                        "focus" | "focused" => StateFilter::Focus,
                        "selected" => StateFilter::Selected,
                        "checked" => StateFilter::Checked,
                        "indeterminate" | "inconsistent" => StateFilter::Indeterminate,
                        "backdrop" => StateFilter::Backdrop,
                        "link" => StateFilter::Link,
                        "visited" => StateFilter::Visited,
                        "dir" => {
                            self.trivia()?; self.require(b'(')?; self.trivia()?;
                            let d = match self.identifier()?.as_str() {
                                "ltr" => StateFilter::DirLtr,
                                "rtl" => StateFilter::DirRtl,
                                _ => return Err(unsup_err()),
                            };
                            self.trivia()?; self.require(b')')?;
                            d
                        }
                        "drop" => {
                            self.trivia()?; self.require(b'(')?; self.trivia()?;
                            if self.identifier()? != "active" { return Err(unsup_err()); }
                            self.trivia()?; self.require(b')')?;
                            StateFilter::DropActive
                        }
                        _ => return Err(unsup_err()),
                    }),
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(filter))
    }

    fn selector(&mut self) -> Result<Selector, CssError> {
        let (mut parts, mut spec, mut rel) = (Vec::new(), Specificity { ids: 0, classes: 0, names: 0 }, Relation::Descendant);
        loop {
            let mut filters = Vec::new();
            let univ = self.consume(b'*');
            let name = if !univ && self.at_identifier() { spec.names += 1; Some(self.identifier()?) } else { None };
            let ws;
            loop {
                if self.trivia()? { ws = true; break; }
                let Some(f) = self.selector_filter(&mut spec, true)? else { ws = false; break; };
                filters.push(f);
            }
            if name.is_none() && !univ && filters.is_empty() { return Err(syntax_err()); }
            parts.push(Part { name, filters, from_previous: rel });
            let explicit = if self.consume(b'>') { Some(Relation::Child) }
                else if self.consume(b'+') { Some(Relation::Adjacent) }
                else if self.consume(b'~') { Some(Relation::Sibling) }
                else { None };
            if let Some(next) = explicit { rel = next; self.trivia()?; continue; }
            if matches!(self.peek(), Some(b',' | b'{')) { break; }
            if ws { rel = Relation::Descendant; continue; }
            return Err(unsup_err());
        }
        Ok(Selector { parts, specificity: spec })
    }

    fn skip_group(&mut self) -> bool {
        let Some(byte) = self.peek() else { return false; };
        if matches!(byte, b'\'' | b'"') {
            self.offset += 1;
            while let Some(next) = self.peek() {
                self.offset += 1;
                if next == b'\\' { self.offset = (self.offset + 1).min(self.source.len()); }
                else if next == byte { break; }
            }
            return true;
        }
        if self.comment().unwrap_or_else(|_| { self.offset = self.source.len(); true }) { return true; }
        let close = match byte { b'{' => b'}', b'(' => b')', b'[' => b']', _ => return false };
        self.offset += 1;
        while let Some(next) = self.peek() {
            if next == close { self.offset += 1; break; }
            if !self.skip_group() {
                self.offset += self.source[self.offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
        true
    }

    fn skip_character(&mut self) {
        if !self.skip_group() {
            self.offset += self.source[self.offset..].chars().next().map_or(1, char::len_utf8);
        }
    }

    fn resync_declaration(&mut self) {
        while let Some(b) = self.peek() {
            match b { b';' => { self.offset += 1; return; } b'}' => return, _ => self.skip_character() }
        }
    }

    fn resync_statement(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b';' => { self.offset += 1; return; }
                b'}' => self.offset += 1,
                b'{' => { self.skip_group(); return; }
                _ => self.skip_character(),
            }
        }
    }

    fn value(&mut self) -> Result<String, CssError> {
        let (mut val, mut quote, mut esc, mut parens) = (String::new(), None, false, 0_usize);
        while let Some(b) = self.peek() {
            if quote.is_none() && !esc && parens == 0 && matches!(b, b';' | b'}') { break; }
            if quote.is_none() && !esc && self.comment()? { val.push(' '); continue; }
            let Some(c) = self.source[self.offset..].chars().next() else { break; };
            self.offset += c.len_utf8();
            val.push(c);
            if let Some(q) = quote {
                if esc { esc = false; } else if c == '\\' { esc = true; } else if c == q { quote = None; }
            } else if esc {
                esc = false;
            } else {
                match c {
                    '\\' => esc = true,
                    '\'' | '"' => quote = Some(c),
                    '(' => parens += 1,
                    ')' if parens != 0 => parens -= 1,
                    ')' => return Err(syntax_err()),
                    _ => {}
                }
            }
        }
        if val.trim().is_empty() || quote.is_some() || esc || parens != 0 { return Err(syntax_err()); }
        Ok(val)
    }
}

fn identifier_start(b: u8) -> bool { b.is_ascii_alphabetic() || matches!(b, b'_' | b'-') }
fn identifier_continue(b: u8) -> bool { identifier_start(b) || b.is_ascii_digit() }

fn validate_identifier(value: &str) -> Result<(), CssError> {
    if !value.as_bytes().first().copied().is_some_and(identifier_start)
        || !value.bytes().all(identifier_continue)
        || (value.starts_with('-') && !value.as_bytes().get(1).copied().is_some_and(identifier_start))
    {
        return Err(syntax_err());
    }
    Ok(())
}

fn owned_node_id(value: &str) -> Result<String, CssError> {
    if value.contains('\0') { Err(ctx_err()) } else { Ok(value.to_owned()) }
}

fn owned_identifier(value: &str) -> Result<String, CssError> { validate_identifier(value)?; Ok(value.to_owned()) }

fn opacity_number(value: &str) -> Result<Option<f64>, CssError> {
    if value.eq_ignore_ascii_case("inherit") { return Ok(None); }
    if value.eq_ignore_ascii_case("initial") || value.eq_ignore_ascii_case("unset") { return Ok(Some(1.0)); }
    Ok(Some(unitless_number(value)?))
}

fn dpi_number(value: &str) -> Result<CssDpiValue, CssError> {
    if value.eq_ignore_ascii_case("inherit") || value.eq_ignore_ascii_case("unset") { return Ok(CssDpiValue::Inherit); }
    if value.eq_ignore_ascii_case("initial") { return Ok(CssDpiValue::Initial); }
    let n = unitless_number(value)?;
    if n < 0.0 { return Err(limit_err()); }
    Ok(CssDpiValue::Number(n))
}

fn icon_transform_angle(value: &str) -> Result<CssTransformAngle, CssError> {
    if css_is_calc(value) {
        return Ok(CssTransformAngle::Degrees(parse_css_numeric(value, 0, CssNumberFlags::ANGLE)?.degrees()));
    }
    let lower = value.to_ascii_lowercase();
    for unit in ["grad", "turn", "deg", "rad"] {
        if let Some(num) = lower.strip_suffix(unit) {
            let n = unitless_number(num)?;
            return Ok(match unit {
                "grad" => CssTransformAngle::Gradians(n),
                "turn" => CssTransformAngle::Turns(n),
                "deg" => CssTransformAngle::Degrees(n),
                _ => CssTransformAngle::Radians(n),
            });
        }
    }
    let n = unitless_number(value)?;
    if n == 0.0 { Ok(CssTransformAngle::Degrees(0.0)) } else { Err(unsup_err()) }
}

fn icon_transform_length(value: &str) -> Result<CssBorderLength, CssError> {
    if unitless_number(value).is_ok_and(|n| n != 0.0) { return Err(unsup_err()); }
    match border_length_value(value, true)? {
        CssBorderWidthValue::Length(l) => Ok(l),
        _ => Err(syntax_err()),
    }
}

fn icon_transform_value(value: &str) -> Result<CssIconTransformValue, CssError> {
    if value.eq_ignore_ascii_case("inherit") { return Ok(CssIconTransformValue::Inherit); }
    let mut ops = Vec::new();
    if css_keyword(value, &["none", "initial", "unset"]) { return Ok(CssIconTransformValue::Operations(ops)); }
    let mut rem = value;
    while !rem.is_empty() {
        let (name, body) = rem.split_once('(').ok_or_else(syntax_err)?;
        if !name.bytes().all(|b| b.is_ascii_alphabetic()) { return Err(unsup_err()); }
        let (body, rest) = body.split_once(')').ok_or_else(syntax_err)?;
        if body.contains('(') { return Err(unsup_err()); }
        let mut args = [""; CSS_TRANSFORM_MATRIX_COMPONENTS];
        let mut count = 0;
        for part in body.split(',') {
            if count == args.len() || part.trim().is_empty() { return Err(syntax_err()); }
            args[count] = part.trim();
            count += 1;
        }
        let num = |i: usize| unitless_number(args[i]);
        let len = |i: usize| icon_transform_length(args[i]);
        let ang = |i: usize| icon_transform_angle(args[i]);
        let op = match (name.to_ascii_lowercase().as_str(), count) {
            ("matrix", 6) => CssIconTransformOperation::Matrix(
                crate::vector_transform::VectorTransform::new(num(0)?, num(1)?, num(3)?, num(4)?, num(2)?, num(5)?)
                    .map_err(|_| syntax_err())?,
            ),
            ("translate", 1 | 2) => CssIconTransformOperation::Translate([len(0)?, if count == 2 { len(1)? } else { CssBorderLength::Pixels(0.0) }]),
            ("translatex", 1) => CssIconTransformOperation::Translate([len(0)?, CssBorderLength::Pixels(0.0)]),
            ("translatey", 1) => CssIconTransformOperation::Translate([CssBorderLength::Pixels(0.0), len(0)?]),
            ("scale", 1 | 2) => { let x = num(0)?; CssIconTransformOperation::Scale([x, if count == 2 { num(1)? } else { x }]) }
            ("scalex", 1) => CssIconTransformOperation::Scale([num(0)?, 1.0]),
            ("scaley", 1) => CssIconTransformOperation::Scale([1.0, num(0)?]),
            ("rotate", 1) => CssIconTransformOperation::Rotate(ang(0)?),
            ("skew", 1 | 2) => CssIconTransformOperation::Skew([ang(0)?, if count == 2 { ang(1)? } else { CssTransformAngle::Degrees(0.0) }]),
            ("skewx", 1) => CssIconTransformOperation::SkewX(ang(0)?),
            ("skewy", 1) => CssIconTransformOperation::SkewY(ang(0)?),
            _ => return Err(unsup_err()),
        };
        ops.push(op);
        rem = rest.trim_start();
    }
    if ops.is_empty() { return Err(syntax_err()); }
    Ok(CssIconTransformValue::Operations(ops))
}

fn unitless_number(value: &str) -> Result<f64, CssError> {
    if !value.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')) { return Err(unsup_err()); }
    let v = value.parse::<f64>().map_err(|_| syntax_err())?;
    if !v.is_finite() { return Err(limit_err()); }
    Ok(v)
}

fn decimal_number(value: &str) -> Result<f64, CssError> {
    let digits = value.strip_prefix('+').or_else(|| value.strip_prefix('-')).unwrap_or(value);
    if digits.is_empty() || digits.bytes().filter(|b| *b == b'.').count() > 1
        || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || !digits.bytes().any(|b| b.is_ascii_digit())
    {
        return Err(syntax_err());
    }
    let n = value.parse::<f64>().map_err(|_| syntax_err())?;
    if !n.is_finite() { return Err(limit_err()); }
    Ok(n)
}

fn css_components(value: &str, limit: usize) -> Result<Vec<&str>, CssError> {
    css_separated_components(value, limit, false)
}

fn css_separated_components(value: &str, limit: usize, split_slash: bool) -> Result<Vec<&str>, CssError> {
    let (mut toks, mut start, mut depth, mut quote, mut esc) = (Vec::new(), None, 0_usize, None, false);
    for (pos, b) in value.bytes().enumerate() {
        if esc { esc = false; continue; }
        if b == b'\\' { esc = true; if start.is_none() { start = Some(pos); } continue; }
        if let Some(q) = quote { if b == q { quote = None; } continue; }
        if matches!(b, b'\'' | b'"') { quote = Some(b); if start.is_none() { start = Some(pos); } continue; }
        match b { b'(' => depth += 1, b')' => depth = depth.checked_sub(1).ok_or_else(syntax_err)?, _ => {} }
        if depth == 0 && (b.is_ascii_whitespace() || split_slash && b == b'/') {
            if let Some(s) = start.take() { toks.push(&value[s..pos]); }
            if b == b'/' { toks.push(&value[pos..pos + 1]); }
        } else if start.is_none() {
            start = Some(pos);
        }
    }
    if depth != 0 || quote.is_some() || esc { return Err(syntax_err()); }
    if let Some(s) = start { toks.push(&value[s..]); }
    if toks.len() > limit { return Err(limit_err()); }
    Ok(toks)
}

fn shadow_length(token: &str) -> Result<CssBorderLength, CssError> {
    match border_length_value(token, true)? { CssBorderWidthValue::Length(l) => Ok(l), _ => Err(syntax_err()) }
}

fn shadow_num_start(token: &str) -> bool {
    css_is_calc(token) || token.as_bytes().first().is_some_and(|b| b.is_ascii_digit() || matches!(*b, b'+' | b'-' | b'.'))
}

fn shadow_components(value: &str, kind: CssShadowKind, colors: &CssColorTable) -> Result<ShadowComponents, CssError> {
    let toks = css_components(value, 6)?;
    let mut pos = 0;
    let mut inset = kind == CssShadowKind::Box && toks.first().is_some_and(|t| t.eq_ignore_ascii_case("inset"));
    if inset { pos += 1; }
    let (mut geom, mut color) = (None, None);
    while let Some(&t) = toks.get(pos) {
        if geom.is_none() && shadow_num_start(t) {
            let mut vs = [CssBorderLength::Pixels(0.0); 4];
            vs[0] = shadow_length(t)?;
            vs[1] = shadow_length(toks.get(pos + 1).ok_or_else(syntax_err)?)?;
            pos += 2;
            if toks.get(pos).is_some_and(|t| shadow_num_start(t)) {
                vs[2] = shadow_length(toks[pos])?;
                if vs[2].resolve_signed(1.0, 1.0, 1.0).is_ok_and(|b| b < 0.0) { return Err(syntax_err()); }
                pos += 1;
                if kind == CssShadowKind::Box && toks.get(pos).is_some_and(|t| shadow_num_start(t)) {
                    vs[3] = shadow_length(toks[pos])?;
                    pos += 1;
                }
            }
            geom = Some(vs);
        } else if kind == CssShadowKind::Box && !inset && t.eq_ignore_ascii_case("inset") && geom.is_some() {
            inset = true;
            pos += 1;
            if pos != toks.len() { return Err(syntax_err()); }
        } else if color.is_none() {
            color = Some(parse_color(t, 0, colors)?);
            pos += 1;
        } else {
            return Err(syntax_err());
        }
    }
    Ok(ShadowComponents { geometry: geom.ok_or_else(syntax_err)?, color: color.unwrap_or(PaintColor::Current), inset })
}

fn parse_shadows(value: &str, kind: CssShadowKind, colors: &CssColorTable) -> Result<CssShadowValue, CssError> {
    if value.eq_ignore_ascii_case("inherit") || kind == CssShadowKind::Icon && value.eq_ignore_ascii_case("unset") {
        return Ok(CssShadowValue::Inherit);
    }
    if css_keyword(value, &["none", "initial", "unset"]) { return Ok(CssShadowValue::Parsed(Vec::new())); }
    let items = css_comma_items(value, 0)?;
    if items.len() > MAX_CSS_BOX_SHADOWS { return Err(limit_err()); }
    Ok(CssShadowValue::Parsed(items.into_iter().map(|s| shadow_components(s, kind, colors)).collect::<Result<_, _>>()?))
}

fn parse_font_property(property: &str, value: &str) -> Result<CssFontValue, CssError> {
    use crate::text_attributes::{TextFontStretch as St, TextFontStyle as Sy, TextFontVariant as Vr};
    let prop = match CssFontProperty::NAMES.iter().position(|n| *n == property) {
        Some(0) => CssFontProperty::Family,
        Some(1) => CssFontProperty::Style,
        Some(2) => CssFontProperty::Variant,
        Some(3) => CssFontProperty::Weight,
        Some(4) => CssFontProperty::Stretch,
        _ => return Err(unsup_err()),
    };
    let kw = value.to_ascii_lowercase();
    if kw == "initial" { return Ok(CssFontValue::Initial(prop)); }
    if matches!(kw.as_str(), "inherit" | "unset") { return Ok(CssFontValue::Inherit(prop)); }
    Ok(match (prop, kw.as_str()) {
        (CssFontProperty::Family, _) => CssFontValue::Family(Arc::from(parse_font_families(value)?)),
        (CssFontProperty::Style, "normal") => CssFontValue::Style(Sy::Normal),
        (CssFontProperty::Style, "italic") => CssFontValue::Style(Sy::Italic),
        (CssFontProperty::Style, "oblique") => CssFontValue::Style(Sy::Oblique),
        (CssFontProperty::Variant, "normal") => CssFontValue::Variant(Vr::Normal),
        (CssFontProperty::Variant, "small-caps") => CssFontValue::Variant(Vr::SmallCaps),
        (CssFontProperty::Weight, "normal") => CssFontValue::Weight(400),
        (CssFontProperty::Weight, "bold") => CssFontValue::Weight(700),
        (CssFontProperty::Weight, "bolder" | "lighter") => CssFontValue::RelativeWeight { bolder: kw == "bolder" },
        (CssFontProperty::Weight, _) => {
            let w = kw.parse::<i32>().map_err(|_| unsup_err())?;
            if !(100..=1000).contains(&w) || w % 100 != 0 || !kw.bytes().all(|b| b.is_ascii_digit()) || kw != w.to_string() {
                return Err(unsup_err());
            }
            CssFontValue::Weight(w)
        }
        (CssFontProperty::Stretch, n) => CssFontValue::Stretch(match n {
            "ultra-condensed" => St::UltraCondensed, "extra-condensed" => St::ExtraCondensed,
            "condensed" => St::Condensed, "semi-condensed" => St::SemiCondensed,
            "normal" => St::Normal, "semi-expanded" => St::SemiExpanded,
            "expanded" => St::Expanded, "extra-expanded" => St::ExtraExpanded,
            "ultra-expanded" => St::UltraExpanded,
            _ => return Err(unsup_err()),
        }),
        _ => return Err(unsup_err()),
    })
}

fn css_font_space(c: char) -> bool { matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000c}') }

fn css_font_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, quoted: bool) -> Result<Option<char>, CssError> {
    let c = chars.next().ok_or_else(syntax_err)?;
    if matches!(c, '\n' | '\r' | '\u{000c}') {
        if !quoted { return Err(syntax_err()); }
        if c == '\r' && chars.peek() == Some(&'\n') { chars.next(); }
        return Ok(None);
    }
    let Some(mut scalar) = c.to_digit(16) else { return Ok(Some(c)); };
    for _ in 1..6 {
        let Some(d) = chars.peek().and_then(|c| c.to_digit(16)) else { break; };
        scalar = scalar * 16 + d;
        chars.next();
    }
    if chars.peek().is_some_and(|c| css_font_space(*c))
        && chars.next() == Some('\r') && chars.peek() == Some(&'\n') { chars.next(); }
    Ok(Some(char::from_u32(scalar).filter(|c| *c != '\0').unwrap_or('\u{fffd}')))
}

fn parse_font_families(value: &str) -> Result<String, CssError> {
    let mut chars = value.chars().peekable();
    let mut families = Vec::new();
    loop {
        while chars.peek().is_some_and(|c| css_font_space(*c)) { chars.next(); }
        let mut fam = String::new();
        if let Some(q @ ('\'' | '"')) = chars.peek().copied() {
            chars.next();
            loop {
                match chars.next() {
                    Some(c) if c == q => break,
                    Some('\\') => if let Some(d) = css_font_escape(&mut chars, true)? { fam.push(d); },
                    Some(c) if !c.is_control() => fam.push(c),
                    _ => return Err(syntax_err()),
                }
            }
        } else {
            let (mut start, mut sep) = (true, false);
            while let Some(c) = chars.peek().copied() {
                if c == ',' { break; }
                chars.next();
                if css_font_space(c) { sep = !fam.is_empty(); start = true; continue; }
                if sep { fam.push(' '); sep = false; }
                let dec = if c == '\\' {
                    css_font_escape(&mut chars, false)?.ok_or_else(syntax_err)?
                } else {
                    if start && c == '-' && !chars.peek().is_some_and(|n| *n == '\\' || *n == '_' || n.is_ascii_alphabetic() || !n.is_ascii() && !n.is_control()) {
                        return Err(unsup_err());
                    }
                    if !(c == '-' || c == '_' || c.is_ascii_alphabetic() || !c.is_ascii() && !c.is_control() || !start && c.is_ascii_digit()) {
                        return Err(syntax_err());
                    }
                    c
                };
                fam.push(dec);
                start = false;
            }
        }
        if fam.is_empty() || fam.contains(',') || fam.chars().any(char::is_control)
            || fam.starts_with(|c: char| c.is_ascii_whitespace()) || fam.ends_with(|c: char| c.is_ascii_whitespace())
        {
            return Err(unsup_err());
        }
        families.push(fam);
        while chars.peek().is_some_and(|c| css_font_space(*c)) { chars.next(); }
        match chars.next() { None => break, Some(',') => {} _ => return Err(syntax_err()) }
    }
    Ok(families.join(","))
}

fn border_colors(value: &str, colors: &CssColorTable) -> Result<[PaintColor; BOX_SIDES], CssError> {
    let cs: Vec<_> = css_components(value, BOX_SIDES)?.into_iter().map(|t| parse_color(t, 0, colors)).collect::<Result<_, _>>()?;
    let top = *cs.first().ok_or_else(syntax_err)?;
    let right = cs.get(1).copied().unwrap_or(top);
    Ok([top, right, cs.get(2).copied().unwrap_or(top), cs.get(3).copied().unwrap_or(right)])
}

fn border_length_value(value: &str, signed: bool) -> Result<CssBorderWidthValue, CssError> {
    let lower = value.to_ascii_lowercase();
    if lower == "inherit" { return Ok(CssBorderWidthValue::Inherit); }
    if matches!(lower.as_str(), "initial" | "unset") { return Ok(CssBorderWidthValue::Initial); }
    if css_is_calc(value) {
        return Ok(CssBorderWidthValue::Length(CssBorderLength::Calc(parse_css_numeric(value, 0, CssNumberFlags::LENGTH)?)));
    }
    let unit = ["rem", "px", "pt", "pc", "in", "cm", "mm", "em", "ex"].into_iter().find(|u| lower.ends_with(*u));
    let n = unitless_number(unit.map_or(lower.as_str(), |u| &lower[..lower.len() - u.len()]))?;
    if (!signed && n < 0.0) || n.abs() > f64::from(MAX_CSS_LENGTH) { return Err(limit_err()); }
    Ok(CssBorderWidthValue::Length(match unit {
        None | Some("px") => CssBorderLength::Pixels(n),
        Some("pt") => CssBorderLength::Points(n),
        Some("pc") => CssBorderLength::Picas(n),
        Some("in") => CssBorderLength::Inches(n),
        Some("cm") => CssBorderLength::Centimeters(n),
        Some("mm") => CssBorderLength::Millimeters(n),
        Some("em") => CssBorderLength::Em(n),
        Some("ex") => CssBorderLength::Ex(n),
        Some("rem") => CssBorderLength::Rem(n),
        _ => return Err(unsup_err()),
    }))
}

fn outline_color(value: &str, colors: &CssColorTable) -> Result<CssOutlineColorValue, CssError> {
    Ok(match value.to_ascii_lowercase().as_str() {
        "inherit" => CssOutlineColorValue::Inherit,
        "initial" | "unset" => CssOutlineColorValue::Initial,
        _ => CssOutlineColorValue::Color(parse_color(value, 0, colors)?),
    })
}

fn outline_radius(value: &str) -> Result<CssOutlineRadiusValue, CssError> {
    Ok(match value.to_ascii_lowercase().as_str() {
        "inherit" => CssOutlineRadiusValue::Inherit,
        "initial" | "unset" => CssOutlineRadiusValue::Initial,
        _ => CssOutlineRadiusValue::Radius(corner_radius(value)?),
    })
}

fn outline_shorthand(value: &str, colors: &CssColorTable) -> Result<Declaration, CssError> {
    if css_keyword(value, &["inherit", "initial", "unset"]) {
        return Ok(Declaration::Outline {
            color: outline_color(value, colors)?,
            width: border_length_value(value, false)?,
            style: border_style_value(value)?,
        });
    }
    let (mut color, mut width, mut style) = (None, None, None);
    for t in css_components(value, 3)? {
        if css_keyword(t, &["inherit", "initial", "unset"]) { return Err(syntax_err()); }
        if style.is_none() && let Ok(v) = border_style_value(t) { style = Some(v); }
        else if width.is_none() && let Ok(v) = border_length_value(t, false) { width = Some(v); }
        else if color.is_none() && let Ok(v) = outline_color(t, colors) { color = Some(v); }
        else { return Err(syntax_err()); }
    }
    Ok(Declaration::Outline {
        color: color.unwrap_or(CssOutlineColorValue::Initial),
        width: width.unwrap_or(CssBorderWidthValue::Initial),
        style: style.unwrap_or(CssBorderStyleValue::Initial),
    })
}

fn border_style_value(value: &str) -> Result<CssBorderStyleValue, CssError> {
    Ok(match value.to_ascii_lowercase().as_str() {
        "inherit" => CssBorderStyleValue::Inherit,
        "initial" | "unset" => CssBorderStyleValue::Initial,
        n => CssBorderStyleValue::Style(match n {
            "none" => CssBorderStyle::None, "hidden" => CssBorderStyle::Hidden,
            "solid" => CssBorderStyle::Solid, "dotted" => CssBorderStyle::Dotted,
            "dashed" => CssBorderStyle::Dashed, "double" => CssBorderStyle::Double,
            "groove" => CssBorderStyle::Groove, "ridge" => CssBorderStyle::Ridge,
            "inset" => CssBorderStyle::Inset, "outset" => CssBorderStyle::Outset,
            _ => return Err(unsup_err()),
        }),
    })
}

fn border_side_tokens<T: Copy>(tokens: &[&str], parse: fn(&str) -> Result<T, CssError>) -> Result<[T; BOX_SIDES], CssError> {
    if tokens.is_empty() || tokens.len() > BOX_SIDES
        || (tokens.len() > 1 && tokens.iter().any(|t| css_keyword(t, &["inherit", "initial", "unset"])))
    {
        return Err(syntax_err());
    }
    let mut vals = [parse(tokens[0])?; BOX_SIDES];
    for (i, t) in tokens.iter().enumerate().skip(1) { vals[i] = parse(t)?; }
    if tokens.len() < BOX_SIDES { vals[3] = vals[1]; }
    Ok(vals)
}

fn border_image_value<T>(value: &str, parse: impl FnOnce(&str) -> Result<T, CssError>) -> Result<CssBorderImageValue<T>, CssError> {
    Ok(match value.to_ascii_lowercase().as_str() {
        "inherit" => CssBorderImageValue::Inherit,
        "initial" | "unset" => CssBorderImageValue::Initial,
        _ => CssBorderImageValue::Value(parse(value)?),
    })
}

fn border_image_number(value: &str) -> Result<f64, CssError> {
    let n = unitless_number(value)?;
    if n < 0.0 || n > f64::from(MAX_CSS_LENGTH) { return Err(limit_err()); }
    Ok(n)
}

fn parse_image_source(value: &str, tables: &mut CssValueTables, base: Option<&Arc<str>>) -> Result<Option<CssImageSpecId>, CssError> {
    if value.trim().eq_ignore_ascii_case("none") { return Ok(None); }
    let img = crate::css_image::parse_css_image(value, 0, tables, base)?;
    Ok(Some(tables.push_image(img)))
}

fn border_image_slice(v: &str) -> Result<CssBorderImageSlice, CssError> {
    Ok(match v.strip_suffix('%') {
        Some(p) => CssBorderImageSlice::Percent(border_image_number(p)?),
        None => CssBorderImageSlice::Pixels(border_image_number(v)?),
    })
}

fn border_image_slice_tokens(toks: &[&str]) -> Result<CssBorderImageSlices, CssError> {
    let lead = toks.first().is_some_and(|t| t.eq_ignore_ascii_case("fill"));
    let trail = toks.last().is_some_and(|t| t.eq_ignore_ascii_case("fill"));
    if lead && trail { return Err(syntax_err()); }
    let sides = border_side_tokens(&toks[usize::from(lead)..toks.len() - usize::from(trail)], border_image_slice)?;
    Ok(CssBorderImageSlices { sides, fill: lead || trail })
}

fn border_image_width(v: &str) -> Result<CssBorderImageWidthValue, CssError> {
    if let Some(p) = v.strip_suffix('%') { return Ok(CssBorderImageWidthValue::Percent(border_image_number(p)?)); }
    if unitless_number(v).is_ok() { return Ok(CssBorderImageWidthValue::Multiplier(border_image_number(v)?)); }
    match border_length_value(v, false)? { CssBorderWidthValue::Length(l) => Ok(CssBorderImageWidthValue::Length(l)), _ => Err(syntax_err()) }
}

fn border_image_repeat_style(v: &str) -> Option<CssBorderImageRepeat> {
    Some(match v.to_ascii_lowercase().as_str() {
        "stretch" => CssBorderImageRepeat::Stretch, "repeat" => CssBorderImageRepeat::Repeat,
        "round" => CssBorderImageRepeat::Round, "space" => CssBorderImageRepeat::Space,
        _ => return None,
    })
}

fn border_image_repeat_tokens(toks: &[&str]) -> Result<[CssBorderImageRepeat; 2], CssError> {
    if toks.is_empty() || toks.len() > 2 { return Err(syntax_err()); }
    let a = border_image_repeat_style(toks[0]).ok_or_else(syntax_err)?;
    let b = toks.get(1).map(|t| border_image_repeat_style(t).ok_or_else(syntax_err)).transpose()?.unwrap_or(a);
    Ok([a, b])
}

fn border_image_shorthand(value: &str, tables: &mut CssValueTables, base: Option<&Arc<str>>) -> Result<CssBorderImageDeclaration, CssError> {
    if css_keyword(value, &["inherit", "initial", "unset"]) {
        fn kw<T>(inh: bool) -> CssBorderImageValue<T> {
            if inh { CssBorderImageValue::Inherit } else { CssBorderImageValue::Initial }
        }
        let inh = value.eq_ignore_ascii_case("inherit");
        return Ok(CssBorderImageDeclaration { source: kw(inh), slices: kw(inh), widths: kw(inh), repeat: kw(inh) });
    }
    let toks = css_separated_components(value, 13, true)?;
    if toks.is_empty() { return Err(syntax_err()); }
    let (mut source, mut slices, mut widths, mut repeat, mut i) = (None, None, None, None, 0);
    while let Some(&t) = toks.get(i) {
        if source.is_none() && (t.eq_ignore_ascii_case("none") || t.contains('(')) {
            source = Some(parse_image_source(t, tables, base)?); i += 1;
        } else if repeat.is_none() && border_image_repeat_style(t).is_some() {
            let s = i; i += 1;
            if toks.get(i).is_some_and(|t| border_image_repeat_style(t).is_some()) { i += 1; }
            repeat = Some(border_image_repeat_tokens(&toks[s..i])?);
        } else if slices.is_none() {
            let s = i;
            if t.eq_ignore_ascii_case("fill") { i += 1; }
            let ns = i;
            while i - ns < BOX_SIDES && toks.get(i).is_some_and(|t| border_image_slice(t).is_ok()) { i += 1; }
            if toks.get(i).is_some_and(|t| t.eq_ignore_ascii_case("fill")) { i += 1; }
            slices = Some(border_image_slice_tokens(&toks[s..i])?);
            if toks.get(i) == Some(&"/") {
                i += 1;
                let ws = i;
                while i - ws < BOX_SIDES && toks.get(i).is_some_and(|t| border_image_width(t).is_ok()) { i += 1; }
                widths = Some(border_side_tokens(&toks[ws..i], border_image_width)?);
            }
        } else {
            return Err(syntax_err());
        }
    }
    Ok(CssBorderImageDeclaration {
        source: source.map_or(CssBorderImageValue::Initial, CssBorderImageValue::Value),
        slices: slices.map_or(CssBorderImageValue::Initial, CssBorderImageValue::Value),
        widths: widths.map_or(CssBorderImageValue::Initial, CssBorderImageValue::Value),
        repeat: repeat.map_or(CssBorderImageValue::Initial, CssBorderImageValue::Value),
    })
}

fn declaration(property: &str, value: &str, tables: &mut CssValueTables, base: Option<&Arc<str>>) -> Result<Declaration, CssError> {
    let v = value.trim();
    Ok(match property {
        "-gtk-icon-source" => {
            let src = if v.eq_ignore_ascii_case("inherit") { CssIconSourceValue::Inherit }
                else if css_keyword(v, &["builtin", "initial", "unset"]) { CssIconSourceValue::Builtin }
                else { match parse_image_source(v, tables, base)? { None => CssIconSourceValue::None, Some(id) => CssIconSourceValue::Image(id) } };
            tables.icon_sources.push(src);
            Declaration::IconSource(CssIconSourceId(tables.icon_sources.len() - 1))
        }
        "-gtk-icon-transform" => {
            tables.icon_transforms.push(icon_transform_value(v)?);
            Declaration::IconTransform(CssIconTransformId(tables.icon_transforms.len() - 1))
        }
        "font-family" | "font-style" | "font-variant" | "font-weight" | "font-stretch" => {
            tables.font_values.push(parse_font_property(property, v)?);
            Declaration::Font(CssFontValueId(tables.font_values.len() - 1))
        }
        "-gtk-key-bindings" | "gtk-key-bindings" => {
            tables.binding_values.push(parse_binding_names(v)?);
            Declaration::KeyBindings(CssBindingValueId(tables.binding_values.len() - 1))
        }
        "-gtk-icon-shadow" | "icon-shadow" | "box-shadow" | "text-shadow" => {
            let kind = if property == "box-shadow" { CssShadowKind::Box } else { CssShadowKind::Icon };
            tables.shadow_values.push(parse_shadows(v, kind, &tables.colors)?);
            let id = CssShadowValueId(tables.shadow_values.len() - 1);
            if kind == CssShadowKind::Box { Declaration::BoxShadow(id) }
            else if property == "text-shadow" { Declaration::TextShadow(id) }
            else { Declaration::IconShadow(id) }
        }
        "opacity" => Declaration::Opacity(opacity_number(v)?),
        "-gtk-dpi" => Declaration::Dpi(dpi_number(v)?),
        "color" => Declaration::Color(parse_color(v, 0, &tables.colors)?),
        "caret-color" | "-gtk-secondary-caret-color" => Declaration::CaretColor {
            secondary: property == "-gtk-secondary-caret-color", value: parse_color(v, 0, &tables.colors)?,
        },
        "background-color" => Declaration::Background(parse_color(v, 0, &tables.colors)?),
        "background-image" => {
            let bg = crate::css_image::parse_background_image(v, 0, tables, base)?;
            tables.background_images.push(bg);
            Declaration::BackgroundImage(CssBackgroundImageId(tables.background_images.len() - 1))
        }
        "border-image" => Declaration::BorderImage(border_image_shorthand(v, tables, base)?),
        "border-image-source" => Declaration::BorderImageSource(border_image_value(v, |s| parse_image_source(s, tables, base))?),
        "border-image-slice" => Declaration::BorderImageSlice(border_image_value(v, |s| border_image_slice_tokens(&css_components(s, 5)?))?),
        "border-image-width" => Declaration::BorderImageWidth(border_image_value(v, |s| border_side_tokens(&css_components(s, 4)?, border_image_width))?),
        "border-image-repeat" => Declaration::BorderImageRepeat(border_image_value(v, |s| border_image_repeat_tokens(&css_components(s, 2)?))?),
        "outline-radius" | "-gtk-outline-radius" => Declaration::OutlineRadii(match v.to_ascii_lowercase().as_str() {
            "inherit" => [CssOutlineRadiusValue::Inherit; CORNER_COUNT],
            "initial" | "unset" => [CssOutlineRadiusValue::Initial; CORNER_COUNT],
            _ => border_radii(v)?.corners().map(CssOutlineRadiusValue::Radius),
        }),
        "outline" => outline_shorthand(v, &tables.colors)?,
        "outline-color" => Declaration::OutlineColor(outline_color(v, &tables.colors)?),
        "outline-width" => Declaration::OutlineWidth(border_length_value(v, false)?),
        "outline-offset" => Declaration::OutlineOffset(border_length_value(v, true)?),
        "outline-style" => Declaration::OutlineStyle(border_style_value(v)?),
        "-gtk-outline-top-left-radius" | "outline-top-left-radius" => Declaration::OutlineCornerRadius(Corner::TopLeft, outline_radius(v)?),
        "-gtk-outline-top-right-radius" | "outline-top-right-radius" => Declaration::OutlineCornerRadius(Corner::TopRight, outline_radius(v)?),
        "-gtk-outline-bottom-right-radius" | "outline-bottom-right-radius" => Declaration::OutlineCornerRadius(Corner::BottomRight, outline_radius(v)?),
        "-gtk-outline-bottom-left-radius" | "outline-bottom-left-radius" => Declaration::OutlineCornerRadius(Corner::BottomLeft, outline_radius(v)?),
        "border-color" => Declaration::Border(border_colors(v, &tables.colors)?),
        "border-top-color" => Declaration::BorderSide(Side::Top, parse_color(v, 0, &tables.colors)?),
        "border-right-color" => Declaration::BorderSide(Side::Right, parse_color(v, 0, &tables.colors)?),
        "border-bottom-color" => Declaration::BorderSide(Side::Bottom, parse_color(v, 0, &tables.colors)?),
        "border-left-color" => Declaration::BorderSide(Side::Left, parse_color(v, 0, &tables.colors)?),
        "border-width" => Declaration::BorderWidth(border_side_tokens(&css_components(v, 4)?, |s| border_length_value(s, false))?),
        "border-top-width" => Declaration::BorderWidthSide(Side::Top, border_length_value(v, false)?),
        "border-right-width" => Declaration::BorderWidthSide(Side::Right, border_length_value(v, false)?),
        "border-bottom-width" => Declaration::BorderWidthSide(Side::Bottom, border_length_value(v, false)?),
        "border-left-width" => Declaration::BorderWidthSide(Side::Left, border_length_value(v, false)?),
        "border-style" => Declaration::BorderStyle(border_side_tokens(&css_components(v, 4)?, border_style_value)?),
        "border-top-style" => Declaration::BorderStyleSide(Side::Top, border_style_value(v)?),
        "border-right-style" => Declaration::BorderStyleSide(Side::Right, border_style_value(v)?),
        "border-bottom-style" => Declaration::BorderStyleSide(Side::Bottom, border_style_value(v)?),
        "border-left-style" => Declaration::BorderStyleSide(Side::Left, border_style_value(v)?),
        "border-radius" => Declaration::BorderRadius(border_radii(v)?),
        "border-top-left-radius" => Declaration::CornerRadius(Corner::TopLeft, corner_radius(v)?),
        "border-top-right-radius" => Declaration::CornerRadius(Corner::TopRight, corner_radius(v)?),
        "border-bottom-right-radius" => Declaration::CornerRadius(Corner::BottomRight, corner_radius(v)?),
        "border-bottom-left-radius" => Declaration::CornerRadius(Corner::BottomLeft, corner_radius(v)?),
        "min-width" => Declaration::MinWidth(box_length(v, false)?),
        "min-height" => Declaration::MinHeight(box_length(v, false)?),
        "padding" => Declaration::Padding(box_lengths(v, false)?),
        "padding-top" => Declaration::PaddingSide(Side::Top, box_length(v, false)?),
        "padding-right" => Declaration::PaddingSide(Side::Right, box_length(v, false)?),
        "padding-bottom" => Declaration::PaddingSide(Side::Bottom, box_length(v, false)?),
        "padding-left" => Declaration::PaddingSide(Side::Left, box_length(v, false)?),
        "margin" => Declaration::Margin(box_lengths(v, true)?),
        "margin-top" => Declaration::MarginSide(Side::Top, box_length(v, true)?),
        "margin-right" => Declaration::MarginSide(Side::Right, box_length(v, true)?),
        "margin-bottom" => Declaration::MarginSide(Side::Bottom, box_length(v, true)?),
        "margin-left" => Declaration::MarginSide(Side::Left, box_length(v, true)?),
        "-gtk-icon-effect" | "-gtk-image-effect" => Declaration::IconEffect(match v.to_ascii_lowercase().as_str() {
            "none" | "initial" => Some(CssIconEffect::None),
            "highlight" => Some(CssIconEffect::Highlight),
            "dim" => Some(CssIconEffect::Dim),
            "inherit" | "unset" => None,
            _ => return Err(unsup_err()),
        }),
        "font-size" => Declaration::FontSize(font_size_value(v)?),
        _ => return Err(css_err(ErrorKind::InvalidProperty, "css: unknown property")),
    })
}

fn parse_binding_names(value: &str) -> Result<CssBindingValue, CssError> {
    if value.eq_ignore_ascii_case("inherit") { return Ok(CssBindingValue::Inherit); }
    if css_keyword(value, &["initial", "unset"]) { return Ok(CssBindingValue::Names(Vec::new())); }
    let mut names = Vec::new();
    for part in value.split(',') {
        let name = part.trim();
        validate_identifier(name)?;
        if !name.eq_ignore_ascii_case("none") { names.push(name.to_owned()); }
    }
    Ok(CssBindingValue::Names(names))
}

fn radius_length(value: &str) -> Result<CssRadiusLength, CssError> {
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-'));
    if css_is_calc(value) || (!unit.is_empty() && unit != "%" && !unit.eq_ignore_ascii_case("px")) {
        let calc = parse_css_numeric(value, 0, CssNumberFlags::LENGTH_PERCENT)?;
        if calc.is_negative_literal() { return Err(limit_err()); }
        return Ok(CssRadiusLength::Calc(calc));
    }
    let (num, pct) = match value.strip_suffix('%') {
        Some(n) => (n, true),
        None => (value.strip_suffix("px").unwrap_or(value), false),
    };
    if num.bytes().any(|b| b.is_ascii_alphabetic() || b == b'(') { return Err(unsup_err()); }
    let n = decimal_number(num)?;
    if n < 0.0 || n > f64::from(MAX_CSS_LENGTH) { return Err(limit_err()); }
    Ok(if pct { CssRadiusLength::Percent(n) } else { CssRadiusLength::Pixels(n) })
}

fn corner_radius(value: &str) -> Result<CssCornerRadius, CssError> {
    let mut words = value.split_ascii_whitespace();
    let x = radius_length(words.next().ok_or_else(syntax_err)?)?;
    let y = words.next().map(radius_length).transpose()?.unwrap_or(x);
    if words.next().is_some() { return Err(syntax_err()); }
    Ok(CssCornerRadius { x, y })
}

fn expand_four<T: Copy>(items: &[T]) -> Result<[T; 4], CssError> {
    Ok(match *items {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return Err(syntax_err()),
    })
}

fn radius_axis(value: &str) -> Result<[CssRadiusLength; 4], CssError> {
    let ls: Vec<_> = value.split_ascii_whitespace().map(radius_length).collect::<Result<_, _>>()?;
    expand_four(&ls)
}

fn border_radii(value: &str) -> Result<CssBorderRadii, CssError> {
    let (hx, vy) = match value.split_once('/') {
        Some((h, v)) => {
            if v.contains('/') { return Err(syntax_err()); }
            (radius_axis(h)?, radius_axis(v)?)
        }
        None => { let h = radius_axis(value)?; (h, h) }
    };
    let c = |i: usize| CssCornerRadius { x: hx[i], y: vy[i] };
    Ok(CssBorderRadii { top_left: c(0), top_right: c(1), bottom_right: c(2), bottom_left: c(3) })
}

fn box_length(value: &str, signed: bool) -> Result<CssBorderLength, CssError> {
    match border_length_value(value.trim(), signed)? { CssBorderWidthValue::Length(l) => Ok(l), _ => Err(unsup_err()) }
}

fn box_lengths(value: &str, signed: bool) -> Result<[CssBorderLength; BOX_SIDES], CssError> {
    let ls: Vec<_> = value.split_ascii_whitespace().map(|w| box_length(w, signed)).collect::<Result<_, _>>()?;
    expand_four(&ls)
}

pub(crate) fn parse_color(value: &str, offset: usize, colors: &CssColorTable) -> Result<PaintColor, CssError> {
    Ok(colors.intern(parse_color_expr(value, offset)?))
}

fn parse_literal_color(value: &str) -> Result<PaintColor, CssError> {
    if value.eq_ignore_ascii_case("currentcolor") { return Ok(PaintColor::Current); }
    if value.get(..3).is_some_and(|n| n.eq_ignore_ascii_case("rgb")) {
        return Ok(PaintColor::Fixed(ProfiledColor::parse_rgb_function(value, RgbProfile::Srgb).map_err(|_| syntax_err())?));
    }
    let pixel = if let Some(hex) = value.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(syntax_err()); }
        let dig = |i: usize| char::from(hex.as_bytes()[i]).to_digit(16).expect("hex") as u8;
        let pair = |i: usize| (dig(i) << 4) | dig(i + 1);
        match hex.len() {
            3 => RgbaPixel::new(dig(0) * 17, dig(1) * 17, dig(2) * 17, u8::MAX),
            4 => RgbaPixel::new(dig(0) * 17, dig(1) * 17, dig(2) * 17, dig(3) * 17),
            6 => RgbaPixel::new(pair(0), pair(2), pair(4), u8::MAX),
            8 => RgbaPixel::new(pair(0), pair(2), pair(4), pair(6)),
            _ => return Err(syntax_err()),
        }
    } else if value.eq_ignore_ascii_case("transparent") { RgbaPixel::TRANSPARENT }
    else if value.eq_ignore_ascii_case("black") { RgbaPixel::BLACK }
    else if value.eq_ignore_ascii_case("white") { RgbaPixel::WHITE }
    else if value.eq_ignore_ascii_case("red") { RgbaPixel::new(u8::MAX, 0, 0, u8::MAX) }
    else if value.eq_ignore_ascii_case("green") { RgbaPixel::new(0, 128, 0, u8::MAX) }
    else if value.eq_ignore_ascii_case("blue") { RgbaPixel::new(0, 0, u8::MAX, u8::MAX) }
    else { return Err(unsup_err()); };
    Ok(PaintColor::Fixed(ProfiledColor::from_pixel(pixel, RgbProfile::Srgb)))
}

// ---------------------------------------------------------------------------------------------
// Mutable CSS provider & named theme provider cache

pub(crate) fn css_image_load_error(url: &CssImageUrl, error: &dyn fmt::Display) -> CssError {
    ToolkitError::message(
        ErrorDomain::Style,
        ErrorKind::Render,
        format!("css: image load (url={:?}, base={:?}, message={:?})", url.url, url.base, error.to_string()),
    )
}

struct CssProviderState { revision: u64, source: String, stylesheet: Arc<CssStylesheet> }

#[doc(hidden)]
pub struct CssProviderInner {
    state: RefCell<CssProviderState>,
    changed: crate::signal::Signal<()>,
    unhandled_error: RefCell<Option<CssError>>,
    theme_directory: RefCell<Option<std::path::PathBuf>>,
}

#[derive(Clone)]
pub struct CssProvider(Rc<CssProviderInner>);

crate::impl_rc_handle!(CssProvider => CssProviderInner);
pub(crate) type WeakCssProvider = crate::handle::WeakHandle<CssProvider>;

impl Default for CssProvider { fn default() -> Self { Self::new() } }

fn empty_stylesheet(priority: u32) -> CssStylesheet { CssStylesheet::parse("", priority).expect("empty CSS") }

impl CssProvider {
    #[cfg(test)]
    pub(crate) fn take_unhandled_error(&self) -> Option<CssError> {
        self.0.unhandled_error.borrow_mut().take()
    }

    pub(crate) fn owns_image(&self, reference: CssImageReference) -> bool {
        self.0.state.borrow().stylesheet.image_url(reference).is_some()
    }

    pub(crate) fn report_image_error(&self, reference: CssImageReference, revision: u64, error: CssError) -> Result<(), ToolkitError> {
        {
            let state = self.0.state.borrow();
            if state.revision != revision || state.stylesheet.image_url(reference).is_none() {
                return Err(css_err(ErrorKind::Stale, "css provider: stale image"));
            }
        }
        *self.0.unhandled_error.borrow_mut() = Some(error);
        Ok(())
    }

    pub fn new() -> Self {
        Self(Rc::new(CssProviderInner {
            state: RefCell::new(CssProviderState { revision: 0, source: String::new(), stylesheet: Arc::new(empty_stylesheet(0)) }),
            changed: crate::signal::Signal::new(),
            unhandled_error: RefCell::new(None),
            theme_directory: RefCell::new(None),
        }))
    }

    pub(crate) fn same_provider(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn downgrade(&self) -> WeakCssProvider { crate::handle::RcHandle::downgrade(self) }

    crate::signal_methods! {
        pub connect connect_changed(&()) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }

    pub fn revision(&self) -> u64 { self.0.state.borrow().revision }
    pub fn stylesheet(&self) -> Arc<CssStylesheet> { self.0.state.borrow().stylesheet.clone() }
    pub fn to_string(&self) -> String { self.0.state.borrow().source.clone() }
    pub(crate) fn theme_directory(&self) -> Option<std::path::PathBuf> { self.0.theme_directory.borrow().clone() }

    fn publish(&self, source: String, stylesheet: CssStylesheet) {
        let mut s = self.0.state.borrow_mut();
        s.revision += 1;
        s.source = source;
        s.stylesheet = Arc::new(stylesheet);
    }

    pub fn load_from_data(&self, source: &str, priority: u32) -> Result<(), ToolkitError> {
        self.load_source(source, priority, None, true)
    }

    fn load_source(&self, source: &str, priority: u32, file: Option<&str>, propagate: bool) -> Result<(), ToolkitError> {
        let mut loader = |url: &str, base: Option<&str>| css_import_source(url, base);
        let (stylesheet, issues) = CssStylesheet::parse_recovering(source, priority, file, Some(&mut loader));
        self.publish(source.to_owned(), stylesheet);
        *self.0.theme_directory.borrow_mut() = None;
        if let Some(last) = issues.last() {
            *self.0.unhandled_error.borrow_mut() = Some(last.clone());
        }
        let first = issues.into_iter().next().filter(|_| propagate);
        if first.is_some() {
            self.publish(String::new(), empty_stylesheet(priority));
        }
        self.0.changed.emit(&());
        match first {
            Some(err) => Err(ToolkitError::message(ErrorDomain::Style, ErrorKind::Style, format!("css provider: css: {err:?}"))),
            None => Ok(()),
        }
    }

    pub(crate) fn load_from_resource(&self, path: &str, priority: u32) -> Result<(), ToolkitError> {
        let source = crate::resource_registry::ResourceRegistry::get_default()
            .lookup_data(path)
            .ok()
            .and_then(|b| String::from_utf8(b).ok());
        let origin = match crate::file_chooser::encode_uri_path(path.as_bytes()) {
            Ok(esc) => format!("{RESOURCE_URI_PREFIX}/{}", esc.trim_start_matches('/')),
            Err(e) => return self.failed_load(ToolkitError::message(ErrorDomain::Style, ErrorKind::Io, format!("css provider: io: {:?}", e.to_string())), priority),
        };
        let Some(source) = source else {
            return self.failed_load(css_err(ErrorKind::Unsupported, "css provider: unsupported resource"), priority);
        };
        let _ = self.load_source(&source, priority, Some(&origin), false);
        Ok(())
    }

    pub(crate) fn load_from_path(&self, path: &std::path::Path, priority: u32) -> Result<(), ToolkitError> {
        self.load_file(path, priority, true)
    }

    fn load_file(&self, path: &std::path::Path, priority: u32, propagate: bool) -> Result<(), ToolkitError> {
        let io = |e: &dyn fmt::Display| ToolkitError::message(ErrorDomain::Style, ErrorKind::Io, format!("css provider: io: {:?}", e.to_string()));
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            match std::env::current_dir() {
                Ok(d) => d.join(path),
                Err(e) => return self.failed_load(io(&e), priority),
            }
        };
        let loc = match crate::file_chooser::FileLocation::from_path(&abs) {
            Ok(l) => l,
            Err(e) => return self.failed_load(io(&e), priority),
        };
        match std::fs::read_to_string(loc.path()) {
            Ok(src) => {
                let res = self.load_source(&src, priority, Some(loc.uri()), propagate);
                if propagate { res } else { Ok(()) }
            }
            Err(e) => self.failed_load(io(&e), priority),
        }
    }

    fn failed_load(&self, error: ToolkitError, priority: u32) -> Result<(), ToolkitError> {
        self.publish(String::new(), empty_stylesheet(priority));
        *self.0.theme_directory.borrow_mut() = None;
        *self.0.unhandled_error.borrow_mut() = Some(error.clone());
        self.0.changed.emit(&());
        Err(error)
    }
}

fn css_import_source(url: &str, base: Option<&str>) -> Result<(String, String), String> {
    let resource_root = format!("{RESOURCE_URI_PREFIX}/");
    let absolute = if css_uri_scheme(url).is_some() {
        url.to_owned()
    } else if let Some(base) = base {
        let dir = base.rfind('/').map_or(base, |i| &base[..=i]);
        if url.starts_with('/') {
            let se = dir.find("://").map_or(0, |i| i + 3);
            let ae = dir[se..].find('/').map_or(dir.len(), |i| se + i);
            format!("{}{url}", &dir[..ae])
        } else {
            format!("{dir}{url}")
        }
    } else {
        let dir = std::env::current_dir().map_err(|e| e.to_string())?;
        crate::file_chooser::FileLocation::from_path(&dir.join(url)).map_err(|e| e.to_string())?.uri().to_owned()
    };
    if let Some(path) = absolute.strip_prefix(&resource_root) {
        let bytes = crate::file_chooser::decode_uri_path(&format!("/{path}")).map_err(|e| e.to_string())?;
        let path = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let data = crate::resource_registry::ResourceRegistry::get_default()
            .lookup_data(&path)
            .map_err(|_| format!("resource {path} does not exist"))?;
        return Ok((String::from_utf8(data).map_err(|e| e.to_string())?, absolute));
    }
    let loc = crate::file_chooser::FileLocation::from_uri(&absolute).map_err(|e| e.to_string())?;
    Ok((std::fs::read_to_string(loc.path()).map_err(|e| e.to_string())?, loc.uri().to_owned()))
}

const DEFAULT_THEME_NAME: &str = "Adwaita";
const THEME_RESOURCE_PREFIX: &str = "/org/gtk/libgtk/theme";

#[derive(Clone)]
pub(crate) struct CssProviders {
    named: Rc<RefCell<BTreeMap<String, CssProvider>>>,
    directories: crate::settings::SettingsDirectories,
}

impl Default for CssProviders { fn default() -> Self { Self::new() } }

impl CssProviders {
    pub fn new() -> Self {
        Self { named: Rc::default(), directories: crate::settings::SettingsDirectories::from_environment() }
    }

    pub(crate) fn get_named(&self, name: &str, variant: Option<&str>) -> Option<CssProvider> {
        if name.is_empty() || name.contains('\0') || variant.is_some_and(|v| v.contains('\0')) { return None; }
        let key = variant.map_or_else(|| name.to_owned(), |v| format!("{name}-{v}"));
        if let Some(p) = self.named.borrow().get(&key) { return Some(p.clone()); }
        let provider = CssProvider::new();
        self.load_named(&provider, name, variant);
        self.named.borrow_mut().insert(key, provider.clone());
        Some(provider)
    }

    fn load_named(&self, provider: &CssProvider, name: &str, variant: Option<&str>) {
        let file = variant.map_or_else(|| "gtk.css".to_owned(), |v| format!("gtk-{v}.css"));
        let res = format!("{THEME_RESOURCE_PREFIX}/{name}/{file}");
        if crate::resource_registry::ResourceRegistry::get_default().contains(&res) {
            let _ = provider.load_from_resource(&res, 0);
            return;
        }
        if let Some(path) = self.directories.find_theme(name, variant) {
            let _ = provider.load_file(&path, 0, false);
            *provider.0.theme_directory.borrow_mut() = path.parent().map(std::path::Path::to_path_buf);
            return;
        }
        if variant.is_some() { self.load_named(provider, name, None); }
        else if name != DEFAULT_THEME_NAME { self.load_named(provider, DEFAULT_THEME_NAME, None); }
    }
}

#[cfg(test)]
pub(crate) fn resolve_css(providers: &[&CssStylesheet], path: &[CssNode]) -> Result<CssComputedStyle, CssError> {
    Ok(resolve_css_cascade(providers, None, None, None, path, None)?.result)
}
