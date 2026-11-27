//! Module: hex_toolkit.tests.verify_gtk.k04.view_props
//! Purpose: Sweep the GtkTextView properties (default, round trip, notify once on change and
//! none on an equal write) and the negative pixel and margin writes GObject refuses, in every
//! widget phase, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh TextView placed in the phase (probes/view_props.out
//! from V/probes/gtk-k04/view_props.c), read, written through TextView::set_property, read back
//! and written again. A destroyed view refuses every write under HexTk's terminal-destroy rule.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::purpose_nick;
use crate::gtk_k04_support::{justification_nick, wrap_nick};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::TextBuffer;
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::text_attributes::{TextAttributeWrap, TextJustification, TextTabArray};
use hex_toolkit::text_view::{TextView, TextViewPropertyValue};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/view_props.out");
const SAMPLE_PIXELS: i32 = 7;
const SAMPLE_INDENT: i32 = -4;
const REFUSED_PIXELS: i32 = -2;

pub fn show(value: Option<TextViewPropertyValue>) -> String {
    use TextViewPropertyValue as V;
    let Some(value) = value else {
        return "missing".to_owned();
    };
    match value {
        V::Buffer(buffer) => if buffer.is_some() { "object" } else { "null" }.to_owned(),
        V::Bool(value) => value.to_string(),
        V::Number(value) => value.to_string(),
        V::Wrap(mode) => wrap_nick(mode).to_owned(),
        V::Justification(value) => justification_nick(value).to_owned(),
        V::Tabs(tabs) => tabs.map_or("null".to_owned(), |t| format!("tabs {}", t.positions.len())),
        V::Purpose(value) => purpose_nick(value).to_owned(),
        V::Hints(value) => format!("0x{:x}", value.bits()),
        V::ImModule(value) => value.unwrap_or_else(|| "null".to_owned()),
        V::Adjustment(value) => if value.is_some() { "object" } else { "null" }.to_owned(),
        V::ScrollPolicy(_) => "policy".to_owned(),
    }
}

fn sample(name: &str, buffer: &TextBuffer) -> TextViewPropertyValue {
    use TextViewPropertyValue as V;
    match name {
        "buffer" => V::Buffer(Some(buffer.clone())),
        "im-module" => V::ImModule(Some("gtk-im-context-simple".to_owned())),
        "input-hints" => V::Hints(EntryInputHints::SPELLCHECK),
        "input-purpose" => V::Purpose(EntryInputPurpose::Digits),
        "justification" => V::Justification(TextJustification::Right),
        "wrap-mode" => V::Wrap(TextAttributeWrap::WordCharacter),
        "tabs" => V::Tabs(Some(TextTabArray::new(true, &[24]).unwrap())),
        "accepts-tab" | "cursor-visible" | "editable" => V::Bool(false),
        "monospace" | "overwrite" | "populate-all" => V::Bool(true),
        "indent" => V::Number(SAMPLE_INDENT),
        _ => V::Number(SAMPLE_PIXELS),
    }
}

/// Destroyed row under HexTk's terminal-destroy rule: every write is refused, so GTK's default
/// (first field of "default|after|first|second") reads before and after and nothing notifies.
fn terminal_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

fn sweep_properties(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let other = TextBuffer::new();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in names {
                let view = TextView::new().unwrap();
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                let default = show(view.property(name));
                let notes = Notes::watch(&view.widget());
                let _ = view.set_property(name, sample(name, &other));
                let after = show(view.property(name));
                let first = notes.take();
                let _ = view.set_property(name, sample(name, &other));
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Destroyed {
                    want = terminal_row(&want);
                }
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_margin_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "view margin properties",
        &[
            "bottom-margin",
            "left-margin",
            "right-margin",
            "top-margin",
            "indent",
        ],
    );
}

#[test]
fn text_view_paragraph_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "view paragraph properties",
        &[
            "pixels-above-lines",
            "pixels-below-lines",
            "pixels-inside-wrap",
            "justification",
            "wrap-mode",
            "tabs",
        ],
    );
}

#[test]
fn text_view_editing_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "view editing properties",
        &[
            "accepts-tab",
            "cursor-visible",
            "editable",
            "monospace",
            "overwrite",
            "populate-all",
            "buffer",
        ],
    );
}

#[test]
fn text_view_input_method_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "view input properties",
        &["im-module", "input-hints", "input-purpose"],
    );
}

#[test]
fn text_view_negative_pixel_and_margin_writes_are_refused_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("view refused writes");
        for phase in Phase::ALL {
            for (key, want) in table.rows() {
                let Some(name) = key
                    .strip_prefix(&format!("{}|bad:", phase.label()))
                    .and_then(|name| SAMPLE_NAMES.iter().find(|n| **n == name))
                else {
                    continue;
                };
                let view = TextView::new().unwrap();
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                let notes = Notes::watch(&view.widget());
                let refused = view
                    .set_property(name, TextViewPropertyValue::Number(REFUSED_PIXELS))
                    .is_err();
                let got = format!("{}|{}", show(view.property(name)), notes.take());
                sweep.check(name, phase.label(), got.as_str(), want);
                sweep.check(name, "typed refusal", refused, true);
            }
        }
        sweep.finish();
    });
}

const SAMPLE_NAMES: [&str; 7] = [
    "bottom-margin",
    "left-margin",
    "right-margin",
    "top-margin",
    "pixels-above-lines",
    "pixels-below-lines",
    "pixels-inside-wrap",
];
