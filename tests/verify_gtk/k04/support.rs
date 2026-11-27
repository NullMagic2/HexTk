//! Module: hex_toolkit.tests.verify_gtk.k04.support
//! Purpose: Share the gtk-k04 value printers of the text tag, iterator, buffer and view sweeps.
//! Created: 2026-11-22
//! Architecture: Values print the way the k04 C probes print them (V/probes/gtk-k04/*.c and
//! common.h show_value): "true", "null", "%.3f", enum nicks, colors as components, font
//! descriptions as desc[...]. A refused call prints "refused" wherever GTK's probe printed
//! "refused" for a call it rejected with a critical.

use hex_toolkit::text_attributes::{
    TextAttributeWrap, TextDirection, TextFontStretch, TextFontStyle, TextFontVariant,
    TextJustification, TextTagValue, TextUnderline,
};

use crate::sweep::ProbeTable;

const LOCALE: &str = include_str!("probes/tag_language.out");

/// GTK's default language under the runner's LANG (probes/tag_language.out, run by
/// probe-locale.sh); the other probes run under LC_ALL=C, where it is "c".
pub fn locale_language() -> String {
    let row = ProbeTable::parse(LOCALE, 1).want("locale").to_owned();
    let fields: Vec<&str> = row.split('|').collect();
    let lang = std::env::var("LANG").unwrap_or_default();
    assert_eq!(
        lang, fields[0],
        "the runner's LANG differs from the locale probe's"
    );
    fields[1].to_owned()
}

/// The probe rows whose first field is the prefix (tables mix rows of several key widths).
pub fn section(table: &str, prefix: &str) -> String {
    let head = format!("{prefix}|");
    table
        .lines()
        .filter(|line| line.starts_with(&head))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn text<T: AsRef<str>>(value: Option<T>) -> String {
    value.map_or("null".to_owned(), |value| value.as_ref().to_owned())
}

pub fn fraction(value: f64) -> String {
    format!("{value:.3}")
}

pub fn flag(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

pub fn direction_nick(value: TextDirection) -> &'static str {
    match value {
        TextDirection::None => "none",
        TextDirection::LeftToRight => "ltr",
        TextDirection::RightToLeft => "rtl",
    }
}

pub fn justification_nick(value: TextJustification) -> &'static str {
    match value {
        TextJustification::Left => "left",
        TextJustification::Right => "right",
        TextJustification::Center => "center",
        TextJustification::Fill => "fill",
    }
}

pub fn wrap_nick(value: TextAttributeWrap) -> &'static str {
    match value {
        TextAttributeWrap::None => "none",
        TextAttributeWrap::Character => "char",
        TextAttributeWrap::Word => "word",
        TextAttributeWrap::WordCharacter => "word-char",
    }
}

fn style_nick(value: TextFontStyle) -> String {
    match value {
        TextFontStyle::Normal => "normal".to_owned(),
        TextFontStyle::Oblique => "oblique".to_owned(),
        TextFontStyle::Italic => "italic".to_owned(),
        TextFontStyle::Other(raw) => raw.to_string(),
    }
}

fn variant_nick(value: TextFontVariant) -> String {
    match value {
        TextFontVariant::Normal => "normal".to_owned(),
        TextFontVariant::SmallCaps => "small-caps".to_owned(),
        TextFontVariant::AllSmallCaps => "all-small-caps".to_owned(),
        TextFontVariant::PetiteCaps => "petite-caps".to_owned(),
        TextFontVariant::AllPetiteCaps => "all-petite-caps".to_owned(),
        TextFontVariant::Unicase => "unicase".to_owned(),
        TextFontVariant::TitleCaps => "title-caps".to_owned(),
        TextFontVariant::Other(raw) => raw.to_string(),
    }
}

fn stretch_nick(value: TextFontStretch) -> String {
    match value {
        TextFontStretch::UltraCondensed => "ultra-condensed".to_owned(),
        TextFontStretch::ExtraCondensed => "extra-condensed".to_owned(),
        TextFontStretch::Condensed => "condensed".to_owned(),
        TextFontStretch::SemiCondensed => "semi-condensed".to_owned(),
        TextFontStretch::Normal => "normal".to_owned(),
        TextFontStretch::SemiExpanded => "semi-expanded".to_owned(),
        TextFontStretch::Expanded => "expanded".to_owned(),
        TextFontStretch::ExtraExpanded => "extra-expanded".to_owned(),
        TextFontStretch::UltraExpanded => "ultra-expanded".to_owned(),
        TextFontStretch::Other(raw) => raw.to_string(),
    }
}

fn underline_nick(value: TextUnderline) -> &'static str {
    match value {
        TextUnderline::None => "none",
        TextUnderline::Single => "single",
        TextUnderline::Double => "double",
        TextUnderline::Low => "low",
        TextUnderline::Error => "error",
        TextUnderline::SingleLine => "single-line",
        TextUnderline::DoubleLine => "double-line",
        TextUnderline::ErrorLine => "error-line",
    }
}

/// A tag property value in the probe's show_tag form.
pub fn tag_value(value: &TextTagValue) -> String {
    use TextTagValue as V;
    match value {
        V::Bool(value) => flag(*value).to_owned(),
        V::I32(value) => value.to_string(),
        V::F64(value) => fraction(*value),
        V::Text(value) => text(value.as_deref()),
        V::Rgba(value) => value.map_or("null".to_owned(), |c| {
            format!("{:.3},{:.3},{:.3},{:.3}", c.red, c.green, c.blue, c.alpha)
        }),
        V::Color(value) => value.map_or("null".to_owned(), |c| {
            format!("{},{},{}", c.red, c.green, c.blue)
        }),
        V::Font(value) => value
            .as_ref()
            .map_or("null".to_owned(), |_| "font".to_owned()),
        V::FontDescription(value) => value.as_ref().map_or("null".to_owned(), |d| {
            format!("desc[{}]", d.to_description_string())
        }),
        V::Tabs(value) => value.as_ref().map_or("null".to_owned(), |tabs| {
            format!("tabs {}", tabs.positions.len())
        }),
        V::Direction(value) => direction_nick(*value).to_owned(),
        V::Justification(value) => justification_nick(*value).to_owned(),
        V::Style(value) => style_nick(*value),
        V::Variant(value) => variant_nick(*value),
        V::Stretch(value) => stretch_nick(*value),
        V::Underline(value) => underline_nick(*value).to_owned(),
        V::Wrap(value) => wrap_nick(*value).to_owned(),
    }
}
