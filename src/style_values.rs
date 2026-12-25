//! Module: hex_toolkit::style_values
//! Purpose: Shared style property values, registries, HSL color shading, and RC token parsers.
//! Created: 2026-10-25
//! Architecture: Owns typed widget style property specifications/registries, HSL shading for
//! CSS `shade()`, and the GScanner-compatible RC token/property parsers used by settings and
//! key bindings.

use crate::color::GdkRgba;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_values::GdkColor;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

const DEFAULT_STYLE_FONT_SIZE: f64 = 16.0;
const HUE_SECTOR: f64 = 60.0;
const HUE_FULL_CIRCLE: f64 = 360.0;
const HUE_GREEN_OFFSET: f64 = 120.0;
const HUE_BLUE_OFFSET: f64 = 240.0;
const RC_LIGHTER_FACTOR: f64 = 1.3;
const RC_DARKER_FACTOR: f64 = 0.7;
const SCANNER_OCTAL_RADIX: u16 = 8;
const SCANNER_OCTAL_DIGITS: usize = 3;

pub(crate) const STYLE_FONT_DEFAULT_DPI: f64 = 96.0;
pub(crate) const STYLE_FONT_POINTS_PER_INCH: f64 = 72.0;

fn invalid_name() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidText, "style value: invalid name")
}

fn invalid_number() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "style value: invalid number")
}

fn validate_text(value: &str) -> Result<(), ToolkitError> {
    if value.contains('\0') { Err(invalid_name()) } else { Ok(()) }
}

pub(crate) fn shade(color: GdkRgba, factor: f64) -> GdkRgba {
    // Preserve raw f64 comparison order for NaN semantics matching gtkhsla.c.
    let (maximum, minimum) = if color.red > color.green {
        (
            if color.red > color.blue { color.red } else { color.blue },
            if color.green < color.blue { color.green } else { color.blue },
        )
    } else {
        (
            if color.green > color.blue { color.green } else { color.blue },
            if color.red < color.blue { color.red } else { color.blue },
        )
    };
    let lightness = (maximum + minimum) / 2.0;
    let delta = maximum - minimum;
    let saturation = if maximum == minimum {
        0.0
    } else if lightness <= 0.5 {
        delta / (maximum + minimum)
    } else {
        delta / (2.0 - maximum - minimum)
    };
    let mut hue = if maximum == minimum {
        0.0
    } else if color.red == maximum {
        (color.green - color.blue) / delta
    } else if color.green == maximum {
        2.0 + (color.blue - color.red) / delta
    } else if color.blue == maximum {
        4.0 + (color.red - color.green) / delta
    } else {
        0.0
    } * HUE_SECTOR;
    if hue < 0.0 {
        hue += HUE_FULL_CIRCLE;
    }
    let lightness = (lightness * factor).clamp(0.0, 1.0);
    let saturation = (saturation * factor).clamp(0.0, 1.0);
    if saturation == 0.0 {
        return GdkRgba::new(lightness, lightness, lightness, color.alpha);
    }
    let m2 = if lightness <= 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let m1 = 2.0 * lightness - m2;
    let channel = |offset: f64| {
        let mut h = hue + offset;
        if h > HUE_FULL_CIRCLE {
            h -= HUE_FULL_CIRCLE;
        }
        if h < 0.0 {
            h += HUE_FULL_CIRCLE;
        }
        if h < HUE_SECTOR {
            m1 + (m2 - m1) * h / HUE_SECTOR
        } else if h < HUE_GREEN_OFFSET + HUE_SECTOR {
            m2
        } else if h < HUE_BLUE_OFFSET {
            m1 + (m2 - m1) * (HUE_BLUE_OFFSET - h) / HUE_SECTOR
        } else {
            m1
        }
    };
    GdkRgba::new(channel(HUE_GREEN_OFFSET), channel(0.0), channel(-HUE_GREEN_OFFSET), color.alpha)
}

#[derive(Clone)]
pub struct StyleObject(Arc<dyn std::any::Any + Send + Sync>);

impl fmt::Debug for StyleObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("StyleObject").field(&self.as_any().type_id()).finish()
    }
}

impl StyleObject {
    pub fn new<T: Send + Sync + 'static>(value: T) -> Self {
        Self(Arc::new(value))
    }

    pub(crate) fn as_any(&self) -> &dyn std::any::Any {
        self.0.as_ref()
    }
}

#[derive(Clone, Debug)]
pub enum StyleValue {
    Number(f64),
    Bool(bool),
    Text(String),
    Color(GdkRgba),
    Object(StyleObject),
}

impl StyleValue {
    pub(crate) fn validate(&self) -> Result<(), ToolkitError> {
        match self {
            Self::Number(value) if !value.is_finite() => Err(invalid_number()),
            Self::Text(text) => validate_text(text),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StylePropertySpec {
    pub name: String,
    pub default: StyleValue,
}

#[derive(Clone, Debug, Default)]
pub struct StylePropertyRegistry(Arc<StylePropertyRegistryData>);

#[derive(Debug, Default)]
struct StylePropertyRegistryData {
    local: RwLock<Arc<BTreeMap<String, StylePropertySpec>>>,
    parent: Option<StylePropertyRegistry>,
}

fn canonical_name(name: &str) -> String {
    name.replace('_', "-")
}

impl StylePropertyRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn register_property(
        &self,
        mut specification: StylePropertySpec,
    ) -> Result<(), ToolkitError> {
        validate_text(&specification.name)?;
        if specification.name.is_empty() {
            return Err(invalid_name());
        }
        specification.name = canonical_name(&specification.name);
        specification.default.validate()?;
        let mut registry = self.0.local.write().unwrap_or_else(PoisonError::into_inner);
        if registry.contains_key(&specification.name) {
            return Err(ToolkitError::message(
                ErrorDomain::Style,
                ErrorKind::AlreadyAttached,
                format!("style value: duplicate property: {:?}", specification.name),
            ));
        }
        Arc::make_mut(&mut registry).insert(specification.name.clone(), specification);
        Ok(())
    }

    pub(crate) fn lookup_property(&self, name: &str) -> Option<StylePropertySpec> {
        let name = canonical_name(name);
        let mut current = Some(self.clone());
        while let Some(registry) = current {
            if let Some(property) = registry
                .0
                .local
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&name)
                .cloned()
            {
                return Some(property);
            }
            current = registry.0.parent.clone();
        }
        None
    }

    pub(crate) fn local_property(&self, name: &str) -> Option<StylePropertySpec> {
        self.0
            .local
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&canonical_name(name))
            .cloned()
    }

    pub(crate) fn inherited(&self) -> Self {
        Self(Arc::new(StylePropertyRegistryData {
            local: RwLock::default(),
            parent: Some(self.clone()),
        }))
    }

    pub(crate) fn sharing(&self) -> Self {
        Self(Arc::new(StylePropertyRegistryData {
            local: RwLock::new(
                self.0
                    .local
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            ),
            parent: self.0.parent.clone(),
        }))
    }

    pub(crate) fn with_paint_properties() -> Self {
        let registry = Self::new();
        let no_color = || StyleValue::Object(StyleObject::new(None::<GdkColor>));
        let defaults = [
            ("color", StyleValue::Color(GdkRgba::new(0.0, 0.0, 0.0, 1.0))),
            ("background-color", StyleValue::Color(GdkRgba::new(0.0, 0.0, 0.0, 0.0))),
            ("border-color", StyleValue::Color(GdkRgba::new(0.0, 0.0, 0.0, 1.0))),
            ("border-width", StyleValue::Number(0.0)),
            ("font-size", StyleValue::Number(DEFAULT_STYLE_FONT_SIZE)),
            ("cursor-aspect-ratio", StyleValue::Number(f64::from(crate::settings::DEFAULT_CURSOR_ASPECT_RATIO))),
            ("cursor-color", no_color()),
            ("secondary-cursor-color", no_color()),
            ("padding-left", StyleValue::Number(0.0)),
            ("padding-top", StyleValue::Number(0.0)),
            ("padding-right", StyleValue::Number(0.0)),
            ("padding-bottom", StyleValue::Number(0.0)),
        ];
        let mut local = registry.0.local.write().unwrap_or_else(PoisonError::into_inner);
        let map = Arc::make_mut(&mut local);
        for (name, default) in defaults {
            map.insert(name.to_owned(), StylePropertySpec { name: name.to_owned(), default });
        }
        drop(local);
        registry
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RcEnumValue {
    pub value: i32,
    pub name: String,
    pub nickname: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RcFlagsValue {
    pub value: u32,
    pub name: String,
    pub nickname: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RcRequisition {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RcToken {
    Integer(u64),
    Float(f64),
    Identifier(String),
    Text(String),
    ByteText(Vec<u8>),
    Punctuation(u8),
    Error(ToolkitError),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RcScanner {
    input: String,
    byte_index: usize,
    cached: Option<RcToken>,
    binding_dialect: bool,
}

impl RcScanner {
    fn from_input(input: &str, binding_dialect: bool) -> Result<Self, ToolkitError> {
        validate_text(input)?;
        Ok(Self {
            input: input.to_owned(),
            binding_dialect,
            ..Self::default()
        })
    }

    pub(crate) fn peek_token(&mut self) -> Option<&RcToken> {
        if self.cached.is_none() && self.byte_index < self.input.len() {
            match rc_scan_token_prefix(
                &self.input.as_bytes()[self.byte_index..],
                false,
                Some(1),
                self.binding_dialect,
            ) {
                Ok((tokens, consumed)) => {
                    self.byte_index += consumed;
                    self.cached = tokens.into_iter().next();
                }
                Err(error) => {
                    self.byte_index = self.input.len();
                    self.cached = Some(RcToken::Error(error));
                }
            }
        }
        self.cached.as_ref()
    }

    pub(crate) fn next_token(&mut self) -> Option<RcToken> {
        let token = self.peek_token().cloned();
        self.cached = None;
        token
    }

    fn expect(&mut self, ch: u8) -> Result<(), ToolkitError> {
        if self.next_token() == Some(RcToken::Punctuation(ch)) {
            Ok(())
        } else {
            Err(invalid_name())
        }
    }

    fn color_channel(&mut self) -> Result<u16, ToolkitError> {
        match self.next_token() {
            Some(RcToken::Integer(v)) => Ok((v as i32).clamp(0, i32::from(u16::MAX)) as u16),
            Some(RcToken::Float(v)) => {
                Ok((v * f64::from(u16::MAX)).trunc().clamp(0.0, f64::from(u16::MAX)) as u16)
            }
            _ => Err(invalid_number()),
        }
    }

    fn color_factor(&mut self) -> Result<f64, ToolkitError> {
        let negative = self.peek_token() == Some(&RcToken::Punctuation(b'-'));
        if negative {
            self.next_token();
        }
        match self.next_token() {
            Some(RcToken::Float(v)) => Ok(if negative { -v } else { v }),
            _ => Err(invalid_number()),
        }
    }

    fn parse_color_expression(&mut self) -> Result<GdkColor, ToolkitError> {
        match self.next_token() {
            Some(RcToken::Punctuation(b'{')) => {
                let red = self.color_channel()?;
                self.expect(b',')?;
                let green = self.color_channel()?;
                self.expect(b',')?;
                let blue = self.color_channel()?;
                self.expect(b'}')?;
                Ok(GdkColor { pixel: 0, red, green, blue })
            }
            Some(RcToken::Text(value)) => {
                GdkColor::parse(value.split('\0').next().unwrap_or("")).map_err(|_| invalid_name())
            }
            Some(RcToken::ByteText(value)) => {
                let end = value.iter().position(|b| *b == 0).unwrap_or(value.len());
                let text = std::str::from_utf8(&value[..end]).map_err(|_| invalid_name())?;
                GdkColor::parse(text).map_err(|_| invalid_name())
            }
            Some(RcToken::Identifier(name))
                if matches!(name.as_str(), "mix" | "shade" | "lighter" | "darker") =>
            {
                self.expect(b'(')?;
                let factor = match name.as_str() {
                    "lighter" => RC_LIGHTER_FACTOR,
                    "darker" => RC_DARKER_FACTOR,
                    _ => {
                        let value = self.color_factor()?;
                        self.expect(b',')?;
                        value
                    }
                };
                let first = self.parse_color_expression()?;
                if name == "mix" {
                    self.expect(b',')?;
                    let second = self.parse_color_expression()?;
                    self.expect(b')')?;
                    let channel = |a: u16, b: u16| -> Result<u16, ToolkitError> {
                        let v = factor * f64::from(a) + (1.0 - factor) * f64::from(b);
                        if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) {
                            return Err(ToolkitError::new(
                                ErrorDomain::Style,
                                ErrorKind::Style,
                                "style value: color domain",
                            ));
                        }
                        Ok(v.trunc() as i32 as u16)
                    };
                    Ok(GdkColor {
                        pixel: 0,
                        red: channel(first.red, second.red)?,
                        green: channel(first.green, second.green)?,
                        blue: channel(first.blue, second.blue)?,
                    })
                } else {
                    self.expect(b')')?;
                    let unit = f64::from(u16::MAX);
                    let color = shade(
                        GdkRgba::new(
                            f64::from(first.red) / unit,
                            f64::from(first.green) / unit,
                            f64::from(first.blue) / unit,
                            1.0,
                        ),
                        factor,
                    );
                    Ok(GdkColor {
                        pixel: 0,
                        red: (color.red * unit) as u16,
                        green: (color.green * unit) as u16,
                        blue: (color.blue * unit) as u16,
                    })
                }
            }
            Some(RcToken::Error(error)) => Err(error),
            _ => Err(invalid_name()),
        }
    }
}

/// Shared GScanner quoted-byte rules: single quotes are literal; double quotes decode byte
/// escapes (up to three octal digits, NUL and non-UTF8 included). Index is after the closing quote.
pub(crate) fn scan_quoted_bytes(
    input: &[u8],
    start: usize,
) -> Result<(Vec<u8>, usize), ToolkitError> {
    let quote = *input
        .get(start)
        .filter(|q| matches!(**q, b'\'' | b'"'))
        .ok_or_else(invalid_name)?;
    let mut index = start + 1;
    let mut text = Vec::new();
    loop {
        let mut next = *input.get(index).ok_or_else(invalid_name)?;
        index += 1;
        if next == quote {
            return Ok((text, index));
        }
        if next == b'\\' && quote == b'"' {
            let escaped = *input.get(index).ok_or_else(invalid_name)?;
            index += 1;
            next = if (b'0'..=b'7').contains(&escaped) {
                let mut value = u16::from(escaped - b'0');
                for _ in 1..SCANNER_OCTAL_DIGITS {
                    let Some(digit) =
                        input.get(index).copied().filter(|d| (b'0'..=b'7').contains(d))
                    else {
                        break;
                    };
                    value = value * SCANNER_OCTAL_RADIX + u16::from(digit - b'0');
                    index += 1;
                }
                value as u8
            } else {
                match escaped {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'f' => 12,
                    other => other,
                }
            };
        }
        text.push(next);
    }
}

fn scanner_unsigned_integer(input: &str, radix: u32, binding_dialect: bool) -> Option<u64> {
    match u64::from_str_radix(input, radix) {
        Ok(value) => Some(value),
        Err(error) if binding_dialect && *error.kind() == std::num::IntErrorKind::PosOverflow => {
            Some(u64::MAX)
        }
        Err(_) => None,
    }
}

fn rc_scan_token_prefix(
    input: &[u8],
    stop_at_brace: bool,
    token_limit: Option<usize>,
    binding_dialect: bool,
) -> Result<(Vec<RcToken>, usize), ToolkitError> {
    if input.contains(&0) {
        return Err(invalid_name());
    }
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < input.len() && token_limit != Some(tokens.len()) {
        match input[index] {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'#' => {
                while index < input.len() && input[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if input.get(index + 1) == Some(&b'*') => {
                let end = input[index + 2..]
                    .windows(2)
                    .position(|pair| pair == b"*/")
                    .ok_or_else(invalid_name)?;
                index += end + 4;
            }
            b'\'' | b'"' => {
                let (text, consumed) = scan_quoted_bytes(input, index)?;
                index = consumed;
                tokens.push(match String::from_utf8(text) {
                    Ok(text) => RcToken::Text(text),
                    Err(error) => RcToken::ByteText(error.into_bytes()),
                });
            }
            first if first.is_ascii_alphabetic() || first == b'_' => {
                let start = index;
                index += 1;
                while input
                    .get(index)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_'))
                {
                    index += 1;
                }
                if index - start == 1 {
                    tokens.push(RcToken::Punctuation(first));
                } else {
                    let name = std::str::from_utf8(&input[start..index]).map_err(|_| invalid_name())?;
                    tokens.push(RcToken::Identifier(name.to_owned()));
                }
            }
            first
                if first.is_ascii_digit()
                    || (first == b'$' && !binding_dialect)
                    || (first == b'.' && input.get(index + 1).is_some_and(u8::is_ascii_digit)) =>
            {
                let start = index;
                index += 1;
                while input.get(index).is_some_and(|b| {
                    b.is_ascii_alphanumeric()
                        || *b == b'.'
                        || (matches!(*b, b'+' | b'-')
                            && input
                                .get(index.wrapping_sub(1))
                                .is_some_and(|p| matches!(*p, b'e' | b'E')))
                }) {
                    index += 1;
                }
                let number =
                    std::str::from_utf8(&input[start..index]).map_err(|_| invalid_number())?;
                let integer = if let Some(v) = number.strip_prefix('$') {
                    scanner_unsigned_integer(v, 16, binding_dialect)
                } else if let Some(v) =
                    number.strip_prefix("0x").or_else(|| number.strip_prefix("0X"))
                {
                    scanner_unsigned_integer(v, 16, binding_dialect)
                } else if let Some(v) =
                    number.strip_prefix("0b").or_else(|| number.strip_prefix("0B"))
                {
                    (!binding_dialect)
                        .then(|| scanner_unsigned_integer(v, 2, binding_dialect))
                        .flatten()
                } else if number.len() > 1
                    && number.starts_with('0')
                    && !number.contains(['.', 'e', 'E'])
                {
                    scanner_unsigned_integer(&number[1..], 8, binding_dialect)
                } else {
                    scanner_unsigned_integer(number, 10, binding_dialect)
                };
                if let Some(integer) = integer {
                    tokens.push(RcToken::Integer(integer));
                } else if number.contains(['.', 'e', 'E'])
                    && !number.starts_with('$')
                    && !number.starts_with("0x")
                    && !number.starts_with("0X")
                {
                    let value = number.parse::<f64>().map_err(|_| invalid_number())?;
                    if !binding_dialect && !value.is_finite() {
                        return Err(invalid_number());
                    }
                    tokens.push(RcToken::Float(value));
                } else {
                    return Err(invalid_number());
                }
            }
            punctuation => {
                tokens.push(RcToken::Punctuation(punctuation));
                index += 1;
                if stop_at_brace && punctuation == b'}' {
                    break;
                }
            }
        }
    }
    Ok((tokens, index))
}

fn rc_tokens(input: &str, stop_at_brace: bool) -> Result<Vec<RcToken>, ToolkitError> {
    rc_scan_token_prefix(input.as_bytes(), stop_at_brace, None, false).map(|(tokens, _)| tokens)
}

fn rc_braced_integers(input: &str, count: usize) -> Result<Vec<u64>, ToolkitError> {
    let tokens = rc_tokens(input, true)?;
    if tokens.first() != Some(&RcToken::Punctuation(b'{')) {
        return Err(invalid_name());
    }
    let mut cursor = 1;
    let mut values = Vec::with_capacity(count);
    for index in 0..count {
        let Some(RcToken::Integer(value)) = tokens.get(cursor) else {
            return Err(invalid_number());
        };
        values.push(*value);
        cursor += 1;
        let expected = if index + 1 == count { b'}' } else { b',' };
        if tokens.get(cursor) != Some(&RcToken::Punctuation(expected)) {
            return Err(invalid_name());
        }
        cursor += 1;
    }
    Ok(values)
}

pub(crate) fn rc_property_parse_border(
    input: &str,
) -> Result<crate::widget_layout::Border, ToolkitError> {
    let v = rc_braced_integers(input, 4)?;
    Ok(crate::widget_layout::Border {
        left: v[0] as i16,
        right: v[1] as i16,
        top: v[2] as i16,
        bottom: v[3] as i16,
    })
}

pub(crate) fn rc_property_parse_requisition(input: &str) -> Result<RcRequisition, ToolkitError> {
    let v = rc_braced_integers(input, 2)?;
    Ok(RcRequisition { width: v[0] as i32, height: v[1] as i32 })
}

pub(crate) fn rc_property_parse_enum(input: &str, values: &[RcEnumValue]) -> Result<i32, ToolkitError> {
    let tokens = rc_tokens(input, false)?;
    let value = match tokens.as_slice() {
        [value] | [RcToken::Punctuation(b'('), value, RcToken::Punctuation(b')')] => value,
        _ => return Err(invalid_name()),
    };
    match value {
        RcToken::Integer(v) => Ok(*v as i32),
        RcToken::Identifier(name) => values
            .iter()
            .find(|v| &v.name == name)
            .or_else(|| values.iter().find(|v| &v.nickname == name))
            .map(|v| v.value)
            .ok_or_else(invalid_name),
        _ => Err(invalid_name()),
    }
}

pub(crate) fn rc_property_parse_flags(
    input: &str,
    values: &[RcFlagsValue],
) -> Result<u32, ToolkitError> {
    let tokens = rc_tokens(input, false)?;
    let (braced, body) = match tokens.as_slice() {
        [RcToken::Punctuation(b'('), body @ .., RcToken::Punctuation(b')')] => (true, body),
        body => (false, body),
    };
    if body.is_empty() || body.len() % 2 == 0 || (!braced && body.len() != 1) {
        return Err(invalid_name());
    }
    let mut result = 0;
    for (index, token) in body.iter().enumerate() {
        if index % 2 == 1 {
            if *token != RcToken::Punctuation(b'|') {
                return Err(invalid_name());
            }
            continue;
        }
        result |= match token {
            RcToken::Integer(v) => *v as u32,
            RcToken::Identifier(name) => values
                .iter()
                .find(|v| &v.name == name)
                .or_else(|| values.iter().find(|v| &v.nickname == name))
                .map(|v| v.value)
                .ok_or_else(invalid_name)?,
            _ => return Err(invalid_name()),
        };
    }
    Ok(result)
}

pub(crate) fn rc_property_parse_color(input: &str) -> Result<GdkColor, ToolkitError> {
    let mut scanner = RcScanner::from_input(input, false)?;
    let color = scanner.parse_color_expression()?;
    if scanner.next_token().is_some() {
        return Err(invalid_name());
    }
    Ok(color)
}

/// Parses a CSS widget style property (`-Owner-name: value`) according to its default value's type.
pub(crate) fn parse_css_style_property(text: &str, default: &StyleValue) -> Option<StyleValue> {
    let text = text.trim();
    match default {
        StyleValue::Number(_) => {
            text.parse::<f64>().ok().filter(|n| n.is_finite()).map(StyleValue::Number)
        }
        StyleValue::Bool(_) => match text {
            "true" => Some(StyleValue::Bool(true)),
            "false" => Some(StyleValue::Bool(false)),
            _ => None,
        },
        StyleValue::Text(_) => css_quoted_string(text).map(StyleValue::Text),
        StyleValue::Color(_) => GdkRgba::parse(text).ok().map(StyleValue::Color),
        StyleValue::Object(object)
            if object.as_any().downcast_ref::<Option<GdkColor>>().is_some() =>
        {
            let color = GdkRgba::parse(text).ok()?;
            let ch = |v: f64| (v * f64::from(u16::MAX) + 0.5) as u16;
            Some(StyleValue::Object(StyleObject::new(Some(GdkColor {
                pixel: 0,
                red: ch(color.red),
                green: ch(color.green),
                blue: ch(color.blue),
            }))))
        }
        _ => None,
    }
}

fn css_quoted_string(text: &str) -> Option<String> {
    let quote = text.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut result = String::new();
    let mut chars = text[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => result.push(chars.next()?),
            c if c == quote => return chars.next().is_none().then_some(result),
            c => result.push(c),
        }
    }
    None
}
