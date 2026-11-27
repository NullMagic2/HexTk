//! Module: hex_toolkit.tests.verify_gtk.k03.support
//! Purpose: Share the gtk-k03 value printers and entry placement of the entry, label and input
//! method sweeps.
//! Created: 2026-11-22
//! Architecture: Values print the way the k03 C probes print them (V/probes/gtk-k03/common.h
//! show_value: "true", "null", "%.3f", enum nicks, "0x%x" flags, "object"). Entries placed in a
//! phase are built lazily (Entry::new_lazy) like gtk_entry_new, whose buffer appears on first
//! use.

use crate::sweep::{Phase, Placed, Scene};
use hex_toolkit::entry::{Entry, EntryInputPurpose};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::widget_object::OwnedWidget;

pub fn text<T: AsRef<str>>(value: Option<T>) -> String {
    value.map_or("null".to_owned(), |value| value.as_ref().to_owned())
}

pub fn present<T>(value: Option<T>, name: &str) -> String {
    if value.is_some() { name } else { "null" }.to_owned()
}

pub fn fraction(value: f64) -> String {
    format!("{value:.3}")
}

/// A failed call prints "error"; the probes never print it, so such a row always differs.
pub fn or_error<T, E>(value: Result<T, E>, show: impl FnOnce(T) -> String) -> String {
    value.map_or("error".to_owned(), show)
}

pub fn purpose_nick(purpose: EntryInputPurpose) -> &'static str {
    match purpose {
        EntryInputPurpose::FreeForm => "free-form",
        EntryInputPurpose::Alpha => "alpha",
        EntryInputPurpose::Digits => "digits",
        EntryInputPurpose::Number => "number",
        EntryInputPurpose::Phone => "phone",
        EntryInputPurpose::Url => "url",
        EntryInputPurpose::Email => "email",
        EntryInputPurpose::Name => "name",
        EntryInputPurpose::Password => "password",
        EntryInputPurpose::Pin => "pin",
        EntryInputPurpose::Terminal => "terminal",
    }
}

pub fn shadow_nick(shadow: FrameShadowType) -> &'static str {
    match shadow {
        FrameShadowType::None => "none",
        FrameShadowType::In => "in",
        FrameShadowType::Out => "out",
        FrameShadowType::EtchedIn => "etched-in",
        FrameShadowType::EtchedOut => "etched-out",
    }
}

/// A lazily buffered entry (gtk_entry_new) placed in the phase.
pub fn placed_entry(scene: &Scene, phase: Phase) -> (Entry, Placed) {
    let entry = Entry::new_lazy().expect("the entry builds");
    let placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
    (entry, placed)
}
