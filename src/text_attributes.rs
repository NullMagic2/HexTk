//! Module: hex_toolkit::text_attributes
//! Purpose: Own text appearance values, font descriptions and priority-resolved styles.
//! Created: 2026-10-25
//! Architecture: TextTag supplies overrides; TextBuffer resolves tagged regions into owned values;
//! font/language providers feed the Rust shaper and vector paint.
//! Provenance: GTK3.24.52 gtktextattributes/gtktexttag; Pango1.56.4 pangocairo-render/fonts.c.

use crate::color::{GdkRgba, ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::Font;
use crate::gdk_values::GdkColor;
use crate::text_layout::{ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextLineAlignment};
use crate::text_run::{GlyphRasterOptions, MissingGlyphPolicy, TextShapeDirection, TextShapeFeature, TextShapingConfig};
use crate::vector_path::{FlattenOptions, PathBounds, PathPoint};
use crate::vector_render::VectorFill;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

pub const TEXT_FONT_SCALE: i32 = crate::text_run::TEXT_LAYOUT_UNITS;
const FONT_WEIGHT_NORMAL: i32 = 400;
const MAX_FONT_DESCRIPTION_POINTS: f64 = 1_000_000.0;
pub(crate) const DOUBLE_UNDERLINE_SEPARATION: f64 = 2.0;
pub(crate) const ERROR_UNDERLINE_THICKNESS_MULTIPLIER: f64 = 3.0;

pub(crate) const FONT_DESCRIPTION_PROPERTIES: [(TextAttributeKey, &str, &str); 6] = [
    (TextAttributeKey::Family, "family", "family-set"), (TextAttributeKey::Style, "style", "style-set"),
    (TextAttributeKey::Variant, "variant", "variant-set"), (TextAttributeKey::Weight, "weight", "weight-set"),
    (TextAttributeKey::Stretch, "stretch", "stretch-set"), (TextAttributeKey::Size, "size", "size-set"),
];
const FONT_DESCRIPTION_FIELDS: [TextAttributeKey; 9] = [
    TextAttributeKey::Family, TextAttributeKey::Style, TextAttributeKey::Variant, TextAttributeKey::Weight,
    TextAttributeKey::Stretch, TextAttributeKey::Size, TextAttributeKey::FontGravity,
    TextAttributeKey::FontVariations, TextAttributeKey::FontDescriptionFeatures,
];

fn invalid_val() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text attribute: invalid value") }
fn arith_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text attribute: arithmetic") }
fn unknown_prop(name: &str) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::NotFound, format!("text attribute: unknown property: {:?}", name.to_owned()))
}
fn shape_error(error: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text attribute: shape: {:?}", error.to_string()))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextDirection { #[default] None, LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextJustification { #[default] Left, Right, Center, Fill }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextFontStyle { #[default] Normal, Oblique, Italic, Other(i32) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextFontVariant {
    #[default] Normal, SmallCaps, AllSmallCaps, PetiteCaps, AllPetiteCaps, Unicase, TitleCaps, Other(i32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextFontStretch {
    UltraCondensed, ExtraCondensed, Condensed, SemiCondensed, #[default] Normal,
    SemiExpanded, Expanded, ExtraExpanded, UltraExpanded, Other(i32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextFontGravity { #[default] South, East, North, West, Auto, Other(i32) }

macro_rules! font_enum_values {
    ($name:ident, $($variant:ident = $value:literal),+ $(,)?) => {
        impl $name {
            pub const fn from_raw(value: i32) -> Self {
                match value { $($value => Self::$variant,)+ other => Self::Other(other) }
            }
            pub const fn raw(self) -> i32 {
                match self { $(Self::$variant => $value,)+ Self::Other(value) => value }
            }
        }
    };
}

font_enum_values!(TextFontStyle, Normal = 0, Oblique = 1, Italic = 2);
font_enum_values!(TextFontVariant, Normal = 0, SmallCaps = 1, AllSmallCaps = 2, PetiteCaps = 3, AllPetiteCaps = 4, Unicase = 5, TitleCaps = 6);
font_enum_values!(TextFontStretch, UltraCondensed = 0, ExtraCondensed = 1, Condensed = 2, SemiCondensed = 3, Normal = 4, SemiExpanded = 5, Expanded = 6, ExtraExpanded = 7, UltraExpanded = 8);
font_enum_values!(TextFontGravity, South = 0, East = 1, North = 2, West = 3, Auto = 4);

impl TextFontVariant {
    pub const fn opentype_features(self) -> Option<&'static str> {
        match self {
            Self::Normal | Self::Other(_) => None,
            Self::SmallCaps => Some("smcp=1"),
            Self::AllSmallCaps => Some("smcp=1,c2sc=1"),
            Self::PetiteCaps => Some("pcap=1"),
            Self::AllPetiteCaps => Some("pcap=1,c2pc=1"),
            Self::Unicase => Some("unic=1"),
            Self::TitleCaps => Some("titl=1"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextUnderline { #[default] None, Single, Double, Low, Error, SingleLine, DoubleLine, ErrorLine }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextAttributeWrap { #[default] None, Character, Word, WordCharacter }

#[derive(Clone, Debug, PartialEq)]
pub struct TextFontDescription {
    pub family: Option<String>, pub style: TextFontStyle, pub variant: TextFontVariant, pub weight: i32,
    pub stretch: TextFontStretch, pub size: i32, pub absolute_size: bool, pub gravity: TextFontGravity,
    pub variations: Option<String>, pub features: Option<String>,
}

impl Default for TextFontDescription {
    fn default() -> Self {
        Self {
            family: None, style: TextFontStyle::Normal, variant: TextFontVariant::Normal,
            weight: FONT_WEIGHT_NORMAL, stretch: TextFontStretch::Normal, size: 0,
            absolute_size: false, gravity: TextFontGravity::South, variations: None, features: None,
        }
    }
}

impl TextFontDescription {
    pub(crate) fn same_font(&self, other: &Self) -> bool {
        let fam = match (&self.family, &other.family) {
            (None, None) => true,
            (Some(l), Some(r)) => l.eq_ignore_ascii_case(r),
            _ => false,
        };
        fam && self.style.raw() == other.style.raw()
            && self.variant.raw() == other.variant.raw()
            && self.weight == other.weight
            && self.stretch.raw() == other.stretch.raw()
            && self.size == other.size
            && self.absolute_size == other.absolute_size
            && self.gravity.raw() == other.gravity.raw()
            && self.variations == other.variations
            && self.features == other.features
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextFontDescriptionValue {
    pub description: TextFontDescription,
    fields: BTreeSet<TextAttributeKey>,
}

impl TextFontDescriptionValue {
    pub fn new(mut description: TextFontDescription, fields: &[TextAttributeKey]) -> Result<Self, ToolkitError> {
        if fields.iter().any(|f| !FONT_DESCRIPTION_FIELDS.contains(f)) { return Err(invalid_val()); }
        string(&description.family)?;
        string(&description.variations)?;
        string(&description.features)?;
        if description.size < 0 || description.weight < 0
            || description.style.raw() < 0 || description.variant.raw() < 0
            || description.stretch.raw() < 0 || description.gravity.raw() < 0
        {
            return Err(invalid_val());
        }
        description.style = TextFontStyle::from_raw(description.style.raw());
        description.variant = TextFontVariant::from_raw(description.variant.raw());
        description.stretch = TextFontStretch::from_raw(description.stretch.raw());
        description.gravity = TextFontGravity::from_raw(description.gravity.raw());
        let defaults = TextFontDescription::default();
        let mut fields: BTreeSet<_> = fields.iter().copied().collect();
        for (f, absent) in [
            (TextAttributeKey::Family, description.family.is_none()),
            (TextAttributeKey::FontVariations, description.variations.is_none()),
            (TextAttributeKey::FontDescriptionFeatures, description.features.is_none()),
        ] {
            if absent { fields.remove(&f); }
        }
        let unset = |f| !fields.contains(&f);
        if unset(TextAttributeKey::Family) { description.family = None; }
        if unset(TextAttributeKey::FontVariations) { description.variations = None; }
        if unset(TextAttributeKey::FontDescriptionFeatures) { description.features = None; }
        for k in [TextAttributeKey::Style, TextAttributeKey::Variant, TextAttributeKey::Weight, TextAttributeKey::Stretch, TextAttributeKey::FontGravity] {
            if unset(k) { assign_font_field(&mut description, k, font_field_raw(&defaults, k)); }
        }
        if unset(TextAttributeKey::Size) {
            description.size = defaults.size;
            description.absolute_size = defaults.absolute_size;
        }
        Ok(Self { description, fields })
    }

    pub(crate) fn from_description(description: TextFontDescription) -> Result<Self, ToolkitError> {
        Self::new(description, &FONT_DESCRIPTION_FIELDS)
    }

    pub fn fields(&self) -> impl Iterator<Item = TextAttributeKey> + '_ { self.fields.iter().copied() }
    pub(crate) fn is_set(&self, field: TextAttributeKey) -> bool { self.fields.contains(&field) }

    pub(crate) fn unset_fields(&mut self, fields: &[TextAttributeKey]) -> Result<(), ToolkitError> {
        if fields.iter().any(|f| !FONT_DESCRIPTION_FIELDS.contains(f)) { return Err(invalid_val()); }
        let remaining: Vec<_> = self.fields().filter(|f| !fields.contains(f)).collect();
        *self = Self::new(self.description.clone(), &remaining)?;
        Ok(())
    }

    pub fn merge(&mut self, other: &Self, replace_existing: bool) {
        for field in other.fields() {
            if replace_existing || !self.is_set(field) {
                copy_font_field(&mut self.description, &other.description, field);
                self.fields.insert(field);
            }
        }
    }

    pub fn from_string(text: &str) -> Result<Self, ToolkitError> {
        if text.contains('\0') { return Err(invalid_val()); }
        let mut description = TextFontDescription::default();
        let mut fields = BTreeSet::from([
            TextAttributeKey::Style, TextAttributeKey::Variant, TextAttributeKey::Weight, TextAttributeKey::Stretch,
        ]);
        let mut remaining = font_trim_end(text);
        for stop_at_comma in [false, true] {
            let Some((start, token)) = font_token(remaining, stop_at_comma) else { continue };
            if let Some(v) = token.strip_prefix('@').filter(|_| description.variations.is_none()) {
                description.variations = Some(v.to_owned());
                fields.insert(TextAttributeKey::FontVariations);
            } else if let Some(v) = token.strip_prefix('#').filter(|_| description.features.is_none()) {
                description.features = Some(v.to_owned());
                fields.insert(TextAttributeKey::FontDescriptionFeatures);
            } else {
                continue;
            }
            remaining = font_trim_end(&remaining[..start]);
        }
        if let Some((start, token)) = font_token(remaining, true) {
            if let Some((size, absolute)) = font_description_size(token) {
                description.size = size;
                description.absolute_size = absolute;
                fields.insert(TextAttributeKey::Size);
                remaining = font_trim_end(&remaining[..start]);
            }
        }
        while let Some((start, token)) = font_token(remaining, true) {
            if !apply_font_option(token, &mut description, &mut fields)? { break; }
            remaining = font_trim_end(&remaining[..start]);
        }
        let trimmed = font_trim_end(remaining);
        let family = trimmed.strip_suffix(',').unwrap_or(trimmed).trim_matches(ascii_space);
        if !family.is_empty() {
            description.family = Some(family.split(',').map(|p| p.trim_matches(ascii_space)).collect::<Vec<_>>().join(","));
            fields.insert(TextAttributeKey::Family);
        }
        Self::new(description, &fields.into_iter().collect::<Vec<_>>())
    }

    pub(crate) fn to_description_string(&self) -> String {
        let mut pieces = Vec::new();
        if let Some(family) = self.description.family.as_ref().filter(|f| self.is_set(TextAttributeKey::Family) && !f.is_empty()) {
            let ambiguous = font_token(family, true).is_some_and(|(_, token)| {
                let (mut probe, mut f) = (TextFontDescription::default(), BTreeSet::new());
                apply_font_option(token, &mut probe, &mut f).unwrap_or(false)
                    || (self.description.style == TextFontStyle::Normal
                        && self.description.variant == TextFontVariant::Normal
                        && self.description.weight == FONT_WEIGHT_NORMAL
                        && self.description.stretch == TextFontStretch::Normal
                        && !self.is_set(TextAttributeKey::FontGravity)
                        && !self.is_set(TextAttributeKey::Size)
                        && font_description_size(token).is_some())
            });
            pieces.push(if ambiguous { format!("{family},") } else { family.clone() });
        }
        for key in [TextAttributeKey::Weight, TextAttributeKey::Style, TextAttributeKey::Stretch, TextAttributeKey::Variant, TextAttributeKey::FontGravity] {
            if key == TextAttributeKey::FontGravity && !self.is_set(key) { continue; }
            let value = font_field_raw(&self.description, key);
            let (name, names) = font_field_names(key);
            if let Some(&(_, word)) = names.iter().find(|(k, _)| *k == value) {
                if !word.is_empty() { pieces.push(word.to_owned()); }
            } else {
                pieces.push(format!("{name}={value}"));
            }
        }
        if pieces.is_empty() { pieces.push("Normal".to_owned()); }
        if self.is_set(TextAttributeKey::Size) {
            pieces.push(format!("{}{}", font_size_string(self.description.size), if self.description.absolute_size { "px" } else { "" }));
        }
        for (key, prefix, suffix) in [
            (TextAttributeKey::FontVariations, '@', &self.description.variations),
            (TextAttributeKey::FontDescriptionFeatures, '#', &self.description.features),
        ] {
            if let Some(s) = suffix.as_ref().filter(|s| self.is_set(key) && !s.is_empty()) {
                pieces.push(format!("{prefix}{}", font_description_suffix(s, key)));
            }
        }
        pieces.join(" ")
    }
}

fn font_trim_end(text: &str) -> &str { text.trim_end_matches(ascii_space) }
fn ascii_space(c: char) -> bool { matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}') }

fn font_token(text: &str, stop_at_comma: bool) -> Option<(usize, &str)> {
    let text = font_trim_end(text);
    let start = text.bytes().rposition(|b| b.is_ascii_whitespace() || b == b'\x0b' || (stop_at_comma && b == b','))
        .map_or(0, |i| i + 1);
    (start < text.len()).then_some((start, &text[start..]))
}

fn font_description_size(token: &str) -> Option<(i32, bool)> {
    let (number, absolute) = token.strip_suffix("px").map_or((token, false), |v| (v, true));
    let value = font_setting_number(number, -i64::from(TEXT_FONT_SCALE.ilog2()) - 2, i64::from((MAX_FONT_DESCRIPTION_POINTS as u32).ilog2()))?;
    if !value.is_finite() || !(0.0..=MAX_FONT_DESCRIPTION_POINTS).contains(&value) { return None; }
    Some(((value * f64::from(TEXT_FONT_SCALE) + 0.5).floor() as i32, absolute))
}

fn font_setting_number(number: &str, minimum_exponent: i64, maximum_exponent: i64) -> Option<f64> {
    let (negative, magnitude) = number.strip_prefix('-').map_or_else(|| (false, number.strip_prefix('+').unwrap_or(number)), |n| (true, n));
    let Some(hex) = magnitude.strip_prefix("0x").or_else(|| magnitude.strip_prefix("0X")) else { return number.parse::<f64>().ok(); };
    let (digits, exponent) = if let Some(i) = hex.find(|c| matches!(c, 'p' | 'P')) {
        let exp = &hex[i + 1..];
        let unsigned = exp.strip_prefix('+').or_else(|| exp.strip_prefix('-')).unwrap_or(exp);
        if unsigned.is_empty() || !unsigned.bytes().all(|b| b.is_ascii_digit()) { return None; }
        (&hex[..i], exp.parse::<i64>().unwrap_or_else(|_| if exp.starts_with('-') { i64::MIN } else { i64::MAX }))
    } else { (hex, 0) };
    let frac = digits.find('.').map_or(0, |i| digits.len() - i - 1);
    if digits.is_empty() || digits.bytes().filter(|&b| b == b'.').count() > 1
        || !digits.bytes().all(|b| b == b'.' || b.is_ascii_hexdigit())
        || !digits.bytes().any(|b| b.is_ascii_hexdigit())
    { return None; }
    let mut nibbles = digits.bytes().filter(|&b| b != b'.').map(|b| char::from(b).to_digit(16).expect("hex digit"));
    let Some(first) = nibbles.by_ref().find(|&d| d != 0) else { return Some(if negative { -0.0 } else { 0.0 }); };
    let leading_bit = u32::BITS - first.leading_zeros() - 1;
    let mut bin_exp = exponent.saturating_add((nibbles.clone().count() as i64 - frac as i64) * 4 + i64::from(leading_bit));
    if bin_exp < minimum_exponent { return Some(if negative { -0.0 } else { 0.0 }); }
    if bin_exp > maximum_exponent { return Some(if negative { f64::NEG_INFINITY } else { f64::INFINITY }); }
    let mut bits = (0..=leading_bit).rev().map(|bit| (first >> bit) & 1)
        .chain(nibbles.flat_map(|d| (0..4u32).rev().map(move |bit| (d >> bit) & 1)));
    let mut sig = 0u64;
    for _ in 0..=52 { sig = (sig << 1) | u64::from(bits.next().unwrap_or(0)); }
    let guard = bits.next().unwrap_or(0) != 0;
    if guard && (bits.any(|b| b != 0) || sig & 1 != 0) { sig += 1; }
    if sig >> 53 != 0 { sig >>= 1; bin_exp += 1; }
    Some(f64::from_bits((u64::from(negative) << 63) | ((bin_exp + 1023) as u64) << 52 | (sig & ((1u64 << 52) - 1))))
}

pub(crate) fn font_size_string(size: i32) -> String {
    let value = f64::from(size) / f64::from(TEXT_FONT_SCALE);
    let eps = 0.5 / f64::from(TEXT_FONT_SCALE);
    let (lower, upper) = (value - eps, value + eps);
    if lower.floor() != upper.floor() { return value.round().to_string(); }
    let (lower, upper) = (format!("{lower:.8}"), format!("{upper:.8}"));
    let decimal = lower.find('.').expect("fixed decimal format");
    let diff = lower.bytes().zip(upper.bytes()).position(|(a, b)| a != b).unwrap_or(lower.len());
    format!("{value:.prec$}", prec = diff.saturating_sub(decimal))
}

fn font_name_matches(canonical: &str, word: &str) -> bool {
    let mut word = word.bytes().peekable();
    for b in canonical.bytes() {
        if b == b'-' && word.peek() != Some(&b) { continue; }
        if word.next().is_none_or(|o| !b.eq_ignore_ascii_case(&o)) { return false; }
    }
    word.next().is_none()
}

fn font_field_names(key: TextAttributeKey) -> (&'static str, &'static [(i32, &'static str)]) {
    match key {
        TextAttributeKey::Weight => ("weight", &[
            (400, ""), (100, "Thin"), (200, "Ultra-Light"), (200, "Extra-Light"), (300, "Light"),
            (350, "Semi-Light"), (350, "Demi-Light"), (380, "Book"), (400, "Regular"), (500, "Medium"),
            (600, "Semi-Bold"), (600, "Demi-Bold"), (700, "Bold"), (800, "Ultra-Bold"), (800, "Extra-Bold"),
            (900, "Heavy"), (900, "Black"), (1000, "Ultra-Heavy"), (1000, "Extra-Heavy"),
            (1000, "Ultra-Black"), (1000, "Extra-Black"),
        ]),
        TextAttributeKey::Style => ("style", const { &[
            (TextFontStyle::Normal.raw(), ""), (TextFontStyle::Normal.raw(), "Roman"),
            (TextFontStyle::Oblique.raw(), "Oblique"), (TextFontStyle::Italic.raw(), "Italic"),
        ] }),
        TextAttributeKey::Variant => ("variant", const { &[
            (TextFontVariant::Normal.raw(), ""), (TextFontVariant::SmallCaps.raw(), "Small-Caps"),
            (TextFontVariant::AllSmallCaps.raw(), "All-Small-Caps"), (TextFontVariant::PetiteCaps.raw(), "Petite-Caps"),
            (TextFontVariant::AllPetiteCaps.raw(), "All-Petite-Caps"), (TextFontVariant::Unicase.raw(), "Unicase"),
            (TextFontVariant::TitleCaps.raw(), "Title-Caps"),
        ] }),
        TextAttributeKey::Stretch => ("stretch", const { &[
            (TextFontStretch::Normal.raw(), ""), (TextFontStretch::UltraCondensed.raw(), "Ultra-Condensed"),
            (TextFontStretch::ExtraCondensed.raw(), "Extra-Condensed"), (TextFontStretch::Condensed.raw(), "Condensed"),
            (TextFontStretch::SemiCondensed.raw(), "Semi-Condensed"), (TextFontStretch::SemiExpanded.raw(), "Semi-Expanded"),
            (TextFontStretch::Expanded.raw(), "Expanded"), (TextFontStretch::ExtraExpanded.raw(), "Extra-Expanded"),
            (TextFontStretch::UltraExpanded.raw(), "Ultra-Expanded"),
        ] }),
        TextAttributeKey::FontGravity => ("gravity", const { &[
            (TextFontGravity::South.raw(), "Not-Rotated"), (TextFontGravity::South.raw(), "South"),
            (TextFontGravity::North.raw(), "Upside-Down"), (TextFontGravity::North.raw(), "North"),
            (TextFontGravity::East.raw(), "Rotated-Left"), (TextFontGravity::East.raw(), "East"),
            (TextFontGravity::West.raw(), "Rotated-Right"), (TextFontGravity::West.raw(), "West"),
        ] }),
        _ => unreachable!("font description enum field"),
    }
}

fn font_field_raw(font: &TextFontDescription, key: TextAttributeKey) -> i32 {
    match key {
        TextAttributeKey::Weight => font.weight,
        TextAttributeKey::Style => font.style.raw(),
        TextAttributeKey::Variant => font.variant.raw(),
        TextAttributeKey::Stretch => font.stretch.raw(),
        TextAttributeKey::FontGravity => font.gravity.raw(),
        _ => unreachable!("font description enum field"),
    }
}

fn font_field_value(key: TextAttributeKey, token: &str, bare_numeric: bool) -> Option<i32> {
    let (name, names) = font_field_names(key);
    let prefix = if bare_numeric { None } else { token.strip_prefix(name).and_then(|r| r.strip_prefix('=')) };
    let word = prefix.unwrap_or(token);
    if bare_numeric && font_name_matches("Normal", word) {
        return Some(font_field_raw(&TextFontDescription::default(), key));
    }
    if let Some(&(v, _)) = names.iter().find(|(_, k)| !k.is_empty() && font_name_matches(k, word)) {
        return Some(v);
    }
    (prefix.is_some() || bare_numeric)
        .then(|| word.trim_start_matches(ascii_space).parse::<i32>().ok().filter(|&v| v >= 0))
        .flatten()
}

fn apply_font_option(token: &str, font: &mut TextFontDescription, fields: &mut BTreeSet<TextAttributeKey>) -> Result<bool, ToolkitError> {
    if font_name_matches("Normal", token) { return Ok(true); }
    for key in [TextAttributeKey::Weight, TextAttributeKey::Style, TextAttributeKey::Stretch, TextAttributeKey::Variant, TextAttributeKey::FontGravity] {
        if let Some(value) = font_field_value(key, token, false) {
            assign_font_field(font, key, value);
            fields.insert(key);
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_font_field(target: &mut TextFontDescription, source: &TextFontDescription, key: TextAttributeKey) {
    match key {
        TextAttributeKey::Family => target.family = source.family.clone(),
        TextAttributeKey::Size => { target.size = source.size; target.absolute_size = source.absolute_size; }
        TextAttributeKey::FontVariations => target.variations = source.variations.clone(),
        TextAttributeKey::FontDescriptionFeatures => target.features = source.features.clone(),
        _ => assign_font_field(target, key, font_field_raw(source, key)),
    }
}

fn assign_font_field(font: &mut TextFontDescription, key: TextAttributeKey, value: i32) {
    match key {
        TextAttributeKey::Weight => font.weight = value,
        TextAttributeKey::Style => font.style = TextFontStyle::from_raw(value),
        TextAttributeKey::Variant => font.variant = TextFontVariant::from_raw(value),
        TextAttributeKey::Stretch => font.stretch = TextFontStretch::from_raw(value),
        TextAttributeKey::FontGravity => font.gravity = TextFontGravity::from_raw(value),
        _ => unreachable!("font description enum field"),
    }
}

fn font_description_suffix(text: &str, key: TextAttributeKey) -> String {
    if !text.contains(' ') { return text.to_owned(); }
    let mut result = String::new();
    for (index, item) in text.split(',').enumerate() {
        let word = if key == TextAttributeKey::FontVariations {
            font_variation(item).map(|(tag, v)| format!("{}={}", String::from_utf8_lossy(&tag).trim_end_matches(' '), font_variation_string(v)))
        } else {
            font_feature_setting(item).map(|f| {
                let tag = String::from_utf8_lossy(&f.tag).trim_end_matches(' ').to_owned();
                let mut w = if f.value == 0 { format!("-{tag}") } else { tag };
                if f.start != harfrust::Feature::GLOBAL_START || f.end != harfrust::Feature::GLOBAL_END {
                    w.push('[');
                    if f.start != harfrust::Feature::GLOBAL_START { w.push_str(&f.start.to_string()); }
                    if f.end != f.start.wrapping_add(1) {
                        w.push(':');
                        if f.end != harfrust::Feature::GLOBAL_END { w.push_str(&f.end.to_string()); }
                    }
                    w.push(']');
                }
                if f.value > 1 { w.push_str(&format!("={}", f.value)); }
                w
            })
        };
        if let Some(word) = word {
            if index > 0 { result.push(','); }
            result.push_str(&word);
        }
    }
    result
}

fn font_variation(item: &str) -> Option<([u8; 4], f32)> {
    let mut parser = AttributeFeatureParser { input: item.as_bytes(), position: 0 };
    let tag = parser.tag()?;
    parser.consume(b'=');
    let number = item.get(parser.position..)?.trim_matches(ascii_space);
    Some((tag, font_setting_number(number, i64::from(f32::MIN_EXP) - i64::from(f32::MANTISSA_DIGITS) - 2, i64::from(f32::MAX_EXP))? as f32))
}

fn font_variation_string(value: f32) -> String {
    if value.is_nan() { return if value.is_sign_negative() { "-nan" } else { "nan" }.to_owned(); }
    if value.is_infinite() { return if value.is_sign_negative() { "-inf" } else { "inf" }.to_owned(); }
    let scientific = format!("{value:.5e}");
    let (mantissa, exp) = scientific.split_once('e').expect("scientific format");
    let exp = exp.parse::<i32>().expect("scientific exponent");
    if !(-4..6).contains(&exp) {
        return format!("{}e{}{:02}", mantissa.trim_end_matches('0').trim_end_matches('.'), if exp < 0 { "-" } else { "+" }, exp.unsigned_abs());
    }
    let fixed = format!("{value:.prec$}", prec = (5 - exp).max(0) as usize);
    if fixed.contains('.') { fixed.trim_end_matches('0').trim_end_matches('.').to_owned() } else { fixed }
}

pub(crate) fn parse_font_property(name: &str, value: &str) -> Result<TextTagValue, ToolkitError> {
    let key = match name {
        "style" => TextAttributeKey::Style,
        "variant" => TextAttributeKey::Variant,
        "weight" => TextAttributeKey::Weight,
        "stretch" => TextAttributeKey::Stretch,
        _ => return Err(unknown_prop(name)),
    };
    let raw = font_field_value(key, value, true).ok_or_else(invalid_val)?;
    let mut font = TextFontDescription::default();
    assign_font_field(&mut font, key, raw);
    Ok(match key {
        TextAttributeKey::Style => TextTagValue::Style(font.style),
        TextAttributeKey::Variant => TextTagValue::Variant(font.variant),
        TextAttributeKey::Weight => TextTagValue::I32(font.weight),
        TextAttributeKey::Stretch => TextTagValue::Stretch(font.stretch),
        _ => unreachable!(),
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum TextTabAlignment { #[default] Left, #[allow(dead_code)] Right, #[allow(dead_code)] Center, Decimal }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TextTabDetail { pub(crate) alignment: TextTabAlignment, pub(crate) decimal: Option<char> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextTabArray { pub positions_in_pixels: bool, pub positions: Vec<i32>, details: Vec<TextTabDetail> }

impl TextTabArray {
    pub(crate) fn pixels(positions: Vec<i32>) -> Self { Self { positions_in_pixels: true, positions, details: Vec::new() } }
    pub(crate) fn detail(&self, index: usize) -> TextTabDetail { self.details.get(index).copied().unwrap_or_default() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextAttributesValues {
    pub foreground: Option<ProfiledColor>, pub foreground_gdk: GdkColor,
    pub background: Option<ProfiledColor>, pub background_gdk: GdkColor,
    pub paragraph_background: Option<ProfiledColor>, pub underline_color: Option<ProfiledColor>,
    pub strikethrough_color: Option<ProfiledColor>, pub draw_background: bool,
    pub font: Option<TextFontDescription>, pub font_scale: f64,
    pub justification: TextJustification, pub direction: TextDirection,
    pub left_margin: i32, pub right_margin: i32, pub indent: i32, pub rise: i32,
    pub pixels_above_lines: i32, pub pixels_below_lines: i32, pub pixels_inside_wrap: i32,
    pub tabs: Option<TextTabArray>, pub wrap_mode: TextAttributeWrap, pub underline: TextUnderline,
    pub strikethrough: bool, pub invisible: bool, pub editable: bool, pub background_full_height: bool,
    pub language: Option<String>, pub fallback: bool, pub letter_spacing: i32,
    pub letter_spacing_active: bool, pub font_features: Option<String>,
}

impl Default for TextAttributesValues {
    fn default() -> Self {
        Self {
            foreground: None, foreground_gdk: GdkColor::default(), background: None, background_gdk: GdkColor::default(),
            paragraph_background: None, underline_color: None, strikethrough_color: None, draw_background: false,
            font: None, font_scale: 1.0, justification: TextJustification::Left, direction: TextDirection::None,
            left_margin: 0, right_margin: 0, indent: 0, rise: 0, pixels_above_lines: 0, pixels_below_lines: 0,
            pixels_inside_wrap: 0, tabs: None, wrap_mode: TextAttributeWrap::None, underline: TextUnderline::None,
            strikethrough: false, invisible: false, editable: true, background_full_height: false,
            language: None, fallback: true, letter_spacing: 0, letter_spacing_active: false, font_features: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TextAttributes(Rc<RefCell<TextAttributesValues>>);

impl Default for TextAttributes {
    fn default() -> Self { Self::new() }
}

impl TextAttributes {
    pub fn new() -> Self {
        let defaults = crate::text_boundaries::TextWordDefaults::default();
        let lang = defaults.language().unwrap_or(crate::text_boundaries::DEFAULT_TEXT_LANGUAGE);
        Self::from_values(TextAttributesValues { language: Some(lang.to_owned()), ..Default::default() })
    }

    pub fn new_with_defaults(defaults: &crate::text_boundaries::TextWordDefaults) -> Result<Self, ToolkitError> {
        Ok(Self::from_values(TextAttributesValues { language: Some(defaults.language()?.to_owned()), ..Default::default() }))
    }

    pub fn from_values(values: TextAttributesValues) -> Self { Self(Rc::new(RefCell::new(values))) }
    pub fn values(&self) -> TextAttributesValues { self.0.borrow().clone() }
    pub(crate) fn replace_values(&self, values: TextAttributesValues) { self.0.replace(values); }
    pub fn copy(&self) -> Self { Self::from_values(self.values()) }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum TextAttributeKey {
    Foreground, Background, ParagraphBackground, UnderlineColor, StrikethroughColor,
    Family, Style, Variant, Weight, Stretch, Size, FontGravity, FontVariations, FontDescriptionFeatures,
    Scale, Justification, LeftMargin, RightMargin, Indent, Rise, PixelsAboveLines, PixelsBelowLines,
    PixelsInsideWrap, Tabs, WrapMode, Underline, Strikethrough, Invisible, Editable,
    BackgroundFullHeight, Language, Fallback, LetterSpacing, FontFeatures,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextTagValue {
    Bool(bool), I32(i32), F64(f64), Text(Option<String>), Rgba(Option<GdkRgba>), Color(Option<GdkColor>),
    Font(Option<TextFontDescription>), FontDescription(Option<TextFontDescriptionValue>), Tabs(Option<TextTabArray>),
    Direction(TextDirection), Justification(TextJustification), Style(TextFontStyle), Variant(TextFontVariant),
    Stretch(TextFontStretch), Underline(TextUnderline), Wrap(TextAttributeWrap),
}

#[derive(Clone, Debug, Default)]
pub struct TextTagStyle {
    pub values: TextAttributesValues,
    pub accumulative_margin: bool,
    set: BTreeSet<TextAttributeKey>,
    rgba: BTreeMap<TextAttributeKey, GdkRgba>,
}

impl PartialEq for TextTagStyle {
    fn eq(&self, other: &Self) -> bool {
        let bits = |v: &GdkRgba| [v.red.to_bits(), v.green.to_bits(), v.blue.to_bits(), v.alpha.to_bits()];
        self.values == other.values && self.accumulative_margin == other.accumulative_margin
            && self.set == other.set && self.rgba.len() == other.rgba.len()
            && self.rgba.iter().all(|(k, v)| other.rgba.get(k).is_some_and(|o| bits(v) == bits(o)))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TextColorStorage { Tag, Markup }

const PROPERTY_KEYS: [(&str, TextAttributeKey); 31] = [
    ("foreground", TextAttributeKey::Foreground), ("background", TextAttributeKey::Background),
    ("paragraph-background", TextAttributeKey::ParagraphBackground), ("underline-rgba", TextAttributeKey::UnderlineColor),
    ("strikethrough-rgba", TextAttributeKey::StrikethroughColor), ("family", TextAttributeKey::Family),
    ("style", TextAttributeKey::Style), ("variant", TextAttributeKey::Variant),
    ("weight", TextAttributeKey::Weight), ("stretch", TextAttributeKey::Stretch),
    ("size", TextAttributeKey::Size), ("scale", TextAttributeKey::Scale),
    ("justification", TextAttributeKey::Justification), ("left-margin", TextAttributeKey::LeftMargin),
    ("right-margin", TextAttributeKey::RightMargin), ("indent", TextAttributeKey::Indent),
    ("rise", TextAttributeKey::Rise), ("pixels-above-lines", TextAttributeKey::PixelsAboveLines),
    ("pixels-below-lines", TextAttributeKey::PixelsBelowLines), ("pixels-inside-wrap", TextAttributeKey::PixelsInsideWrap),
    ("tabs", TextAttributeKey::Tabs), ("wrap-mode", TextAttributeKey::WrapMode),
    ("underline", TextAttributeKey::Underline), ("strikethrough", TextAttributeKey::Strikethrough),
    ("invisible", TextAttributeKey::Invisible), ("editable", TextAttributeKey::Editable),
    ("background-full-height", TextAttributeKey::BackgroundFullHeight), ("language", TextAttributeKey::Language),
    ("fallback", TextAttributeKey::Fallback), ("letter-spacing", TextAttributeKey::LetterSpacing),
    ("font-features", TextAttributeKey::FontFeatures),
];

fn key(name: &str) -> Option<TextAttributeKey> { PROPERTY_KEYS.iter().find(|(n, _)| *n == name).map(|&(_, k)| k) }
fn property_name(k: TextAttributeKey) -> &'static str { PROPERTY_KEYS.iter().find(|(_, known)| *known == k).map_or("", |&(n, _)| n) }

fn color_key(name: &str, value: &TextTagValue) -> Option<TextAttributeKey> {
    let (base, typed) = match (name.strip_suffix("-rgba"), name.strip_suffix("-gdk")) {
        (Some(b), _) => (b, matches!(value, TextTagValue::Rgba(_))),
        (_, Some(b)) => (b, matches!(value, TextTagValue::Color(_))),
        _ => (name, matches!(value, TextTagValue::Text(_))),
    };
    let k = match (base, name) {
        (_, "underline-rgba") => TextAttributeKey::UnderlineColor,
        (_, "strikethrough-rgba") => TextAttributeKey::StrikethroughColor,
        ("foreground", _) => TextAttributeKey::Foreground,
        ("background", _) => TextAttributeKey::Background,
        ("paragraph-background", _) => TextAttributeKey::ParagraphBackground,
        _ => return None,
    };
    typed.then_some(k)
}

fn color(value: &TextTagValue) -> Result<Option<GdkRgba>, ToolkitError> {
    match value {
        TextTagValue::Rgba(v) => Ok(*v),
        TextTagValue::Color(v) => Ok(v.map(|c| {
            let s = f64::from(u16::MAX);
            GdkRgba::new(f64::from(c.red) / s, f64::from(c.green) / s, f64::from(c.blue) / s, 1.0)
        })),
        TextTagValue::Text(v) => v.as_deref().map(GdkRgba::parse).transpose().map_err(|_| invalid_val()),
        _ => Err(invalid_val()),
    }
}

fn paint_color(v: GdkRgba) -> Result<ProfiledColor, ToolkitError> {
    if [v.red, v.green, v.blue, v.alpha].iter().any(|c| c.is_nan()) {
        return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "NaN text paint color"));
    }
    GdkRgba::new(v.red.clamp(0.0, 1.0), v.green.clamp(0.0, 1.0), v.blue.clamp(0.0, 1.0), v.alpha.clamp(0.0, 1.0))
        .to_profiled(RgbProfile::Srgb)
        .map_err(|_| invalid_val())
}

fn rgba_old_color(v: GdkRgba) -> Result<GdkColor, ToolkitError> {
    if [v.red, v.green, v.blue].iter().any(|c| c.is_nan()) {
        return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "NaN legacy text color projection"));
    }
    let s = f64::from(u16::MAX);
    Ok(GdkColor {
        pixel: 0,
        red: (v.red.clamp(0.0, 1.0) * s) as u16,
        green: (v.green.clamp(0.0, 1.0) * s) as u16,
        blue: (v.blue.clamp(0.0, 1.0) * s) as u16,
    })
}

fn opaque_decoration_black() -> ProfiledColor {
    ProfiledColor::from_pixel(crate::surface::RgbaPixel { red: 0, green: 0, blue: 0, alpha: u8::MAX }, RgbProfile::Srgb)
}

fn decoration_rgba(v: GdkRgba) -> Result<GdkRgba, ToolkitError> {
    let ch = |c: f64| {
        let scale = f64::from(crate::surface::MAX_COLOR_CHANNEL);
        let i = (c * scale).trunc();
        if !i.is_finite() || !(0.0..=scale).contains(&i) {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "undefined text decoration byte projection"));
        }
        Ok(f64::from(i as u8) / scale)
    };
    Ok(GdkRgba::new(ch(v.red)?, ch(v.green)?, ch(v.blue)?, 1.0))
}

fn rgba(value: Option<ProfiledColor>) -> Option<GdkRgba> {
    value.map(|v| { let [r, g, b] = v.channels(); GdkRgba::new(r, g, b, v.alpha()) })
}

fn old_color(value: Option<ProfiledColor>) -> GdkColor {
    rgba_old_color(rgba(value).unwrap_or_default()).unwrap_or_default()
}

fn string(value: &Option<String>) -> Result<(), ToolkitError> {
    if value.as_ref().is_some_and(|v| v.contains('\0')) { return Err(invalid_val()); }
    Ok(())
}

pub(crate) fn canonical_language(value: &str) -> Result<String, ToolkitError> {
    canonical_language_bytes(value.as_bytes())
}

pub(crate) fn canonical_language_bytes(value: &[u8]) -> Result<String, ToolkitError> {
    if value.contains(&0) { return Err(invalid_val()); }
    let mut out = String::with_capacity(value.len());
    for &b in value {
        let b = match b {
            b'A'..=b'Z' => b.to_ascii_lowercase(),
            b'a'..=b'z' | b'0'..=b'9' | b'-' => b,
            b'_' | b'@' => b'-',
            _ => break,
        };
        out.push(char::from(b));
    }
    Ok(out)
}

impl TextTagStyle {
    pub(crate) fn overwrite_markup_attributes(&mut self, source: &Self) -> Result<(), ToolkitError> {
        use TextAttributeKey as K;
        for field in source.fields() {
            if matches!(field, K::Foreground | K::Background | K::UnderlineColor | K::StrikethroughColor) {
                self.assign_color(field, &TextTagValue::Rgba(source.raw_rgba(field)), TextColorStorage::Markup)?;
                continue;
            }
            if !matches!(
                field,
                K::Family | K::Style | K::Variant | K::Weight | K::Stretch | K::Size | K::Scale
                    | K::Underline | K::Strikethrough | K::Rise | K::Fallback | K::Language
                    | K::LetterSpacing | K::FontFeatures
            ) {
                return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "non-markup attribute overlay"));
            }
            let name = property_name(field);
            self.set_property(name, source.get_property(name)?)?;
        }
        Ok(())
    }

    pub(crate) fn ignore_markup_attribute(&mut self, field: TextAttributeKey) -> Result<(), ToolkitError> {
        let (name, value) = match field {
            TextAttributeKey::Style => ("style", TextTagValue::Style(TextFontStyle::default())),
            TextAttributeKey::Variant => ("variant", TextTagValue::Variant(TextFontVariant::default())),
            TextAttributeKey::Stretch => ("stretch", TextTagValue::Stretch(TextFontStretch::default())),
            TextAttributeKey::Underline => ("underline", TextTagValue::Underline(TextUnderline::None)),
            TextAttributeKey::Scale => ("scale", TextTagValue::F64(1.0)),
            _ => return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "invalid markup property kind")),
        };
        self.set_property(name, value)?;
        self.set_enabled(field, false);
        if !FONT_DESCRIPTION_FIELDS.iter().any(|&f| self.is_set(f)) { self.values.font = None; }
        Ok(())
    }

    pub(crate) fn adapt_markup_appearance(&mut self) -> Result<(), ToolkitError> {
        for key in [TextAttributeKey::Foreground, TextAttributeKey::Background] {
            if let Some(v) = self.rgba.get_mut(&key) { v.alpha = 1.0; }
            let slot = if key == TextAttributeKey::Foreground { &mut self.values.foreground } else { &mut self.values.background };
            if let Some(&raw) = self.rgba.get(&key) {
                *slot = paint_color(raw).ok();
            } else if let Some(c) = *slot {
                *slot = Some(ProfiledColor::new(c.channels(), 1.0, c.profile()).map_err(|_| invalid_val())?);
            }
        }
        for key in [TextAttributeKey::UnderlineColor, TextAttributeKey::StrikethroughColor] {
            if self.is_set(key) {
                let value = self.raw_rgba(key);
                self.assign_color(key, &TextTagValue::Rgba(value), TextColorStorage::Tag)?;
            }
        }
        Ok(())
    }

    pub(crate) fn set_markup_rgba(&mut self, name: &str, value: Option<GdkRgba>) -> Result<(), ToolkitError> {
        let key = match name {
            "foreground-rgba" => TextAttributeKey::Foreground,
            "background-rgba" => TextAttributeKey::Background,
            "underline-rgba" => TextAttributeKey::UnderlineColor,
            "strikethrough-rgba" => TextAttributeKey::StrikethroughColor,
            _ => return Err(unknown_prop(name)),
        };
        self.assign_color(key, &TextTagValue::Rgba(value), TextColorStorage::Markup)
    }

    pub fn fields(&self) -> impl Iterator<Item = TextAttributeKey> + '_ { self.set.iter().copied() }

    pub(crate) fn font_description_value(&self) -> TextFontDescriptionValue {
        TextFontDescriptionValue {
            description: self.values.font.clone().unwrap_or_default(),
            fields: FONT_DESCRIPTION_FIELDS.into_iter().filter(|&f| self.is_set(f)).collect(),
        }
    }

    pub(crate) fn set_font_description_value(&mut self, description: Option<&TextFontDescriptionValue>) -> Result<(), ToolkitError> {
        let value = description.map(|v| TextFontDescriptionValue::new(v.description.clone(), &v.fields().collect::<Vec<_>>())).transpose()?;
        self.values.font = value.as_ref().map(|v| v.description.clone());
        for key in FONT_DESCRIPTION_FIELDS {
            self.set_enabled(key, value.as_ref().is_some_and(|v| v.is_set(key)));
        }
        Ok(())
    }

    pub(crate) fn is_set(&self, key: TextAttributeKey) -> bool { self.set.contains(&key) }
    pub fn is_empty(&self) -> bool { self.set.is_empty() && self.values.direction == TextDirection::None }

    pub fn set_enabled(&mut self, key: TextAttributeKey, enabled: bool) {
        if enabled { self.set.insert(key); } else { self.set.remove(&key); }
        match key {
            TextAttributeKey::UnderlineColor => {
                if enabled && self.values.underline_color.is_none() { self.values.underline_color = Some(opaque_decoration_black()); }
                self.decoration_pixel(key);
            }
            TextAttributeKey::StrikethroughColor => {
                if enabled && self.values.strikethrough_color.is_none() { self.values.strikethrough_color = Some(opaque_decoration_black()); }
                self.decoration_pixel(key);
            }
            _ => {}
        }
    }

    fn raw_rgba(&self, key: TextAttributeKey) -> Option<GdkRgba> {
        self.rgba.get(&key).copied().or_else(|| rgba(match key {
            TextAttributeKey::Foreground => self.values.foreground,
            TextAttributeKey::Background => self.values.background,
            TextAttributeKey::ParagraphBackground => self.values.paragraph_background,
            TextAttributeKey::UnderlineColor => self.values.underline_color,
            TextAttributeKey::StrikethroughColor => self.values.strikethrough_color,
            _ => None,
        }))
    }

    fn legacy_rgba(&self, key: TextAttributeKey) -> Result<Option<GdkColor>, ToolkitError> {
        let pixel = match key {
            TextAttributeKey::Foreground => self.values.foreground_gdk.pixel,
            TextAttributeKey::Background => self.values.background_gdk.pixel,
            _ => 0,
        };
        self.raw_rgba(key).map(|v| { let mut c = rgba_old_color(v)?; c.pixel = pixel; Ok(c) }).transpose()
    }

    fn decoration_pixel(&mut self, key: TextAttributeKey) {
        let v = self.raw_rgba(key).unwrap_or(GdkRgba::new(0.0, 0.0, 0.0, 1.0));
        let s = f64::from(crate::surface::MAX_COLOR_CHANNEL);
        let pixel = u32::from_ne_bytes([(v.red * s).round() as u8, (v.green * s).round() as u8, (v.blue * s).round() as u8, u8::from(self.is_set(key))]);
        match key {
            TextAttributeKey::UnderlineColor => self.values.background_gdk.pixel = pixel,
            TextAttributeKey::StrikethroughColor => self.values.foreground_gdk.pixel = pixel,
            _ => {}
        }
    }

    fn set_primary_color(&mut self, key: TextAttributeKey, paint: Option<ProfiledColor>, legacy: Option<GdkColor>) {
        let (slot, gdk) = if key == TextAttributeKey::Foreground {
            (&mut self.values.foreground, &mut self.values.foreground_gdk)
        } else {
            (&mut self.values.background, &mut self.values.background_gdk)
        };
        *slot = paint;
        if let Some(mut c) = legacy { c.pixel = gdk.pixel; *gdk = c; }
    }

    fn assign_color(&mut self, key: TextAttributeKey, value: &TextTagValue, storage: TextColorStorage) -> Result<(), ToolkitError> {
        let mut value = color(value)?;
        if matches!(key, TextAttributeKey::UnderlineColor | TextAttributeKey::StrikethroughColor) && storage == TextColorStorage::Tag {
            value = value.map(decoration_rgba).transpose()?;
        }
        let paint = value.and_then(|v| paint_color(v).ok());
        if let Some(v) = value { self.rgba.insert(key, v); } else { self.rgba.remove(&key); }
        self.set_enabled(key, value.is_some());
        match key {
            TextAttributeKey::Foreground | TextAttributeKey::Background => {
                self.set_primary_color(key, paint, value.and_then(|v| rgba_old_color(v).ok()));
            }
            TextAttributeKey::ParagraphBackground => self.values.paragraph_background = paint,
            TextAttributeKey::UnderlineColor => {
                self.values.underline_color = Some(paint.unwrap_or_else(opaque_decoration_black));
                if storage == TextColorStorage::Tag { self.decoration_pixel(key); }
            }
            TextAttributeKey::StrikethroughColor => {
                self.values.strikethrough_color = Some(paint.unwrap_or_else(opaque_decoration_black));
                if storage == TextColorStorage::Tag { self.decoration_pixel(key); }
            }
            _ => return Err(invalid_val()),
        }
        Ok(())
    }
}

macro_rules! direct_attr_get {
    ($name:expr, $v:expr; $($prop:literal => $var:ident($field:ident)),+ $(,)?) => {
        match $name { $($prop => Some(TextTagValue::$var($v.$field.clone())),)+ _ => None }
    };
}
macro_rules! direct_attr_set {
    ($name:expr, $val:expr, $v:expr; $($prop:literal => $var:ident($field:ident) $(if $guard:expr)?),+ $(,)?) => {
        match ($name, $val) { $(($prop, TextTagValue::$var(val)) $(if $guard(&val))? => { $v.$field = val; Ok(true) },)+ (_, val) => Err(val) }
    };
}
macro_rules! direct_attr_resolve {
    ($key:expr, $out:expr, $v:expr; $($k:ident => $field:ident),+ $(,)?) => {
        match $key { $(TextAttributeKey::$k => { $out.$field = $v.$field.clone(); true },)+ _ => false }
    };
}

impl TextTagStyle {
    pub fn get_property(&self, name: &str) -> Result<TextTagValue, ToolkitError> {
        if let Some(base) = name.strip_suffix("-set") {
            return key(base).map(|k| TextTagValue::Bool(self.is_set(k))).ok_or_else(|| unknown_prop(base));
        }
        let v = &self.values;
        if let Some(val) = direct_attr_get!(name, v;
            "scale" => F64(font_scale), "justification" => Justification(justification), "direction" => Direction(direction),
            "left-margin" => I32(left_margin), "right-margin" => I32(right_margin), "indent" => I32(indent), "rise" => I32(rise),
            "pixels-above-lines" => I32(pixels_above_lines), "pixels-below-lines" => I32(pixels_below_lines),
            "pixels-inside-wrap" => I32(pixels_inside_wrap), "tabs" => Tabs(tabs), "wrap-mode" => Wrap(wrap_mode),
            "underline" => Underline(underline), "strikethrough" => Bool(strikethrough), "invisible" => Bool(invisible),
            "editable" => Bool(editable), "background-full-height" => Bool(background_full_height), "language" => Text(language),
            "fallback" => Bool(fallback), "letter-spacing" => I32(letter_spacing), "font-features" => Text(font_features),
        ) { return Ok(val); }
        let font = v.font.clone().unwrap_or_default();
        let black = GdkRgba::new(0.0, 0.0, 0.0, 1.0);
        Ok(match name {
            "foreground" | "background" | "paragraph-background" => {
                return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidProperty, "text attribute: write only property"));
            }
            "foreground-rgba" => TextTagValue::Rgba(self.raw_rgba(TextAttributeKey::Foreground)),
            "background-rgba" => TextTagValue::Rgba(self.raw_rgba(TextAttributeKey::Background)),
            "paragraph-background-rgba" => TextTagValue::Rgba(self.raw_rgba(TextAttributeKey::ParagraphBackground)),
            "foreground-gdk" => TextTagValue::Color(Some(self.legacy_rgba(TextAttributeKey::Foreground)?.unwrap_or(v.foreground_gdk))),
            "background-gdk" => TextTagValue::Color(Some(self.legacy_rgba(TextAttributeKey::Background)?.unwrap_or(v.background_gdk))),
            "paragraph-background-gdk" => TextTagValue::Color(self.legacy_rgba(TextAttributeKey::ParagraphBackground)?),
            "underline-rgba" => TextTagValue::Rgba(self.is_set(TextAttributeKey::UnderlineColor).then(|| self.raw_rgba(TextAttributeKey::UnderlineColor).unwrap_or(black))),
            "strikethrough-rgba" => TextTagValue::Rgba(self.is_set(TextAttributeKey::StrikethroughColor).then(|| self.raw_rgba(TextAttributeKey::StrikethroughColor).unwrap_or(black))),
            "font" => TextTagValue::Text(Some(self.font_description_value().to_description_string())),
            "font-desc" => TextTagValue::FontDescription(Some(self.font_description_value())),
            "family" => TextTagValue::Text(font.family),
            "style" => TextTagValue::Style(font.style),
            "variant" => TextTagValue::Variant(font.variant),
            "weight" => TextTagValue::I32(font.weight),
            "stretch" => TextTagValue::Stretch(font.stretch),
            "size" => TextTagValue::I32(font.size),
            "size-points" => TextTagValue::F64(f64::from(font.size) / f64::from(TEXT_FONT_SCALE)),
            "accumulative-margin" => TextTagValue::Bool(self.accumulative_margin),
            _ => return Err(unknown_prop(name)),
        })
    }

    pub fn set_property(&mut self, name: &str, value: TextTagValue) -> Result<(), ToolkitError> {
        if let Some(k) = color_key(name, &value) { return self.assign_color(k, &value, TextColorStorage::Tag); }
        if let Some(base) = name.strip_suffix("-set") {
            let TextTagValue::Bool(enabled) = value else { return Err(invalid_val()); };
            let k = key(base).ok_or_else(|| unknown_prop(name))?;
            if matches!(k, TextAttributeKey::Family | TextAttributeKey::Style | TextAttributeKey::Variant | TextAttributeKey::Weight | TextAttributeKey::Stretch | TextAttributeKey::Size) {
                let font = self.values.font.get_or_insert_with(Default::default);
                match (k, enabled) {
                    (_, false) => copy_font_field(font, &TextFontDescription::default(), k),
                    (TextAttributeKey::Family, true) if font.family.is_none() => font.family = Some("sans".to_owned()),
                    (TextAttributeKey::Size, true) => { if font.size <= 0 { font.size = 10 * TEXT_FONT_SCALE; } font.absolute_size = false; }
                    _ => {}
                }
            }
            self.set_enabled(k, enabled);
            return Ok(());
        }
        let nonneg_i32 = |v: &i32| *v >= 0;
        let nonneg_f64 = |v: &f64| v.is_finite() && *v >= 0.0;
        let value = match direct_attr_set!(name, value, self.values;
            "scale" => F64(font_scale) if nonneg_f64, "justification" => Justification(justification),
            "left-margin" => I32(left_margin) if nonneg_i32, "right-margin" => I32(right_margin) if nonneg_i32,
            "indent" => I32(indent), "rise" => I32(rise),
            "pixels-above-lines" => I32(pixels_above_lines) if nonneg_i32, "pixels-below-lines" => I32(pixels_below_lines) if nonneg_i32,
            "pixels-inside-wrap" => I32(pixels_inside_wrap) if nonneg_i32, "tabs" => Tabs(tabs), "wrap-mode" => Wrap(wrap_mode),
            "underline" => Underline(underline), "strikethrough" => Bool(strikethrough), "invisible" => Bool(invisible),
            "editable" => Bool(editable), "background-full-height" => Bool(background_full_height),
            "fallback" => Bool(fallback), "letter-spacing" => I32(letter_spacing) if nonneg_i32,
        ) {
            Ok(true) => { if let Some(k) = key(name) { self.set.insert(k); } return Ok(()); }
            Err(v) => v,
            _ => unreachable!(),
        };
        match (name, value) {
            ("family", TextTagValue::Text(v)) => {
                string(&v)?;
                self.values.font.get_or_insert_with(Default::default).family = v.clone();
                self.set_enabled(TextAttributeKey::Family, v.is_some());
                return Ok(());
            }
            ("style", TextTagValue::Style(v)) if (0..=2).contains(&v.raw()) => self.values.font.get_or_insert_with(Default::default).style = TextFontStyle::from_raw(v.raw()),
            ("variant", TextTagValue::Variant(v)) if (0..=6).contains(&v.raw()) => self.values.font.get_or_insert_with(Default::default).variant = TextFontVariant::from_raw(v.raw()),
            ("weight", TextTagValue::I32(v)) if v >= 0 => self.values.font.get_or_insert_with(Default::default).weight = v,
            ("stretch", TextTagValue::Stretch(v)) if (0..=8).contains(&v.raw()) => self.values.font.get_or_insert_with(Default::default).stretch = TextFontStretch::from_raw(v.raw()),
            ("size", TextTagValue::I32(v)) if v >= 0 => { let f = self.values.font.get_or_insert_with(Default::default); f.size = v; f.absolute_size = false; }
            ("size-points", TextTagValue::F64(v)) if v.is_finite() && v >= 0.0 && v <= f64::from(i32::MAX) / f64::from(TEXT_FONT_SCALE) => {
                let f = self.values.font.get_or_insert_with(Default::default);
                f.size = (v * f64::from(TEXT_FONT_SCALE)) as i32; f.absolute_size = false;
                self.set.insert(TextAttributeKey::Size);
                return Ok(());
            }
            ("font", TextTagValue::Text(v)) => return self.set_font_description_value(v.as_deref().map(TextFontDescriptionValue::from_string).transpose()?.as_ref()),
            ("font-desc", TextTagValue::FontDescription(v)) => return self.set_font_description_value(v.as_ref()),
            ("font-desc", TextTagValue::Font(v)) => return self.set_font_description_value(v.map(TextFontDescriptionValue::from_description).transpose()?.as_ref()),
            ("direction", TextTagValue::Direction(v)) => { self.values.direction = v; return Ok(()); }
            ("accumulative-margin", TextTagValue::Bool(v)) => { self.accumulative_margin = v; return Ok(()); }
            ("language", TextTagValue::Text(v)) => self.values.language = v.as_deref().map(canonical_language).transpose()?,
            ("font-features", TextTagValue::Text(v)) => { string(&v)?; self.values.font_features = v; }
            _ => return Err(invalid_val()),
        }
        if let Some(k) = key(name) { self.set.insert(k); }
        Ok(())
    }

    pub(crate) fn apply_legacy_changed(&mut self, before: crate::text_tag::TextTagProperties, next: crate::text_tag::TextTagProperties) {
        use TextAttributeKey as K;
        for (k, old, val) in [(K::Editable, before.editable, next.editable), (K::Invisible, before.invisible, next.invisible), (K::Strikethrough, before.strikethrough, next.strikethrough)] {
            if old != val {
                self.set_enabled(k, val.is_some());
                if let Some(v) = val {
                    match k { K::Editable => self.values.editable = v, K::Invisible => self.values.invisible = v, _ => self.values.strikethrough = v }
                }
            }
        }
        for (k, old, val) in [(K::Foreground, before.foreground, next.foreground), (K::Background, before.background, next.background)] {
            if old != val {
                self.set_enabled(k, val.is_some());
                if val.is_some() { self.rgba.remove(&k); self.set_primary_color(k, val, Some(old_color(val))); }
            }
        }
        if before.font_size_points != next.font_size_points {
            self.set_enabled(K::Size, next.font_size_points.is_some());
            if let Some(s) = next.font_size_points {
                let font = self.values.font.get_or_insert_with(Default::default);
                font.size = (s * f64::from(TEXT_FONT_SCALE)) as i32;
                font.absolute_size = false;
            }
        }
        if before.font_weight != next.font_weight {
            self.set_enabled(K::Weight, next.font_weight.is_some());
            if let Some(w) = next.font_weight { self.values.font.get_or_insert_with(Default::default).weight = i32::from(w); }
        }
        if before.underline != next.underline {
            self.set_enabled(K::Underline, next.underline.is_some());
            if let Some(u) = next.underline { self.values.underline = if u { TextUnderline::Single } else { TextUnderline::None }; }
        }
    }

    pub(crate) fn legacy(&self) -> crate::text_tag::TextTagProperties {
        let font = self.values.font.as_ref();
        crate::text_tag::TextTagProperties {
            editable: self.is_set(TextAttributeKey::Editable).then_some(self.values.editable),
            invisible: self.is_set(TextAttributeKey::Invisible).then_some(self.values.invisible),
            foreground: self.is_set(TextAttributeKey::Foreground).then_some(self.values.foreground).flatten(),
            background: self.is_set(TextAttributeKey::Background).then_some(self.values.background).flatten(),
            font_size_points: font.filter(|f| self.is_set(TextAttributeKey::Size) && f.size > 0 && f64::from(f.size) / f64::from(TEXT_FONT_SCALE) <= crate::text_tag::MAX_TEXT_TAG_FONT_SIZE)
                .map(|f| f64::from(f.size) / f64::from(TEXT_FONT_SCALE)),
            font_weight: font.filter(|f| self.is_set(TextAttributeKey::Weight) && (i32::from(crate::text_tag::MIN_TEXT_TAG_FONT_WEIGHT)..=i32::from(crate::text_tag::MAX_TEXT_TAG_FONT_WEIGHT)).contains(&f.weight))
                .map(|f| f.weight as u16),
            underline: self.is_set(TextAttributeKey::Underline).then_some(self.values.underline != TextUnderline::None),
            strikethrough: self.is_set(TextAttributeKey::Strikethrough).then_some(self.values.strikethrough),
        }
    }
}

pub(crate) fn resolve_text_attributes(base: &TextAttributesValues, styles: &[Rc<TextTagStyle>]) -> Result<TextAttributesValues, ToolkitError> {
    use TextAttributeKey as K;
    let mut out = base.clone();
    let default_font = TextFontDescription::default();
    let mut selected_rgba = BTreeMap::new();
    let (mut left, mut right) = (0_i32, 0_i32);
    for style in styles {
        let v = &style.values;
        for &key in &style.set {
            if matches!(key, K::Foreground | K::Background | K::ParagraphBackground | K::UnderlineColor | K::StrikethroughColor) {
                if let Some(&val) = style.rgba.get(&key) { selected_rgba.insert(key, val); } else { selected_rgba.remove(&key); }
            }
            if direct_attr_resolve!(key, out, v;
                Foreground => foreground, ParagraphBackground => paragraph_background, UnderlineColor => underline_color,
                StrikethroughColor => strikethrough_color, Justification => justification, Indent => indent, Rise => rise,
                PixelsAboveLines => pixels_above_lines, PixelsBelowLines => pixels_below_lines, PixelsInsideWrap => pixels_inside_wrap,
                Tabs => tabs, WrapMode => wrap_mode, Underline => underline, Strikethrough => strikethrough,
                Invisible => invisible, Editable => editable, BackgroundFullHeight => background_full_height,
                Language => language, Fallback => fallback, FontFeatures => font_features,
            ) { continue; }
            match key {
                k if FONT_DESCRIPTION_FIELDS.contains(&k) => copy_font_field(out.font.get_or_insert_with(Default::default), v.font.as_ref().unwrap_or(&default_font), k),
                K::Background => { out.background = v.background; out.draw_background = true; }
                K::Scale => { out.font_scale *= v.font_scale; if !out.font_scale.is_finite() { return Err(arith_err()); } }
                K::LeftMargin => if style.accumulative_margin { left = left.checked_add(v.left_margin).ok_or_else(arith_err)?; } else { out.left_margin = v.left_margin; },
                K::RightMargin => if style.accumulative_margin { right = right.checked_add(v.right_margin).ok_or_else(arith_err)?; } else { out.right_margin = v.right_margin; },
                K::LetterSpacing => { out.letter_spacing = v.letter_spacing; out.letter_spacing_active = true; }
                _ => {}
            }
        }
        if v.direction != TextDirection::None { out.direction = v.direction; }
    }
    out.left_margin = out.left_margin.checked_add(left).ok_or_else(arith_err)?;
    out.right_margin = out.right_margin.checked_add(right).ok_or_else(arith_err)?;
    for (key, value) in selected_rgba {
        let value = Some(paint_color(value)?);
        match key {
            K::Foreground => out.foreground = value,
            K::Background => out.background = value,
            K::ParagraphBackground => out.paragraph_background = value,
            K::UnderlineColor => out.underline_color = value,
            K::StrikethroughColor => out.strikethrough_color = value,
            _ => {}
        }
    }
    Ok(out)
}

struct AttributeFeatureParser<'a> { input: &'a [u8], position: usize }

impl AttributeFeatureParser<'_> {
    fn skip_space(&mut self) {
        while self.input.get(self.position).is_some_and(|b| b.is_ascii_whitespace() || *b == b'\x0b') { self.position += 1; }
    }

    fn consume(&mut self, expected: u8) -> bool {
        self.skip_space();
        if self.input.get(self.position) == Some(&expected) { self.position += 1; true } else { false }
    }

    fn number(&mut self) -> Option<u32> {
        self.skip_space();
        let start = self.position;
        let mut end = start + usize::from(matches!(self.input.get(start), Some(b'+' | b'-')));
        while self.input.get(end).is_some_and(u8::is_ascii_digit) { end += 1; }
        let v = std::str::from_utf8(&self.input[start..end]).ok()?.parse::<i32>().ok()?;
        self.position = end;
        Some(v as u32)
    }

    fn boolean(&mut self) -> Option<u32> {
        self.skip_space();
        let start = self.position;
        while self.input.get(self.position).is_some_and(u8::is_ascii_alphabetic) { self.position += 1; }
        let v = &self.input[start..self.position];
        if v.eq_ignore_ascii_case(b"on") { Some(1) } else if v.eq_ignore_ascii_case(b"off") { Some(0) } else { None }
    }

    fn tag(&mut self) -> Option<[u8; 4]> {
        self.skip_space();
        let quote = match self.input.get(self.position) {
            Some(&q @ (b'\'' | b'"')) => { self.position += 1; Some(q) }
            _ => None,
        };
        let start = self.position;
        while self.input.get(self.position).is_some_and(|b| !matches!(b, b' ' | b'=' | b'[' | 0) && Some(*b) != quote) {
            self.position += 1;
        }
        let len = self.position - start;
        if len == 0 || len > 4 || (quote.is_some() && len != 4) { return None; }
        let mut tag = [b' '; 4];
        tag[..len].copy_from_slice(&self.input[start..self.position]);
        if let Some(q) = quote {
            if self.input.get(self.position) != Some(&q) { return None; }
            self.position += 1;
        }
        Some(tag)
    }
}

struct FontFeatureSetting { tag: [u8; 4], value: u32, start: u32, end: u32 }

fn font_feature_setting(item: &str) -> Option<FontFeatureSetting> {
    let mut p = AttributeFeatureParser { input: item.as_bytes(), position: 0 };
    let mut value = if p.consume(b'-') { 0 } else { p.consume(b'+'); 1 };
    let tag = p.tag()?;
    let (mut start, mut end) = (harfrust::Feature::GLOBAL_START, harfrust::Feature::GLOBAL_END);
    if p.consume(b'[') {
        let parsed_start = p.number();
        if let Some(v) = parsed_start { start = v; }
        if p.consume(b':') || p.consume(b';') {
            if let Some(v) = p.number() { end = v; }
        } else if parsed_start.is_some() {
            end = start.wrapping_add(1);
        }
        if !p.consume(b']') { return None; }
    }
    let eq = p.consume(b'=');
    if let Some(v) = p.number().or_else(|| p.boolean()) { value = v; } else if eq { return None; }
    p.skip_space();
    (p.position == p.input.len()).then_some(FontFeatureSetting { tag, value, start, end })
}

pub(crate) fn append_font_features(configuration: &mut TextShapingConfig, features: &str) {
    for item in features.split(',') {
        if configuration.features.len() >= 32 { break; }
        if let Some(f) = font_feature_setting(item) {
            configuration.features.push(TextShapeFeature { tag: f.tag, value: f.value, bytes: None });
        }
    }
}

pub trait TextAttributeFontProvider {
    fn font(&self, description: Option<&TextFontDescription>, language: Option<&str>, fallback: bool) -> Result<Arc<Font>, ToolkitError>;
    fn glyph_fallback(&self) -> Option<crate::text_run::TextFontFallback> { None }
}

impl TextAttributesValues {
    pub(crate) fn shaping_configuration(&self, base: &TextShapingConfig) -> TextShapingConfig {
        let mut config = base.clone();
        if let Some(lang) = &self.language { config.language = Some(lang.clone()); }
        if self.letter_spacing_active || self.letter_spacing != 0 { config.letter_spacing = Some(self.letter_spacing); }
        let mut attr_features = TextShapingConfig::new(base.script);
        let font = self.font.as_ref();
        for features in font.and_then(|f| f.variant.opentype_features())
            .into_iter()
            .chain(font.and_then(|f| f.features.as_deref()))
            .chain(self.font_features.as_deref())
        {
            append_font_features(&mut attr_features, features);
        }
        config.features.append(&mut attr_features.features);
        config
    }

    pub(crate) fn shape_paragraph(
        &self, text: &str, provider: &dyn TextAttributeFontProvider, options: ShapedTextLayoutOptions, script: [u8; 4], dpi: f64,
    ) -> Result<ShapedTextLayout, ToolkitError> {
        self.shape_paragraph_with_raster(text, provider, options, script, dpi, GlyphRasterOptions::default())
    }

    pub(crate) fn shape_paragraph_with_raster(
        &self, text: &str, provider: &dyn TextAttributeFontProvider, mut options: ShapedTextLayoutOptions,
        script: [u8; 4], dpi: f64, raster: GlyphRasterOptions,
    ) -> Result<ShapedTextLayout, ToolkitError> {
        if !dpi.is_finite() || dpi <= 0.0 { return Err(invalid_val()); }
        let font = provider.font(self.font.as_ref(), self.language.as_deref(), self.fallback)?;
        if let Some(desc) = &self.font {
            if desc.size > 0 {
                options.font_size = f64::from(desc.size) / f64::from(TEXT_FONT_SCALE)
                    * if desc.absolute_size { 1.0 } else { dpi / 72.0 };
            }
        }
        options.font_size *= self.font_scale;
        options.origin = PathPoint::new(
            options.origin.x() + f64::from(self.left_margin),
            options.origin.y() - f64::from(self.rise) / f64::from(TEXT_FONT_SCALE),
        ).map_err(|_| arith_err())?;
        options.width = (options.width - f64::from(self.left_margin) - f64::from(self.right_margin)).max(0.0);
        options.line_spacing += f64::from(self.pixels_inside_wrap);
        options.direction = match self.direction {
            TextDirection::None => options.direction,
            TextDirection::LeftToRight => TextShapeDirection::LeftToRight,
            TextDirection::RightToLeft => TextShapeDirection::RightToLeft,
        };
        let rtl = options.direction == TextShapeDirection::RightToLeft;
        options.alignment = match self.justification {
            TextJustification::Left | TextJustification::Fill if rtl => TextLineAlignment::End,
            TextJustification::Right if !rtl => TextLineAlignment::End,
            TextJustification::Center => TextLineAlignment::Center,
            _ => TextLineAlignment::Start,
        };
        options.wrap = match self.wrap_mode {
            TextAttributeWrap::None => ShapedTextWrapMode::None,
            TextAttributeWrap::Character => ShapedTextWrapMode::Cluster,
            TextAttributeWrap::Word => ShapedTextWrapMode::Word,
            TextAttributeWrap::WordCharacter => ShapedTextWrapMode::WordCluster,
        };
        if !self.fallback { options.missing_glyphs = MissingGlyphPolicy::Reject; }
        let mut base = TextShapingConfig::new(script);
        base.raster = raster;
        if self.fallback { base.fallback = provider.glyph_fallback(); }
        let config = self.shaping_configuration(&base);
        let layout = ShapedTextLayout::from_text_with_paragraph_advance_metrics(
            font, if self.invisible { "" } else { text }, options, &config,
            f64::from(self.indent), f64::from(self.pixels_above_lines), f64::from(self.pixels_below_lines), self.tabs.as_ref(),
        ).map_err(shape_error)?;
        if self.justification == TextJustification::Fill { layout.justified().map_err(shape_error) } else { Ok(layout) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextDecorationMetrics {
    pub underline_top: f64, pub underline_thickness: f64, pub strikethrough_top: f64, pub strikethrough_thickness: f64,
}

impl TextDecorationMetrics {
    pub(crate) fn pango_fallback(font_size: f64) -> Result<Self, ToolkitError> {
        let t = (font_size / 14.0).max(f64::MIN_POSITIVE);
        Self::new(t, t, -font_size / 4.0, t)
    }

    pub(crate) fn for_font(mut self, font: &Font, font_size: f64, underline: bool, strikethrough: bool) -> Result<Self, ToolkitError> {
        if !font_size.is_finite() || font_size < 0.0 { return Err(invalid_val()); }
        let scale = font_size / f64::from(font.units_per_em());
        if underline {
            if let Some(m) = font.underline_metrics().map_err(shape_error)?.filter(|m| m.thickness > 0 && font_size > 0.0) {
                self.underline_top = -f64::from(m.position) * scale;
                self.underline_thickness = f64::from(m.thickness) * scale;
            }
        }
        if strikethrough {
            if let Some(m) = font.strikethrough_metrics().map_err(shape_error)?.filter(|m| m.thickness > 0 && font_size > 0.0) {
                self.strikethrough_top = -f64::from(m.position) * scale;
                self.strikethrough_thickness = f64::from(m.thickness) * scale;
            }
        }
        Self::new(self.underline_top, self.underline_thickness, self.strikethrough_top, self.strikethrough_thickness)
    }

    pub fn new(underline_top: f64, underline_thickness: f64, strikethrough_top: f64, strikethrough_thickness: f64) -> Result<Self, ToolkitError> {
        if [underline_top, underline_thickness, strikethrough_top, strikethrough_thickness].iter().any(|v| !v.is_finite())
            || underline_thickness <= 0.0 || strikethrough_thickness <= 0.0
        {
            return Err(invalid_val());
        }
        Ok(Self { underline_top, underline_thickness, strikethrough_top, strikethrough_thickness })
    }
}

fn polygon_fill(points: &[(f64, f64)], color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    crate::widget_paint::polygon_fill(points, color, flatten).map_err(shape_error)
}

fn text_rectangle(x: f64, y: f64, w: f64, h: f64, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    if !w.is_finite() || !h.is_finite() || h < 0.0 { return Err(arith_err()); }
    polygon_fill(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], color, flatten)
}

pub(crate) fn error_underline_fill(x: f64, y: f64, width: f64, height: f64, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    if [x, y, width, height].iter().any(|v| !v.is_finite()) || height <= 0.0 { return Err(arith_err()); }
    let square = height / 2.5;
    let unit = 1.5 * square;
    if unit <= 0.0 || !unit.is_finite() { return Err(arith_err()); }
    let rounded = ((width + unit * 0.5) / unit).trunc();
    if !rounded.is_finite() { return Err(arith_err()); }
    let units = rounded as i64;
    let pairs = ((units - 1) / 2).max(0) as usize;
    let start = x + (width - rounded * unit) * 0.5;
    let (bottom, half) = (y + height, square * 0.5);
    let mut points = vec![(start - half, y + half)];
    for pair in 0..pairs {
        let mid = start + (pair * 2 + 1) as f64 * unit;
        points.extend([(mid, bottom), (mid + unit, y + square)]);
    }
    let mid = start + (pairs * 2 + 1) as f64 * unit;
    points.push((mid, bottom));
    if units == (pairs * 2 + 1) as i64 { points.push((mid + half, bottom - half)); }
    else if units == (pairs * 2 + 2) as i64 { points.extend([(mid + unit + half, y + half), (mid + unit, y)]); }
    for pair in (0..=pairs).rev() {
        let left = start + (pair * 2) as f64 * unit;
        points.extend([(left + unit, bottom - square), (left, y)]);
    }
    polygon_fill(&points, color, flatten)
}

#[derive(Clone, Copy)]
pub(crate) struct TextAttributeSpanBox { pub x: f64, pub top: f64, pub width: f64, pub height: f64, pub baseline: f64, pub ink: Option<PathBounds> }

pub(crate) struct TextUnderlineLine { pending: Option<TextUnderlineSegment> }

#[derive(Clone, Copy)]
struct TextUnderlineSegment { kind: TextUnderline, color: ProfiledColor, left: f64, top: f64, width: f64, thickness: f64, logical_end: f64 }

impl TextUnderlineLine {
    pub fn new() -> Self { Self { pending: None } }

    pub(crate) fn push(
        &mut self, values: &TextAttributesValues, bounds: TextAttributeSpanBox, foreground: ProfiledColor,
        decorations: TextDecorationMetrics, flatten: FlattenOptions, fills: &mut Vec<VectorFill>,
    ) -> Result<(), ToolkitError> {
        if values.invisible { return self.finish(flatten, fills); }
        let ink_x = bounds.ink.map_or(bounds.x, |i| i.minimum().x());
        let ink_w = bounds.ink.map_or(0.0, |i| i.maximum().x() - i.minimum().x());
        let mut next = TextUnderlineSegment {
            kind: values.underline,
            color: values.underline_color.or(values.foreground).unwrap_or(foreground),
            left: ink_x.min(bounds.x),
            top: if values.underline == TextUnderline::Low {
                bounds.ink.map_or(bounds.baseline, |i| i.maximum().y()) + decorations.underline_thickness
            } else {
                bounds.baseline + decorations.underline_top
            },
            width: ink_w.max(bounds.width),
            thickness: decorations.underline_thickness,
            logical_end: bounds.x + bounds.width,
        };
        if [next.left, next.top, next.width, next.thickness, next.logical_end].iter().any(|v| !v.is_finite())
            || next.width < 0.0 || next.thickness <= 0.0
        {
            return Err(arith_err());
        }
        if let Some(mut cur) = self.pending {
            if cur.color != next.color {
                cur.width = cur.logical_end - cur.left;
                if !cur.width.is_finite() { return Err(arith_err()); }
                self.pending = Some(cur);
                self.finish(flatten, fills)?;
                cur = TextUnderlineSegment { kind: next.kind, color: next.color, left: cur.logical_end, width: 0.0, ..cur };
                self.pending = Some(cur);
            }
            if next.kind == TextUnderline::None { return self.finish(flatten, fills); }
            if cur.kind == next.kind && cur.color == next.color {
                if matches!(next.kind, TextUnderline::SingleLine | TextUnderline::DoubleLine | TextUnderline::ErrorLine) {
                    next.top = cur.top.max(next.top);
                    next.thickness = cur.thickness.max(next.thickness);
                    cur.top = next.top;
                    cur.thickness = next.thickness;
                }
                if cur.top == next.top && cur.thickness == next.thickness {
                    cur.width = next.left + next.width - cur.left;
                    cur.logical_end = next.logical_end;
                    if !cur.width.is_finite() { return Err(arith_err()); }
                    self.pending = Some(cur);
                    return Ok(());
                }
            }
            self.finish(flatten, fills)?;
        }
        if next.kind != TextUnderline::None { self.pending = Some(next); }
        Ok(())
    }

    pub(crate) fn finish(&mut self, flatten: FlattenOptions, fills: &mut Vec<VectorFill>) -> Result<(), ToolkitError> {
        let Some(seg) = self.pending.take() else { return Ok(()) };
        if seg.kind == TextUnderline::None || (seg.width == 0.0 && !matches!(seg.kind, TextUnderline::Error | TextUnderline::ErrorLine)) {
            return Ok(());
        }
        if matches!(seg.kind, TextUnderline::Error | TextUnderline::ErrorLine) {
            fills.push(error_underline_fill(seg.left, seg.top, seg.width, seg.thickness * ERROR_UNDERLINE_THICKNESS_MULTIPLIER, seg.color, flatten)?);
        } else {
            let x0 = seg.left.floor();
            let w = ((seg.left + seg.width).ceil() - x0).max(1.0);
            let y0 = seg.top.round();
            let h = seg.thickness.round().max(1.0);
            if matches!(seg.kind, TextUnderline::Double | TextUnderline::DoubleLine) {
                let y1 = (seg.top + seg.thickness * DOUBLE_UNDERLINE_SEPARATION).round();
                let y1 = if y1 <= y0 + h { y0 + h + 1.0 } else { y1 };
                fills.push(text_rectangle(x0, y1, w, h, seg.color, flatten)?);
            }
            fills.push(text_rectangle(x0, y0, w, h, seg.color, flatten)?);
        }
        Ok(())
    }
}

impl TextAttributesValues {
    pub(crate) fn span_box_fills(
        &self, bounds: TextAttributeSpanBox, flatten: FlattenOptions, foreground: ProfiledColor, decorations: TextDecorationMetrics,
    ) -> Result<Vec<VectorFill>, ToolkitError> {
        let mut fills = Vec::new();
        if self.invisible { return Ok(fills); }
        self.push_span_background(bounds, flatten, &mut fills)?;
        self.push_span_decorations(bounds, flatten, foreground, decorations, &mut fills)?;
        Ok(fills)
    }

    fn push_span_background(&self, b: TextAttributeSpanBox, flatten: FlattenOptions, fills: &mut Vec<VectorFill>) -> Result<(), ToolkitError> {
        if self.draw_background {
            if let Some(c) = self.background {
                let x0 = b.x.floor();
                let y0 = b.top.floor();
                let w = if b.width > 0.0 { ((b.x + b.width).ceil() - x0).max(1.0) } else { 0.0 };
                let h = if b.height > 0.0 { ((b.top + b.height).ceil() - y0).max(1.0) } else { 0.0 };
                fills.push(text_rectangle(x0, y0, w, h, c, flatten)?);
            }
        }
        Ok(())
    }

    fn push_span_decorations(
        &self, b: TextAttributeSpanBox, flatten: FlattenOptions, foreground: ProfiledColor,
        decorations: TextDecorationMetrics, fills: &mut Vec<VectorFill>,
    ) -> Result<(), ToolkitError> {
        if self.strikethrough && b.width != 0.0 {
            let color = self.strikethrough_color.or(self.foreground).unwrap_or(foreground);
            let x0 = b.x.floor();
            let w = ((b.x + b.width).ceil() - x0).max(1.0);
            let y0 = (b.baseline + decorations.strikethrough_top).round();
            let h = decorations.strikethrough_thickness.round().max(1.0);
            fills.push(text_rectangle(x0, y0, w, h, color, flatten)?);
        }
        let mut underline = TextUnderlineLine::new();
        underline.push(self, b, foreground, decorations, flatten, fills)?;
        underline.finish(flatten, fills)
    }

    pub(crate) fn paragraph_fills(
        &self, layout: &ShapedTextLayout, flatten: FlattenOptions, foreground: ProfiledColor, decorations: TextDecorationMetrics,
    ) -> Result<Vec<VectorFill>, ToolkitError> {
        if self.invisible { return Ok(Vec::new()); }
        let mut fills = Vec::new();
        let options = layout.options();
        if let Some(c) = self.paragraph_background {
            fills.push(text_rectangle(
                options.origin.x() - f64::from(self.left_margin), options.origin.y(),
                options.width + f64::from(self.left_margin) + f64::from(self.right_margin), layout.height(), c, flatten,
            )?);
        }
        let m = layout.line_metrics();
        let line_box = |line: &crate::text_layout::ShapedTextLayoutLine| {
            let bl = line.run().options().baseline;
            TextAttributeSpanBox { x: bl.x(), top: bl.y() - m.ascent, width: line.run().advance()[0], height: m.ascent - m.descent, baseline: bl.y(), ink: None }
        };
        let lines = layout.lines();
        for (i, line) in lines.iter().enumerate() {
            let mut b = line_box(line);
            if self.background_full_height && i + 1 < lines.len() { b.height = layout.baseline_stride(); }
            self.push_span_background(b, flatten, &mut fills)?;
        }
        fills.extend(layout.vector_fills(flatten, self.foreground.unwrap_or(foreground)).map_err(shape_error)?);
        for line in lines {
            let mut b = line_box(line);
            if self.underline != TextUnderline::None { b.ink = line.run().ink_bounds().map_err(shape_error)?; }
            self.push_span_decorations(b, flatten, foreground, decorations, &mut fills)?;
        }
        Ok(fills)
    }
}
