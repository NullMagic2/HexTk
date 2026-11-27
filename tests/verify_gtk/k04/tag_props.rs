//! Module: hex_toolkit.tests.verify_gtk.k04.tag_props
//! Purpose: Sweep every GtkTextTag property (default, round trip with its -set flag, notify
//! names of a first and an equal second write) in four tag lifecycles, and the out-of-range
//! writes GObject refuses, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh tag "t" that is detached, in a buffer's table,
//! removed from it, or outlives its dropped buffer and table (probes/tag_props.out from
//! V/probes/gtk-k04/tag_props.c). Values print as the probe's show_tag.

use crate::gtk_k04_support::{locale_language, tag_value};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::text_attributes::{
    TextAttributeWrap, TextDirection, TextFontDescriptionValue, TextFontStretch, TextFontStyle,
    TextFontVariant, TextJustification, TextTabArray, TextTagValue, TextUnderline,
};
use hex_toolkit::{TextBuffer, TextTag};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/tag_props.out");
const KEY_FIELDS: usize = 2;
const PHASES: [&str; 4] = ["detached", "table", "removed", "dropped"];
const FULL: u16 = u16::MAX;

/// A tag in one lifecycle; the buffer is kept for the table phase only.
fn tag_in(phase: &str) -> (TextTag, Option<TextBuffer>) {
    let tag = TextTag::new(Some("t")).unwrap();
    if phase == "detached" {
        return (tag, None);
    }
    let buffer = TextBuffer::new();
    let handle = buffer.tag_table().add(&tag).unwrap();
    match phase {
        "removed" => buffer.tag_table().remove(handle).unwrap(),
        "dropped" => return (tag, None),
        _ => {}
    }
    (tag, Some(buffer))
}

fn rgba(red: f64, green: f64, blue: f64) -> TextTagValue {
    TextTagValue::Rgba(Some(GdkRgba::new(red, green, blue, 1.0)))
}

fn color(red: u16, green: u16, blue: u16) -> TextTagValue {
    TextTagValue::Color(Some(GdkColor {
        pixel: 0,
        red,
        green,
        blue,
    }))
}

fn words(value: &str) -> TextTagValue {
    TextTagValue::Text(Some(value.to_owned()))
}

/// The probe's set_sample value for the property.
fn sample(name: &str) -> TextTagValue {
    use TextTagValue as V;
    if name.ends_with("-set") {
        return V::Bool(true);
    }
    match name {
        "background" => words("red"),
        "foreground" => words("blue"),
        "paragraph-background" => words("yellow"),
        "background-gdk" => color(FULL, 0, 0),
        "foreground-gdk" => color(0, 0, FULL),
        "paragraph-background-gdk" => color(FULL, FULL, 0),
        "background-rgba" | "strikethrough-rgba" => rgba(1.0, 0.0, 0.0),
        "foreground-rgba" => rgba(0.0, 0.0, 1.0),
        "paragraph-background-rgba" | "underline-rgba" => rgba(0.0, 1.0, 0.0),
        "direction" => V::Direction(TextDirection::RightToLeft),
        "editable" | "fallback" => V::Bool(false),
        "font" => words("Sans Bold 12"),
        "font-desc" => V::FontDescription(Some(
            TextFontDescriptionValue::from_string("Serif 9").unwrap(),
        )),
        "family" => words("Monospace"),
        "style" => V::Style(TextFontStyle::Italic),
        "variant" => V::Variant(TextFontVariant::SmallCaps),
        "weight" => V::I32(700),
        "stretch" => V::Stretch(TextFontStretch::Condensed),
        "size" => V::I32(10240),
        "scale" => V::F64(1.5),
        "size-points" => V::F64(14.0),
        "justification" => V::Justification(TextJustification::Center),
        "language" => words("fr"),
        "left-margin" => V::I32(5),
        "right-margin" => V::I32(6),
        "indent" => V::I32(-3),
        "rise" => V::I32(2048),
        "pixels-above-lines" => V::I32(4),
        "pixels-below-lines" => V::I32(5),
        "pixels-inside-wrap" => V::I32(6),
        "underline" => V::Underline(TextUnderline::Double),
        "wrap-mode" => V::Wrap(TextAttributeWrap::Word),
        "tabs" => V::Tabs(Some(TextTabArray::new(true, &[10, 30]).unwrap())),
        "letter-spacing" => V::I32(3),
        "font-features" => words("liga=0"),
        _ => V::Bool(true),
    }
}

fn show(tag: &TextTag, name: &str) -> String {
    match tag.get_property(name) {
        Ok(value) => tag_value(&value),
        Err(_) => "wo".to_owned(),
    }
}

/// The -set companion of a value property, or "-" (none, or a -set property itself).
fn set_flag(tag: &TextTag, name: &str) -> String {
    let companion = format!("{name}-set");
    if name.ends_with("-set") || tag.get_property(&companion).is_err() {
        return "-".to_owned();
    }
    show(tag, &companion)
}

struct Recorder(Rc<RefCell<Vec<&'static str>>>);

impl Recorder {
    fn watch(tag: &TextTag) -> Self {
        let names = Rc::new(RefCell::new(Vec::new()));
        let log = names.clone();
        tag.connect_notify(None, move |event| log.borrow_mut().push(event.property))
            .unwrap();
        Self(names)
    }

    fn take(&self) -> String {
        format!(
            "[{}]",
            self.0.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
        )
    }
}

/// Every probe property whose base name (without -set) is in the group.
fn sweep_group(title: &str, group: &[&str]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    for phase in PHASES {
        for (key, want) in table.rows() {
            let Some(name) = key.strip_prefix(&format!("{phase}|")) else {
                continue;
            };
            if name.starts_with("bad:") || !group.contains(&name.trim_end_matches("-set")) {
                continue;
            }
            let (tag, _buffer) = tag_in(phase);
            let default = show(&tag, name);
            let notes = Recorder::watch(&tag);
            let _ = tag.set_property(name, sample(name));
            let after = format!("{} {}", show(&tag, name), set_flag(&tag, name));
            let first = notes.take();
            let _ = tag.set_property(name, sample(name));
            let got = format!("{default}|{after}|{first}|{}", notes.take());
            let mut want = want.to_owned();
            // The default language follows the locale: tag_props.c runs under LC_ALL=C.
            if name == "language" {
                let (_, rest) = want.split_once('|').unwrap();
                want = format!("{}|{rest}", locale_language());
            }
            sweep.check(name, phase, got, want);
        }
    }
    assert!(sweep.rows() > 0, "{title}: no probe rows");
    sweep.finish();
}

#[test]
fn text_tag_color_properties_round_trip_and_notify_like_gtk_in_every_tag_lifecycle() {
    sweep_group(
        "tag color properties",
        &[
            "background",
            "background-gdk",
            "background-rgba",
            "foreground",
            "foreground-gdk",
            "foreground-rgba",
            "paragraph-background",
            "paragraph-background-gdk",
            "paragraph-background-rgba",
            "underline-rgba",
            "strikethrough-rgba",
        ],
    );
}

#[test]
fn text_tag_font_properties_round_trip_and_notify_like_gtk_in_every_tag_lifecycle() {
    sweep_group(
        "tag font properties",
        &[
            "font",
            "font-desc",
            "family",
            "style",
            "variant",
            "weight",
            "stretch",
            "size",
            "scale",
            "size-points",
        ],
    );
}

#[test]
fn text_tag_paragraph_properties_round_trip_and_notify_like_gtk_in_every_tag_lifecycle() {
    sweep_group(
        "tag paragraph properties",
        &[
            "direction",
            "justification",
            "left-margin",
            "right-margin",
            "indent",
            "rise",
            "pixels-above-lines",
            "pixels-below-lines",
            "pixels-inside-wrap",
            "wrap-mode",
            "tabs",
            "accumulative-margin",
        ],
    );
}

#[test]
fn text_tag_flag_and_text_properties_round_trip_and_notify_like_gtk_in_every_tag_lifecycle() {
    sweep_group(
        "tag flag properties",
        &[
            "background-full-height",
            "editable",
            "invisible",
            "strikethrough",
            "underline",
            "fallback",
            "letter-spacing",
            "font-features",
            "language",
        ],
    );
}

/// The probe's out-of-range and malformed writes.
fn bad_value(name: &str) -> (&'static str, TextTagValue) {
    use TextTagValue as V;
    match name {
        "weight" => ("weight", V::I32(-1)),
        "size" => ("size", V::I32(-5)),
        "scale" => ("scale", V::F64(-1.0)),
        "size-points" => ("size-points", V::F64(-2.0)),
        "left-margin" => ("left-margin", V::I32(-1)),
        "right-margin" => ("right-margin", V::I32(-1)),
        "pixels-above-lines" => ("pixels-above-lines", V::I32(-1)),
        "pixels-below-lines" => ("pixels-below-lines", V::I32(-1)),
        "pixels-inside-wrap" => ("pixels-inside-wrap", V::I32(-1)),
        "letter-spacing" => ("letter-spacing", V::I32(-1)),
        "name" => ("name", words("other")),
        "foreground-set" => ("foreground", words("no-such-color")),
        "font" => ("font", V::Text(None)),
        "background-rgba" => ("background-rgba", V::Rgba(None)),
        "indent" => ("indent", words("x")),
        "font-desc" => ("font-desc", V::FontDescription(None)),
        "language" => ("language", V::Text(None)),
        other => panic!("no bad write for {other}"),
    }
}

#[test]
fn text_tag_out_of_range_and_malformed_writes_leave_the_tag_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("tag refused writes");
    for phase in PHASES {
        for (key, want) in table.rows() {
            let Some(name) = key
                .strip_prefix(&format!("{phase}|"))
                .and_then(|name| name.strip_prefix("bad:"))
            else {
                continue;
            };
            let (tag, _buffer) = tag_in(phase);
            let notes = Recorder::watch(&tag);
            let (property, value) = bad_value(name);
            let _ = tag.set_property(property, value);
            let got = format!("{}|{}", show(&tag, name), notes.take());
            sweep.check(name, phase, got.as_str(), want);
        }
    }
    sweep.finish();
}
