//! Module: hex_toolkit.text_buffer_format
//! Purpose: Encode GTK rich-text tagsets.
//! Architecture: TextBuffer's format registry supplies a snapshot; this codec owns section framing,
//! streaming tag/span XML and raw RGB(A) image data.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::image::ImagePixels;
use crate::text_attributes::{
    TextAttributeWrap, TextDirection, TextFontDescription, TextFontStretch, TextFontStyle,
    TextFontVariant, TextJustification, TextTagValue, TextUnderline,
};
use crate::text_buffer::{TextBufferSnapshot, TextEmbeddedObject};
use crate::text_tag::{TextTagEntry, TextTagHandle};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

pub(crate) const GTK_TEXT_TAGSET_MIME: &str = "application/x-gtk-text-buffer-rich-text";
const TAGSET_CONTENTS_SECTION: &[u8; 26] = b"GTKTEXTBUFFERCONTENTS-0001";
const TAGSET_PIXBUF_SECTION: &[u8; 26] = b"GTKTEXTBUFFERPIXBDATA-0001";
const PIXDATA_MAGIC: u32 = 0x4764_6B50;
const PIXDATA_HEADER_BYTES: usize = 6 * std::mem::size_of::<u32>();
const PIXDATA_RAW_8: u32 = (1 << 24) | (1 << 16);

const TAG_PROPERTIES: &[&str] = &[
    "background-gdk", "background-full-height", "foreground-gdk", "editable", "family", "style",
    "variant", "weight", "stretch", "size", "scale", "justification", "language", "left-margin",
    "right-margin", "indent", "rise", "pixels-above-lines", "pixels-below-lines",
    "pixels-inside-wrap", "strikethrough", "underline", "wrap-mode", "invisible", "fallback",
    "letter-spacing", "font-features",
];

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Text, kind, msg) }

struct TagsetWriter(Vec<u8>);

impl TagsetWriter {
    fn new() -> Self { Self(Vec::new()) }
    fn bytes(&mut self, bytes: &[u8]) { self.0.extend_from_slice(bytes); }
    fn text(&mut self, text: &str) { self.bytes(text.as_bytes()); }
    fn escaped(&mut self, text: &str) -> Result<(), ToolkitError> { text.chars().try_for_each(|ch| self.character(ch)) }
    fn character(&mut self, ch: char) -> Result<(), ToolkitError> {
        match ch {
            '\0' => return Err(err(ErrorKind::InvalidArgument, "text tagset: invalid character")),
            '&' => self.text("&amp;"), '<' => self.text("&lt;"), '>' => self.text("&gt;"),
            '"' => self.text("&quot;"), '\'' => self.text("&apos;"),
            '\u{1}'..='\u{8}' | '\u{B}'..='\u{C}' | '\u{E}'..='\u{1F}' | '\u{7F}'..='\u{84}' | '\u{86}'..='\u{9F}' =>
                self.text(&format!("&#x{:x};", u32::from(ch))),
            ch => self.text(ch.encode_utf8(&mut [0; 4])),
        }
        Ok(())
    }
    fn section_header(&mut self, section: &[u8; 26], length: usize) -> Result<(), ToolkitError> {
        let len = u32::try_from(length).map_err(|_| err(ErrorKind::Overflow, "text tagset: capacity"))?;
        self.bytes(section);
        self.bytes(&len.to_be_bytes());
        Ok(())
    }
}

fn enum_string(raw: i32, names: &[&str]) -> String {
    usize::try_from(raw).ok().and_then(|i| names.get(i)).map_or_else(|| raw.to_string(), |&n| n.to_owned())
}

fn property_string(value: TextTagValue) -> Result<(&'static str, String), ToolkitError> {
    Ok(match value {
        TextTagValue::Bool(v) => ("gboolean", if v { "TRUE" } else { "FALSE" }.to_owned()),
        TextTagValue::I32(v) => ("gint", v.to_string()),
        TextTagValue::F64(v) => ("gdouble", crate::color::ascii_fixed_to_string(v, 6, ".")),
        TextTagValue::Text(Some(v)) => ("gchararray", v),
        TextTagValue::Color(Some(c)) => ("GdkColor", format!("{:x}:{:x}:{:x}", c.red, c.green, c.blue)),
        TextTagValue::Style(v) => ("PangoStyle", enum_string(v.raw(), &[
            "PANGO_STYLE_NORMAL", "PANGO_STYLE_OBLIQUE", "PANGO_STYLE_ITALIC",
        ])),
        TextTagValue::Variant(v) => ("PangoVariant", enum_string(v.raw(), &[
            "PANGO_VARIANT_NORMAL", "PANGO_VARIANT_SMALL_CAPS", "PANGO_VARIANT_ALL_SMALL_CAPS",
            "PANGO_VARIANT_PETITE_CAPS", "PANGO_VARIANT_ALL_PETITE_CAPS", "PANGO_VARIANT_UNICASE",
            "PANGO_VARIANT_TITLE_CAPS",
        ])),
        TextTagValue::Stretch(v) => ("PangoStretch", enum_string(v.raw(), &[
            "PANGO_STRETCH_ULTRA_CONDENSED", "PANGO_STRETCH_EXTRA_CONDENSED",
            "PANGO_STRETCH_CONDENSED", "PANGO_STRETCH_SEMI_CONDENSED", "PANGO_STRETCH_NORMAL",
            "PANGO_STRETCH_SEMI_EXPANDED", "PANGO_STRETCH_EXPANDED",
            "PANGO_STRETCH_EXTRA_EXPANDED", "PANGO_STRETCH_ULTRA_EXPANDED",
        ])),
        TextTagValue::Underline(v) => ("PangoUnderline", match v {
            TextUnderline::None => "PANGO_UNDERLINE_NONE", TextUnderline::Single => "PANGO_UNDERLINE_SINGLE",
            TextUnderline::Double => "PANGO_UNDERLINE_DOUBLE", TextUnderline::Low => "PANGO_UNDERLINE_LOW",
            TextUnderline::Error => "PANGO_UNDERLINE_ERROR", TextUnderline::SingleLine => "PANGO_UNDERLINE_SINGLE_LINE",
            TextUnderline::DoubleLine => "PANGO_UNDERLINE_DOUBLE_LINE", TextUnderline::ErrorLine => "PANGO_UNDERLINE_ERROR_LINE",
        }.to_owned()),
        TextTagValue::Justification(v) => ("GtkJustification", match v {
            TextJustification::Left => "GTK_JUSTIFY_LEFT", TextJustification::Right => "GTK_JUSTIFY_RIGHT",
            TextJustification::Center => "GTK_JUSTIFY_CENTER", TextJustification::Fill => "GTK_JUSTIFY_FILL",
        }.to_owned()),
        TextTagValue::Wrap(v) => ("GtkWrapMode", match v {
            TextAttributeWrap::None => "GTK_WRAP_NONE", TextAttributeWrap::Character => "GTK_WRAP_CHAR",
            TextAttributeWrap::Word => "GTK_WRAP_WORD", TextAttributeWrap::WordCharacter => "GTK_WRAP_WORD_CHAR",
        }.to_owned()),
        TextTagValue::Direction(v) => ("GtkTextDirection", match v {
            TextDirection::None => "GTK_TEXT_DIR_NONE", TextDirection::LeftToRight => "GTK_TEXT_DIR_LTR",
            TextDirection::RightToLeft => "GTK_TEXT_DIR_RTL",
        }.to_owned()),
        _ => return Err(err(ErrorKind::InvalidArgument, "text tagset: invalid tag")),
    })
}

fn property_is_default(name: &str, value: &TextTagValue) -> bool {
    match value {
        TextTagValue::Bool(v) => *v == matches!(name, "editable" | "fallback"),
        TextTagValue::I32(v) => *v == if name == "weight" { TextFontDescription::default().weight } else { 0 },
        TextTagValue::F64(v) => *v == 1.0,
        TextTagValue::Text(v) => v.is_none(),
        TextTagValue::Style(v) => v.raw() == TextFontStyle::Normal.raw(),
        TextTagValue::Variant(v) => v.raw() == TextFontVariant::Normal.raw(),
        TextTagValue::Stretch(v) => v.raw() == TextFontStretch::Normal.raw(),
        TextTagValue::Justification(v) => *v == TextJustification::Left,
        TextTagValue::Underline(v) => *v == TextUnderline::None,
        TextTagValue::Wrap(v) => *v == TextAttributeWrap::None,
        _ => false,
    }
}

fn write_tag_reference(w: &mut TagsetWriter, entry: &TextTagEntry, anon: Option<usize>) -> Result<(), ToolkitError> {
    if let Some(name) = entry.tag.name.as_deref() {
        w.text("name=\"");
        w.escaped(name)?;
    } else {
        let id = anon.ok_or_else(|| err(ErrorKind::InvalidArgument, "text tagset: invalid tag"))?;
        w.text(&format!("id=\"{id}"));
    }
    w.text("\"");
    Ok(())
}

fn write_tag(w: &mut TagsetWriter, entry: &TextTagEntry, anon: Option<usize>) -> Result<(), ToolkitError> {
    w.text("  <tag ");
    write_tag_reference(w, entry, anon)?;
    w.text(&format!(" priority=\"{}\">\n", entry.priority));
    for &name in TAG_PROPERTIES {
        let (color, flag) = match name {
            "foreground-gdk" => (true, "foreground-set".to_owned()),
            "background-gdk" => (true, "background-set".to_owned()),
            _ => (false, format!("{name}-set")),
        };
        if !matches!(entry.tag.style.get_property(&flag)?, TextTagValue::Bool(true)) { continue; }
        let value = entry.tag.style.get_property(name)?;
        if !color && property_is_default(name, &value) { continue; }
        let (kind, text) = property_string(value)?;
        w.text("   <attr name=\""); w.escaped(name)?;
        w.text("\" type=\""); w.escaped(kind)?;
        w.text("\" value=\""); w.escaped(&text)?;
        w.text("\" />\n");
    }
    w.text("  </tag>\n");
    Ok(())
}

struct TagsetOpenTags {
    opened: Vec<usize>,
    current: Vec<usize>,
    anonymous: Vec<Option<usize>>,
    used: BTreeSet<usize>,
    next_anonymous: usize,
}

impl TagsetOpenTags {
    fn new(tags: usize) -> Self {
        Self { opened: Vec::new(), current: Vec::new(), anonymous: vec![None; tags], used: BTreeSet::new(), next_anonymous: 0 }
    }

    fn synchronize(&mut self, w: &mut TagsetWriter, tags: &[TextTagEntry], active: &BTreeSet<usize>) -> Result<(), ToolkitError> {
        self.current.clear();
        self.current.extend(active.iter().copied());
        let prefix = self.current.iter().zip(&self.opened).take_while(|(a, b)| a == b).count();
        for _ in prefix..self.opened.len() { w.text("</apply_tag>"); }
        self.opened.truncate(prefix);
        for &index in &self.current[prefix..] {
            if tags[index].tag.name.is_none() && self.anonymous[index].is_none() {
                self.anonymous[index] = Some(self.next_anonymous);
                self.next_anonymous += 1;
            }
            w.text("<apply_tag ");
            write_tag_reference(w, &tags[index], self.anonymous[index])?;
            w.text(">");
            self.opened.push(index);
            self.used.insert(index);
        }
        Ok(())
    }
}

fn write_pixbuf(w: &mut TagsetWriter, pixels: &ImagePixels) -> Result<(), ToolkitError> {
    let dims = pixels.dimensions();
    let (width, height) = (dims.width(), dims.height());
    if width == 0 || height == 0 { return Err(err(ErrorKind::Render, "text tagset: invalid image")); }
    let has_alpha = pixels.has_alpha();
    let cap = || err(ErrorKind::Overflow, "text tagset: capacity");
    let rowstride = width.checked_mul(if has_alpha { 4 } else { 3 }).ok_or_else(cap)?;
    let length = usize::try_from(rowstride).ok()
        .and_then(|s| usize::try_from(height).ok().and_then(|h| s.checked_mul(h)))
        .and_then(|n| n.checked_add(PIXDATA_HEADER_BYTES))
        .ok_or_else(cap)?;
    let len_u32 = u32::try_from(length).map_err(|_| cap())?;
    w.section_header(TAGSET_PIXBUF_SECTION, length)?;
    for field in [PIXDATA_MAGIC, len_u32, PIXDATA_RAW_8 | if has_alpha { 2 } else { 1 }, rowstride, width, height] {
        w.bytes(&field.to_be_bytes());
    }
    for p in pixels.surface().pixels() {
        w.bytes(&[p.red, p.green, p.blue]);
        if has_alpha { w.bytes(&[p.alpha]); }
    }
    Ok(())
}

pub(crate) fn serialize_gtk_text_tagset(snapshot: &TextBufferSnapshot, range: Range<usize>) -> Result<Vec<u8>, ToolkitError> {
    if range.start > range.end || range.end > snapshot.character_count() {
        return Err(err(ErrorKind::InvalidArgument, "text tagset: invalid range"));
    }
    let tags = snapshot.tag_table().entries();
    let indices: BTreeMap<TextTagHandle, usize> = tags.iter().enumerate().map(|(i, e)| (e.handle, i)).collect();
    let lookup = |h| indices.get(&h).copied().ok_or_else(|| err(ErrorKind::InvalidArgument, "text tagset: invalid tag"));
    let mut events = Vec::with_capacity(snapshot.tag_intervals().len() * 2);
    for iv in snapshot.tag_intervals() {
        let (start, end) = (iv.range.start.max(range.start), iv.range.end.min(range.end));
        if start < end {
            let idx = lookup(iv.tag)?;
            events.push((start, true, idx));
            events.push((end, false, idx));
        }
    }
    events.sort_unstable();
    let (mut active, mut stack, mut event) = (BTreeSet::new(), TagsetOpenTags::new(tags.len()), 0);
    let mut images: Vec<Arc<ImagePixels>> = Vec::new();
    let objects = snapshot.embedded_objects();
    let mut object = objects.partition_point(|s| s.offset < range.start);
    let mut body = TagsetWriter::new();
    body.text("<text>");
    if range.is_empty() {
        for iv in snapshot.tag_intervals() {
            if iv.range.start <= range.start && range.start < iv.range.end { active.insert(lookup(iv.tag)?); }
        }
        stack.synchronize(&mut body, tags, &active)?;
    }
    for (offset, ch) in snapshot.text().chars().enumerate().skip(range.start).take(range.end - range.start) {
        if events.get(event).is_some_and(|c| c.0 == offset) {
            while let Some(&(_, add, tag)) = events.get(event).filter(|c| c.0 == offset) {
                if add { active.insert(tag); } else { active.remove(&tag); }
                event += 1;
            }
            stack.synchronize(&mut body, tags, &active)?;
        }
        if let Some(slot) = objects.get(object).filter(|s| s.offset == offset) {
            object += 1;
            if let TextEmbeddedObject::Image(pixels) = &slot.object {
                body.text(&format!("<pixbuf index=\"{}\" />", images.len()));
                images.push(pixels.clone());
                continue;
            }
        }
        body.character(ch)?;
    }
    for _ in &stack.opened { body.text("</apply_tag>"); }
    body.text("</text>\n</text_view_markup>\n");
    let mut table = TagsetWriter::new();
    table.text(" <text_view_markup>\n <tags>\n");
    for &idx in &stack.used { write_tag(&mut table, &tags[idx], stack.anonymous[idx])?; }
    table.text(" </tags>\n");
    let mut output = TagsetWriter::new();
    let contents_length = table.0.len().checked_add(body.0.len())
        .ok_or_else(|| err(ErrorKind::Overflow, "text tagset: capacity"))?;
    output.section_header(TAGSET_CONTENTS_SECTION, contents_length)?;
    output.bytes(&table.0);
    output.bytes(&body.0);
    for image in images { write_pixbuf(&mut output, &image)?; }
    Ok(output.0)
}
