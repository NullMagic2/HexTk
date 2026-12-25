//! Module: hex_toolkit.text_markup
//! Purpose: Decode rich text into owned text, style runs and optional links.
//! Created: 2026-10-28
//! Architecture: Shared XML arena owns lexical/entity validation; Label and TextBuffer share
//! byte-qualified styles, links and mnemonic locations without external entities or callbacks.
//! Provenance: Pango1.56.4 markup.c; independently written Rust traversal and values.

use crate::color::GdkRgba;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_values::GdkColor;
use crate::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextFontDescriptionValue, TextFontStretch, TextFontStyle,
    TextFontVariant, TextTagStyle, TextTagValue, TextUnderline, parse_font_property,
};
use crate::xml::{Xml, XmlContent};
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

const ESCAPED_MARKUP_CONTROLS: [std::ops::RangeInclusive<u32>; 5] = [0x1..=0x8, 0xb..=0xc, 0xe..=0x1f, 0x7f..=0x84, 0x86..=0x9f];

fn markup_err(kind: ErrorKind, label: &str, v: &str) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, kind, format!("text markup: {label}: {:?}", v.to_owned()))
}
fn invalid_attr(v: &str) -> ToolkitError { markup_err(ErrorKind::InvalidArgument, "invalid attribute", v) }
fn unsupported_attr(v: &str) -> ToolkitError { markup_err(ErrorKind::Unsupported, "unsupported attribute", v) }
fn unknown_attr(v: &str) -> ToolkitError { markup_err(ErrorKind::NotFound, "unknown attribute", v) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TextMarkupOptions { pub accelerator_marker: Option<char>, pub allow_links: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct TextMarkupRun { pub bytes: Range<usize>, pub style: Rc<TextTagStyle> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextMarkupLink { pub bytes: Range<usize>, pub uri: String, pub title: Option<String> }

#[derive(Clone, Copy, Eq, PartialEq)]
enum TextMarkupMode { Styled, Text, Buffer }

#[derive(Clone, Debug)]
struct BufferAttributeGroup { bytes: Range<usize>, style: Rc<TextTagStyle>, font_description: Option<Rc<TextFontDescriptionValue>>, suppressed: Vec<TextAttributeKey> }

#[derive(Clone, Default)]
struct SpanProperties {
    has_script: bool, has_line_height: bool, font_description: Option<Rc<TextFontDescriptionValue>>,
    buffer_size_request: Option<MarkupSizeRequest>, buffer_suppressed: Vec<TextAttributeKey>,
}

#[derive(Clone, Debug)]
pub struct TextMarkup {
    text: String, runs: Vec<TextMarkupRun>, links: Vec<TextMarkupLink>,
    buffer_attributes: Vec<BufferAttributeGroup>, buffer_terminal_interval: bool,
    underlines: Vec<usize>, accelerator: Option<char>, scalars: usize,
}

impl TextMarkup {
    pub fn parse(input: &str) -> Result<Self, ToolkitError> { Self::parse_with_options(input, TextMarkupOptions::default()) }
    pub(crate) fn parse_with_options(input: &str, options: TextMarkupOptions) -> Result<Self, ToolkitError> { Self::parse_mode(input, options, TextMarkupMode::Styled) }
    pub(crate) fn parse_for_text(input: &str) -> Result<Self, ToolkitError> { Self::parse_mode(input, TextMarkupOptions::default(), TextMarkupMode::Text) }
    pub(crate) fn buffer_has_terminal_interval(&self) -> bool { self.buffer_terminal_interval }

    pub(crate) fn parse_for_buffer(input: &str) -> Result<Self, ToolkitError> {
        let mut parsed = Self::parse_mode(input, TextMarkupOptions::default(), TextMarkupMode::Buffer)?;
        if parsed.buffer_attributes.is_empty() { return Ok(parsed); }
        parsed.buffer_terminal_interval = !parsed.text.is_empty() && parsed.buffer_attributes.iter().any(|g| g.bytes.end == parsed.text.len());
        let mut boundaries = vec![0, parsed.text.len()];
        for g in &parsed.buffer_attributes { boundaries.extend([g.bytes.start, g.bytes.end]); }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut runs = Vec::with_capacity(boundaries.len().saturating_sub(1));
        let (mut active, mut next) = (Vec::<usize>::new(), 0);
        for edges in boundaries.windows(2) {
            let bytes = edges[0]..edges[1];
            active.retain(|&i| parsed.buffer_attributes[i].bytes.end > bytes.start);
            while let Some(group) = parsed.buffer_attributes.get(next) {
                if group.bytes.start > bytes.start { break; }
                if group.bytes.end > bytes.start { active.push(next); }
                next += 1;
            }
            let (mut style, mut description) = (TextTagStyle::default(), None);
            for &i in &active {
                let group = &parsed.buffer_attributes[i];
                for &field in &group.suppressed { style.ignore_markup_attribute(field)?; }
                style.overwrite_markup_attributes(&group.style)?;
                if let Some(font) = &group.font_description { description = Some(font); }
            }
            if let Some(font) = description { style.set_font_description_value(Some(font))?; }
            runs.push(TextMarkupRun { bytes, style: Rc::new(style) });
        }
        parsed.runs = runs;
        Ok(parsed)
    }

    fn parse_mode(input: &str, options: TextMarkupOptions, mode: TextMarkupMode) -> Result<Self, ToolkitError> {
        let document = Xml::parse_markup(&format!("<markup>{input}</markup>"))?;
        let mut output = Self {
            text: String::new(), runs: Vec::new(), links: Vec::new(), buffer_attributes: Vec::new(),
            buffer_terminal_interval: false, underlines: Vec::new(), accelerator: None, scalars: 0,
        };
        output.walk(&document, document.root, Rc::new(TextTagStyle::default()), options, false, mode, BufferFontSizeState::default())?;
        Ok(output)
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn into_text(self) -> String { self.text }
    pub fn runs(&self) -> &[TextMarkupRun] { &self.runs }
    pub fn links(&self) -> &[TextMarkupLink] { &self.links }
    pub(crate) fn underline_positions(&self) -> &[usize] { &self.underlines }
    pub fn accelerator(&self) -> Option<char> { self.accelerator }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self, document: &Xml, index: usize, inherited: Rc<TextTagStyle>, options: TextMarkupOptions,
        inside_link: bool, mode: TextMarkupMode, mut buffer_size: BufferFontSizeState,
    ) -> Result<(), ToolkitError> {
        let node = &document.nodes[index];
        let is_link = options.allow_links && node.name == "a";
        let mut style = if mode == TextMarkupMode::Buffer { TextTagStyle::default() } else { (*inherited).clone() };
        let (mut link, mut buffer_description, mut buffer_group) = (None, None, None);
        let mut buffer_suppressed = Vec::new();
        let buffer_attributes = mode == TextMarkupMode::Buffer && match node.name.as_str() {
            "span" => !node.attributes.is_empty(),
            "b" | "i" | "s" | "u" | "tt" | "big" | "small" | "sub" | "sup" => true,
            _ => false,
        };
        match node.name.as_str() {
            "markup" => no_attributes(&node.attributes)?,
            "span" => {
                let mut attrs = apply_span(&mut style, &node.attributes, mode)?;
                if mode == TextMarkupMode::Buffer {
                    buffer_description = attrs.font_description.clone();
                    buffer_suppressed = std::mem::take(&mut attrs.buffer_suppressed);
                    if let Some(desc) = &buffer_description { buffer_size.set_absolute_size(desc.description.size); }
                    if let Some(req) = attrs.buffer_size_request { buffer_size.apply(req, &mut style, &mut buffer_suppressed)?; }
                }
                if mode == TextMarkupMode::Styled && attrs.has_line_height { return Err(unsupported_attr("line_height")); }
                if mode == TextMarkupMode::Styled && attrs.has_script { return Err(unsupported_attr("baseline_shift/font_scale")); }
            }
            "b" | "i" | "s" | "u" | "tt" | "big" | "small" => {
                no_attributes(&node.attributes)?;
                if mode != TextMarkupMode::Text {
                    match node.name.as_str() {
                        "b" => style.set_property("weight", parse_font_property("weight", "bold")?)?,
                        "i" => style.set_property("style", TextTagValue::Style(TextFontStyle::Italic))?,
                        "s" => style.set_property("strikethrough", TextTagValue::Bool(true))?,
                        "u" => style.set_property("underline", TextTagValue::Underline(TextUnderline::Single))?,
                        "tt" => style.set_property("family", TextTagValue::Text(Some("monospace".to_owned())))?,
                        "big" | "small" => {
                            let delta = if node.name == "big" { 1 } else { -1 };
                            if mode == TextMarkupMode::Buffer {
                                buffer_size.apply(MarkupSizeRequest::Relative(delta), &mut style, &mut buffer_suppressed)?;
                            } else {
                                style.set_property("scale", TextTagValue::F64(markup_scale_factor(delta, style.values.font_scale)))?;
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
            "sub" | "sup" => {
                no_attributes(&node.attributes)?;
                if mode == TextMarkupMode::Styled { return Err(unsupported_attr(&node.name)); }
            }
            "a" if is_link => {
                if inside_link {
                    return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text markup: nested link"));
                }
                for name in node.attributes.keys() {
                    if !matches!(name.as_str(), "href" | "title") { return Err(unknown_attr(name)); }
                }
                let uri = node.attributes.get("href").ok_or_else(|| invalid_attr("href"))?;
                link = Some((self.text.len(), uri.clone(), node.attributes.get("title").cloned()));
            }
            _ => return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::NotFound, format!("text markup: unknown element: {:?}", node.name.clone()))),
        }
        let style = if mode == TextMarkupMode::Buffer {
            if buffer_attributes {
                self.buffer_attributes.push(BufferAttributeGroup {
                    bytes: self.text.len()..self.text.len(),
                    style: Rc::new(style),
                    font_description: buffer_description,
                    suppressed: buffer_suppressed,
                });
                buffer_group = Some(self.buffer_attributes.len() - 1);
            }
            inherited
        } else if style == *inherited {
            inherited
        } else {
            Rc::new(style)
        };
        for content in &node.content {
            match content {
                XmlContent::Text(bytes) => self.append(&node.text[bytes.clone()], style.clone(), options.accelerator_marker)?,
                XmlContent::Child(child) => self.walk(document, *child, style.clone(), options, inside_link || is_link, mode, buffer_size)?,
            }
        }
        if let Some(i) = buffer_group { self.buffer_attributes[i].bytes.end = self.text.len(); }
        if let Some((start, uri, title)) = link {
            self.links.push(TextMarkupLink { bytes: start..self.text.len(), uri, title });
        }
        Ok(())
    }

    fn append(&mut self, text: &str, style: Rc<TextTagStyle>, marker: Option<char>) -> Result<(), ToolkitError> {
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if Some(ch) == marker {
                if let Some(next) = chars.next() {
                    self.push(next, style.clone(), Some(next) != marker)?;
                    continue;
                }
            }
            self.push(ch, style.clone(), false)?;
        }
        Ok(())
    }

    fn push(&mut self, ch: char, style: Rc<TextTagStyle>, mnemonic: bool) -> Result<(), ToolkitError> {
        let start = self.text.len();
        self.text.push(ch);
        let end = self.text.len();
        let style = if mnemonic {
            self.underlines.push(self.scalars);
            self.accelerator.get_or_insert(ch);
            let mut m = (*style).clone();
            m.set_property("underline", TextTagValue::Underline(TextUnderline::Low))?;
            Rc::new(m)
        } else {
            style
        };
        self.scalars += 1;
        if style.is_empty() { return Ok(()); }
        if let Some(last) = self.runs.last_mut() {
            if last.bytes.end == start && (Rc::ptr_eq(&last.style, &style) || *last.style == *style) {
                last.bytes.end = end;
                return Ok(());
            }
        }
        self.runs.push(TextMarkupRun { bytes: start..end, style });
        Ok(())
    }
}

fn no_attributes(attributes: &BTreeMap<String, String>) -> Result<(), ToolkitError> {
    if let Some(name) = attributes.keys().next() { return Err(unknown_attr(name)); }
    Ok(())
}

fn canonical_attribute(name: &str) -> &str {
    match name {
        "font" | "font_desc" => "font-desc",
        "face" | "font_family" => "family",
        "font_size" => "size",
        "font_style" => "style",
        "font_weight" => "weight",
        "font_variant" => "variant",
        "font_stretch" => "stretch",
        "color" | "fgcolor" => "foreground",
        "bgcolor" => "background",
        "fgalpha" => "alpha",
        "bgalpha" => "background_alpha",
        name => name,
    }
}

fn apply_span(style: &mut TextTagStyle, attributes: &BTreeMap<String, String>, mode: TextMarkupMode) -> Result<SpanProperties, ToolkitError> {
    let mut canonical = BTreeMap::new();
    for (name, value) in attributes {
        let name = canonical_attribute(&name.replace('-', "_")).to_owned();
        if canonical.insert(name.clone(), value.as_str()).is_some() {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::AlreadyAttached, format!("text markup: duplicate attribute: {:?}", name)));
        }
    }
    let text_only = mode == TextMarkupMode::Text;
    let font_description = match canonical.remove("font-desc") {
        Some(v) if !text_only => Some(Rc::new(TextFontDescriptionValue::from_string(v)?)),
        _ => None,
    };
    if mode == TextMarkupMode::Styled {
        if let Some(desc) = &font_description {
            let mut merged = style.font_description_value();
            merged.merge(desc, true);
            style.set_font_description_value(Some(&merged))?;
        }
    }
    let (mut buffer_size_request, mut buffer_suppressed) = (None, Vec::new());
    for name in [
        "family", "size", "style", "weight", "variant", "stretch", "foreground", "background",
        "underline", "underline_color", "strikethrough", "strikethrough_color", "rise",
        "fallback", "lang", "letter_spacing", "font_features",
    ] {
        let Some(value) = canonical.remove(name) else { continue };
        if text_only {
            match name {
                "family" | "lang" | "font_features" => {}
                "style" | "weight" | "variant" | "stretch" => {
                    if parse_font_property(name, value).is_err() && parse_enum_integer(value).is_none() {
                        return Err(invalid_attr(name));
                    }
                }
                "size" => { parse_size_request(value).map_err(|_| invalid_attr("size"))?; }
                "foreground" | "background" | "underline_color" | "strikethrough_color" => {
                    parse_color(value, matches!(name, "foreground" | "background"))?;
                }
                "underline" => { parse_underline_value(value)?; }
                "strikethrough" | "fallback" => { parse_bool(value)?; }
                "rise" => { parse_length(value)?; }
                "letter_spacing" => { parse_integer(value)?; }
                _ => unreachable!(),
            }
            continue;
        }
        let (property, parsed) = match name {
            "family" => ("family", TextTagValue::Text(Some(value.to_owned()))),
            "size" => {
                let req = parse_size_request(value)?;
                if mode == TextMarkupMode::Buffer {
                    buffer_size_request = Some(req);
                } else {
                    match req {
                        MarkupSizeRequest::Absolute(s) => style.set_property("size", TextTagValue::I32(s))?,
                        MarkupSizeRequest::Relative(d) => style.set_property("scale", TextTagValue::F64(markup_scale_factor(d, style.values.font_scale)))?,
                        MarkupSizeRequest::Scale(s) => style.set_property("scale", TextTagValue::F64(s))?,
                    }
                }
                continue;
            }
            "style" | "weight" | "variant" | "stretch" => (name, parse_font_property(name, value)?),
            "foreground" | "background" | "underline_color" | "strikethrough_color" => (
                match name {
                    "foreground" => "foreground-rgba",
                    "background" => "background-rgba",
                    "underline_color" => "underline-rgba",
                    _ => "strikethrough-rgba",
                },
                TextTagValue::Rgba(Some(parse_color(value, matches!(name, "foreground" | "background"))?)),
            ),
            "strikethrough" | "fallback" => (name, TextTagValue::Bool(parse_bool(value)?)),
            "underline" => match parse_underline_value(value)? {
                Some(u) => ("underline", TextTagValue::Underline(u)),
                None if mode == TextMarkupMode::Buffer => { buffer_suppressed.push(TextAttributeKey::Underline); continue; }
                None => return Err(unsupported_attr("underline")),
            },
            "rise" => ("rise", TextTagValue::I32(parse_length(value)?)),
            "lang" => ("language", TextTagValue::Text(Some(value.to_owned()))),
            "letter_spacing" => ("letter-spacing", TextTagValue::I32(parse_integer(value)?)),
            "font_features" => ("font-features", TextTagValue::Text(Some(value.to_owned()))),
            _ => unreachable!(),
        };
        if mode == TextMarkupMode::Buffer {
            let suppressed = match &parsed {
                TextTagValue::Style(TextFontStyle::Other(_)) => Some(TextAttributeKey::Style),
                TextTagValue::Variant(TextFontVariant::Other(_)) => Some(TextAttributeKey::Variant),
                TextTagValue::Stretch(TextFontStretch::Other(_)) => Some(TextAttributeKey::Stretch),
                _ => None,
            };
            if let Some(field) = suppressed { buffer_suppressed.push(field); continue; }
        }
        if let TextTagValue::Rgba(v) = parsed { style.set_markup_rgba(property, v)?; }
        else { style.set_property(property, parsed)?; }
    }
    for (name, property, fg) in [("alpha", "foreground-rgba", true), ("background_alpha", "background-rgba", false)] {
        if let Some(value) = canonical.remove(name) {
            let alpha = parse_alpha(value)?;
            if text_only { continue; }
            let Some(color) = (if fg { style.values.foreground } else { style.values.background }) else {
                if mode != TextMarkupMode::Styled { continue; }
                return Err(unsupported_attr("alpha without explicit color"));
            };
            let [r, g, b] = color.channels();
            style.set_markup_rgba(property, Some(GdkRgba::new(r, g, b, f64::from(alpha) / f64::from(u16::MAX))))?;
        }
    }
    let has_line_height = canonical.remove("line_height").map(validate_line_height).transpose()?.is_some();
    let has_bs = canonical.remove("baseline_shift").map(validate_baseline_shift).transpose()?.is_some();
    let has_fs = canonical.remove("font_scale").map(validate_font_scale).transpose()?.is_some();
    if mode != TextMarkupMode::Styled { validate_ignored_layout_attributes(&mut canonical)?; }
    if let Some(name) = canonical.keys().next() { return Err(unsupported_attr(name)); }
    Ok(SpanProperties {
        font_description,
        buffer_size_request,
        buffer_suppressed,
        has_line_height,
        has_script: has_bs || has_fs,
    })
}

fn validate_ignored_layout_attributes(attributes: &mut BTreeMap<String, &str>) -> Result<(), ToolkitError> {
    for (name, names) in [
        ("overline", &["none", "single"][..]),
        ("gravity", &["south", "east", "north", "west", "auto"][..]),
        ("gravity_hint", &["natural", "strong", "line"][..]),
        ("text_transform", &["none", "lowercase", "uppercase", "capitalize"][..]),
    ] {
        let Some(value) = attributes.remove(name) else { continue };
        let parsed = names.iter().position(|&n| n == value).map(|i| i as i32)
            .or_else(|| parse_enum_integer(value))
            .ok_or_else(|| invalid_attr(name))?;
        if name == "gravity" && parsed == 4 { return Err(invalid_attr(name)); }
    }
    if let Some(v) = attributes.remove("overline_color") { parse_color(v, false)?; }
    for name in ["allow_breaks", "insert_hyphens"] {
        if let Some(v) = attributes.remove(name) { parse_bool(v)?; }
    }
    if let Some(v) = attributes.remove("segment") {
        if !matches!(v, "word" | "sentence") { return Err(invalid_attr("segment")); }
    }
    if let Some(v) = attributes.remove("show") {
        let names = ["none", "spaces", "line-breaks", "ignorables"];
        if parse_enum_integer(v).is_none()
            && !v.split('|').all(|p| names.contains(&p.trim_matches(|c: char| matches!(c, ' ' | '\t'..='\r'))))
        {
            return Err(invalid_attr("show"));
        }
    }
    Ok(())
}

fn validate_line_height(value: &str) -> Result<(), ToolkitError> {
    let number = match crate::color::ascii_double_prefix(value) {
        Some((_, consumed)) => parse_markup_float(&value[..consumed])?,
        None => 0.0,
    };
    if number > f64::from(TEXT_FONT_SCALE) && !value.contains('.')
        && (!number.is_finite() || number.trunc() > f64::from(i32::MAX))
    {
        return Err(invalid_attr("line_height"));
    }
    Ok(())
}

fn parse_underline_value(value: &str) -> Result<Option<TextUnderline>, ToolkitError> {
    const VALUES: [(&str, TextUnderline); 8] = [
        ("none", TextUnderline::None), ("single", TextUnderline::Single), ("double", TextUnderline::Double),
        ("low", TextUnderline::Low), ("error", TextUnderline::Error), ("single-line", TextUnderline::SingleLine),
        ("double-line", TextUnderline::DoubleLine), ("error-line", TextUnderline::ErrorLine),
    ];
    if let Some(&(_, u)) = VALUES.iter().find(|(n, _)| *n == value) { return Ok(Some(u)); }
    let i = parse_enum_integer(value).ok_or_else(|| invalid_attr("underline"))?;
    Ok(VALUES.get(i as usize).map(|&(_, u)| u))
}

fn parse_enum_integer(value: &str) -> Option<i32> {
    let (integer, consumed) = scan_markup_integer(value).ok()?;
    (consumed != 0 && consumed == value.len() && integer >= 0).then_some(integer)
}

fn validate_font_scale(value: &str) -> Result<(), ToolkitError> {
    if matches!(value, "none" | "superscript" | "subscript" | "small-caps") || parse_enum_integer(value).is_some() {
        Ok(())
    } else {
        Err(invalid_attr(value))
    }
}

fn validate_baseline_shift(value: &str) -> Result<(), ToolkitError> {
    if matches!(value, "none" | "superscript" | "subscript") || parse_enum_integer(value).is_some() {
        return Ok(());
    }
    let shift = parse_length(value)?;
    if shift > TEXT_FONT_SCALE || shift < -TEXT_FONT_SCALE { Ok(()) } else { Err(invalid_attr(value)) }
}

fn trim_numeric_start(value: &str) -> &str {
    value.trim_start_matches(|c: char| matches!(c, ' ' | '\t'..='\r'))
}

fn scan_markup_integer(value: &str) -> Result<(i32, usize), ToolkitError> {
    let trimmed = trim_numeric_start(value);
    let start = value.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut end = sign;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) { end += 1; }
    if end == sign { return Ok((0, 0)); }
    let integer = trimmed[..end].parse::<i32>().map_err(|_| invalid_attr(value))?;
    Ok((integer, start + end))
}

fn parse_integer(value: &str) -> Result<i32, ToolkitError> {
    let (integer, consumed) = scan_markup_integer(value)?;
    if consumed == value.len() { Ok(integer) } else { Err(invalid_attr(value)) }
}

fn parse_length(value: &str) -> Result<i32, ToolkitError> {
    if let Some(points) = value.strip_suffix("pt") {
        let points = parse_markup_float(points).and_then(|n| if n.is_finite() { Ok(n) } else { Err(invalid_attr(points)) })?;
        let scaled = points * f64::from(TEXT_FONT_SCALE);
        if !scaled.is_finite() || scaled.trunc() < f64::from(i32::MIN) || scaled.trunc() > f64::from(i32::MAX) {
            return Err(invalid_attr(value));
        }
        Ok(scaled as i32)
    } else {
        parse_integer(value)
    }
}

fn parse_markup_float(value: &str) -> Result<f64, ToolkitError> {
    if value.is_empty() { return Ok(0.0); }
    let (number, consumed) = crate::color::ascii_double_prefix(value).ok_or_else(|| invalid_attr(value))?;
    let unsigned = trim_numeric_start(value).trim_start_matches(['+', '-']);
    let explicit_inf = unsigned.eq_ignore_ascii_case("inf") || unsigned.eq_ignore_ascii_case("infinity");
    if consumed != value.len()
        || (number.is_infinite() && !explicit_inf)
        || (number.is_subnormal() && !exact_markup_subnormal(value, number))
    {
        return Err(invalid_attr(value));
    }
    if number == 0.0 {
        let (digits, hex) = unsigned.strip_prefix("0x").or_else(|| unsigned.strip_prefix("0X"))
            .map_or((unsigned, false), |d| (d, true));
        let sig = digits.split(if hex { ['p', 'P'] } else { ['e', 'E'] }).next().unwrap_or(digits);
        if sig.bytes().any(|b| b != b'0' && b != b'.') { return Err(invalid_attr(value)); }
    }
    Ok(number)
}

// Compare subnormal literal against converted IEEE value using exact integer arithmetic.
fn exact_markup_subnormal(value: &str, number: f64) -> bool {
    let fraction = number.abs().to_bits();
    let cancelled = fraction.trailing_zeros();
    let (odd, denominator) = (fraction >> cancelled, (f64::MANTISSA_DIGITS as i32 - f64::MIN_EXP) as u32 - cancelled);
    let unsigned = trim_numeric_start(value).trim_start_matches(['+', '-']);
    let hex = unsigned.starts_with("0x") || unsigned.starts_with("0X");
    let unsigned = if hex { &unsigned[2..] } else { unsigned };
    let exp_at = unsigned.find(|c| if hex { matches!(c, 'p' | 'P') } else { matches!(c, 'e' | 'E') });
    let (mantissa, exponent) = match exp_at {
        Some(i) => match unsigned[i + 1..].parse::<i64>() { Ok(e) => (&unsigned[..i], e), Err(_) => return false },
        None => (unsigned, 0),
    };
    let frac_digits = mantissa.split_once('.').map_or(0, |(_, f)| f.len()) as i64;
    let digits: Vec<u8> = mantissa.bytes().filter(|&b| b != b'.').collect();
    let start = digits.iter().position(|&d| d != b'0').unwrap_or(digits.len());
    let mut end = digits.len();
    while end > start && digits[end - 1] == b'0' { end -= 1; }
    if start == end { return false; }
    let radix_bits = if hex { 4 } else { 1 };
    let Some(exponent) = exponent.checked_sub(frac_digits * radix_bits).and_then(|e| e.checked_add((digits.len() - end) as i64 * radix_bits)) else { return false };
    if hex {
        let mut integer = 0_u64;
        for &byte in &digits[start..end] {
            let Some(d) = char::from(byte).to_digit(16) else { return false };
            let Some(next) = integer.checked_mul(16).and_then(|n| n.checked_add(u64::from(d))) else { return false };
            integer = next;
        }
        let tz = integer.trailing_zeros();
        return integer >> tz == odd && exponent.checked_add(i64::from(tz)) == Some(-i64::from(denominator));
    }
    if exponent != -i64::from(denominator) { return false; }
    let (mut coeff, mut integer) = (Vec::new(), odd);
    while integer != 0 { coeff.push((integer % 10) as u8); integer /= 10; }
    for _ in 0..denominator {
        let mut carry = 0_u16;
        for d in &mut coeff { let prod = u16::from(*d) * 5 + carry; *d = (prod % 10) as u8; carry = prod / 10; }
        if carry != 0 { coeff.push(carry as u8); }
    }
    digits[start..end].iter().rev().map(|&d| d - b'0').eq(coeff.iter().copied())
}

fn parse_bool(value: &str) -> Result<bool, ToolkitError> {
    match value { "true" | "yes" | "t" | "y" => Ok(true), "false" | "no" | "f" | "n" => Ok(false), _ => Err(invalid_attr(value)) }
}

#[derive(Clone, Copy)]
enum MarkupSizeRequest { Absolute(i32), Relative(i32), Scale(f64) }

#[derive(Clone, Copy)]
struct BufferFontSizeState { level: i32, absolute: Option<i32>, base_scale: f64 }

impl Default for BufferFontSizeState {
    fn default() -> Self { Self { level: 0, absolute: None, base_scale: 1.0 } }
}

impl BufferFontSizeState {
    fn set_absolute_size(&mut self, size: i32) { self.absolute = Some(size); self.level = 0; }
    fn apply(&mut self, request: MarkupSizeRequest, style: &mut TextTagStyle, suppressed: &mut Vec<TextAttributeKey>) -> Result<(), ToolkitError> {
        let set_scale = |style: &mut TextTagStyle, scale: f64, suppressed: &mut Vec<TextAttributeKey>| -> Result<(), ToolkitError> {
            if scale.is_finite() && scale >= 0.0 { style.set_property("scale", TextTagValue::F64(scale))?; } else { suppressed.push(TextAttributeKey::Scale); }
            Ok(())
        };
        match request {
            MarkupSizeRequest::Absolute(size) => { self.set_absolute_size(size); style.set_property("size", TextTagValue::I32(size))?; }
            MarkupSizeRequest::Scale(scale) => { self.absolute = None; self.base_scale = scale; self.level = 0; set_scale(style, scale, suppressed)?; }
            MarkupSizeRequest::Relative(delta) => {
                self.level += delta;
                if let Some(size) = self.absolute {
                    let scaled = markup_scale_factor(self.level, 1.0) * f64::from(size);
                    if !scaled.is_finite() || scaled.trunc() < f64::from(i32::MIN) || scaled.trunc() > f64::from(i32::MAX) { return Err(invalid_attr("size")); }
                    style.set_property("size", TextTagValue::I32(scaled as i32))?;
                } else { set_scale(style, markup_scale_factor(self.level, self.base_scale), suppressed)?; }
            }
        }
        Ok(())
    }
}

fn markup_scale_factor(level: i32, mut base: f64) -> f64 {
    if level > 0 { for _ in 0..level { base *= 1.2; } } else { for _ in level..0 { base /= 1.2; } }
    base
}

fn parse_size_request(value: &str) -> Result<MarkupSizeRequest, ToolkitError> {
    if let Ok(size) = parse_length(value) { if size > 0 { return Ok(MarkupSizeRequest::Absolute(size)); } }
    if value == "smaller" { return Ok(MarkupSizeRequest::Relative(-1)); }
    if value == "larger" { return Ok(MarkupSizeRequest::Relative(1)); }
    const CSS: [(&str, i32); 7] = [("xx-small", -3), ("x-small", -2), ("small", -1), ("medium", 0), ("large", 1), ("x-large", 2), ("xx-large", 3)];
    let factor = if let Some(&(_, level)) = CSS.iter().find(|(n, _)| *n == value) {
        markup_scale_factor(level, 1.0)
    } else {
        let p = parse_markup_float(value.strip_suffix('%').ok_or_else(|| invalid_attr(value))?)?;
        if !(p > 0.0) { return Err(invalid_attr(value)); }
        p / 100.0
    };
    Ok(MarkupSizeRequest::Scale(factor))
}

fn parse_alpha(value: &str) -> Result<u16, ToolkitError> {
    let (integer, consumed) = scan_markup_integer(value)?;
    if consumed == value.len() && (1..=i32::from(u16::MAX)).contains(&integer) { return Ok(integer as u16); }
    if value.as_bytes().get(consumed) == Some(&b'%') && (1..=100).contains(&integer) {
        return Ok((integer as u32 * u16::MAX as u32 / 100) as u16);
    }
    Err(invalid_attr(value))
}

fn parse_color(value: &str, allow_alpha: bool) -> Result<GdkRgba, ToolkitError> {
    let (rgb, alpha) = match value.strip_prefix('#') {
        Some(hex) if matches!(hex.len(), 4 | 8 | 16) && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            if !allow_alpha { return Err(invalid_attr(value)); }
            let w = hex.len() / 4;
            let a = u32::from_str_radix(&hex[w * 3..], 16).map_err(|_| invalid_attr(value))?;
            (format!("#{}", &hex[..w * 3]), a as f64 / ((1u32 << (w * 4)) - 1) as f64)
        }
        _ => (value.to_owned(), 1.0),
    };
    let c = GdkColor::parse(&rgb).map_err(|_| invalid_attr(value))?;
    let s = f64::from(u16::MAX);
    Ok(GdkRgba::new(f64::from(c.red) / s, f64::from(c.green) / s, f64::from(c.blue) / s, alpha))
}

pub(crate) fn escape_text(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            ch if ESCAPED_MARKUP_CONTROLS.iter().any(|r| r.contains(&(ch as u32))) => {
                use std::fmt::Write;
                let _ = write!(&mut out, "&#x{:x};", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out
}
