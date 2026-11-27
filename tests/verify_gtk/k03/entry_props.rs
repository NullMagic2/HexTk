//! Module: hex_toolkit.tests.verify_gtk.k03.entry_props
//! Purpose: Sweep the GtkEntry properties (default, round trip, notify once on change and
//! none on an equal write) and the read-only endpoint properties through every phase, against
//! GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each property runs on a fresh lazily buffered entry placed in the phase, read,
//! written through Entry::set_property, read back and written again (probes/entry_props.out
//! from V/probes/gtk-k03/entry_props.c). Rows print the probe's show_value forms.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::{fraction, placed_entry, present, purpose_nick, shadow_nick, text};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::editable::EditableBuffer;
use hex_toolkit::entry::{
    Entry, EntryInputHints, EntryInputPurpose, EntryProperty, EntryPropertyValue,
};
use hex_toolkit::entry_completion::EntryCompletion;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::text_attributes::{TextTabArray, TextTagStyle};
use hex_toolkit::widget::{LabelAttribute, LabelAttributes};
use hex_toolkit::widget_layout::Border;

const TABLE: &str = include_str!("probes/entry_props.out");
/// The same probe on the installed fonts (V/probes/gtk-k03/probe-sysfonts.sh): an entry outside
/// the fixture toplevel (never placed, or destroyed and so unparented) resolves the system fonts.
const SYSTEM_FONTS: &str = include_str!("probes/entry_props.sysfonts.out");
/// Rows whose default invisible character comes from the fonts of an entry outside the fixture
/// (a destroyed entry keeps the character it found while placed).
const SYSTEM_FONT_ROWS: [(Phase, &str); 1] = [(Phase::Unrealized, "invisible-char")];
const KEY_FIELDS: usize = 2;
const SAMPLE_WIDTH: i32 = 7;
const SAMPLE_LENGTH: i32 = 5;
/// Destroyed endpoint row under HexTk's terminal-destroy rule: the destroyed entry refuses
/// set_text, so the endpoints stay at zero and nothing notifies (GTK's disposed entry takes it).
const DESTROYED_SET_TEXT_ROW: &str = "0 0 0 0|[]";

/// Destroyed row (terminal destroy): every property write is refused, so GTK's default (first
/// field) reads before and after and nothing notifies; GTK's disposed entry commits.
fn terminal_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

fn show(value: EntryPropertyValue) -> String {
    use EntryPropertyValue as V;
    match value {
        V::Attributes(value) => present(value, "boxed"),
        V::Tabs(value) => value.map_or("null".to_owned(), |tabs| {
            format!("tabs {}", tabs.positions.len())
        }),
        V::Completion(value) => present(value, "object"),
        V::Buffer(value) => present(value, "object"),
        V::ActivatesDefault(value)
        | V::CapsLockWarning(value)
        | V::Editable(value)
        | V::ShowEmojiIcon(value)
        | V::EnableEmojiCompletion(value)
        | V::HasFrame(value)
        | V::InvisibleCharSet(value)
        | V::OverwriteMode(value)
        | V::PopulateAll(value)
        | V::TruncateMultiline(value)
        | V::Visibility(value) => value.to_string(),
        V::CursorPosition(value) | V::SelectionBound(value) | V::TextLength(value) => {
            value.to_string()
        }
        V::ScrollOffset(value)
        | V::MaxLength(value)
        | V::MaxWidthChars(value)
        | V::WidthChars(value) => value.to_string(),
        V::InnerBorder(value) => value.map_or("null".to_owned(), |b| {
            format!("{},{},{},{}", b.left, b.right, b.top, b.bottom)
        }),
        V::InputHints(value) => format!("0x{:x}", value.bits()),
        V::InputPurpose(value) => purpose_nick(value).to_owned(),
        V::ImModule(value) | V::PlaceholderText(value) => text(value),
        V::InvisibleChar(value) => u32::from(value).to_string(),
        V::ProgressFraction(value) | V::ProgressPulseStep(value) => fraction(value),
        V::ShadowType(value) => shadow_nick(value).to_owned(),
        V::Text(value) => value,
        V::Xalign(value) => fraction(f64::from(value)),
    }
}

fn read(entry: &Entry, property: EntryProperty) -> String {
    entry.property(property).map_or("error".to_owned(), show)
}

type Sample = fn() -> EntryPropertyValue;

fn rows() -> Vec<(&'static str, EntryProperty, Sample)> {
    use EntryProperty as P;
    use EntryPropertyValue as V;
    vec![
        ("activates-default", P::ActivatesDefault, || {
            V::ActivatesDefault(true)
        }),
        ("attributes", P::Attributes, || {
            V::Attributes(Some(LabelAttributes::new(&[LabelAttribute {
                start_byte: 0,
                end_byte: usize::MAX,
                style: TextTagStyle::default(),
            }])))
        }),
        ("buffer", P::Buffer, || {
            V::Buffer(Some(EditableBuffer::new("buf").unwrap()))
        }),
        ("caps-lock-warning", P::CapsLockWarning, || {
            V::CapsLockWarning(false)
        }),
        ("completion", P::Completion, || {
            V::Completion(Some(EntryCompletion::new().unwrap()))
        }),
        ("editable", P::Editable, || V::Editable(false)),
        ("enable-emoji-completion", P::EnableEmojiCompletion, || {
            V::EnableEmojiCompletion(true)
        }),
        ("has-frame", P::HasFrame, || V::HasFrame(false)),
        ("im-module", P::ImModule, || {
            V::ImModule(Some("gtk-im-context-simple".to_owned()))
        }),
        ("inner-border", P::InnerBorder, || {
            V::InnerBorder(Some(Border {
                left: 1,
                right: 2,
                top: 3,
                bottom: 4,
            }))
        }),
        ("input-hints", P::InputHints, || {
            V::InputHints(EntryInputHints::SPELLCHECK | EntryInputHints::LOWERCASE)
        }),
        ("input-purpose", P::InputPurpose, || {
            V::InputPurpose(EntryInputPurpose::Digits)
        }),
        ("invisible-char", P::InvisibleChar, || V::InvisibleChar('*')),
        ("invisible-char-set", P::InvisibleCharSet, || {
            V::InvisibleCharSet(true)
        }),
        ("max-length", P::MaxLength, || V::MaxLength(SAMPLE_LENGTH)),
        ("max-width-chars", P::MaxWidthChars, || {
            V::MaxWidthChars(SAMPLE_WIDTH)
        }),
        ("overwrite-mode", P::OverwriteMode, || {
            V::OverwriteMode(true)
        }),
        ("placeholder-text", P::PlaceholderText, || {
            V::PlaceholderText(Some("hint".to_owned()))
        }),
        ("populate-all", P::PopulateAll, || V::PopulateAll(true)),
        ("progress-fraction", P::ProgressFraction, || {
            V::ProgressFraction(0.5)
        }),
        ("progress-pulse-step", P::ProgressPulseStep, || {
            V::ProgressPulseStep(0.25)
        }),
        ("shadow-type", P::ShadowType, || {
            V::ShadowType(FrameShadowType::EtchedIn)
        }),
        ("show-emoji-icon", P::ShowEmojiIcon, || {
            V::ShowEmojiIcon(true)
        }),
        ("tabs", P::Tabs, || {
            V::Tabs(Some(TextTabArray::new(true, &[0, 0]).unwrap()))
        }),
        ("text", P::Text, || V::Text("abc".to_owned())),
        ("truncate-multiline", P::TruncateMultiline, || {
            V::TruncateMultiline(true)
        }),
        ("visibility", P::Visibility, || V::Visibility(false)),
        ("width-chars", P::WidthChars, || V::WidthChars(SAMPLE_WIDTH)),
        ("xalign", P::Xalign, || V::Xalign(0.5)),
    ]
}

fn sweep_properties(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let system = ProbeTable::parse(SYSTEM_FONTS, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, property, sample) in rows().into_iter().filter(|(n, ..)| names.contains(n)) {
                let (entry, _placed) = placed_entry(&scene, phase);
                let notes = Notes::watch(&entry.widget());
                let default = read(&entry, property);
                let value = sample();
                let _ = entry.set_property(value.clone());
                let after = read(&entry, property);
                let first = notes.take();
                let _ = entry.set_property(value);
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let key = format!("{}|{name}", phase.label());
                let fonts = SYSTEM_FONT_ROWS.contains(&(phase, name));
                let mut want = if fonts {
                    system.want(&key).to_owned()
                } else {
                    table.want(&key).to_owned()
                };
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
fn entry_text_and_buffer_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties("entry text properties", &["buffer", "text", "max-length"]);
}

#[test]
fn entry_editing_mode_and_attribute_properties_round_trip_and_notify_like_gtk() {
    sweep_properties(
        "entry editing properties",
        &[
            "editable",
            "overwrite-mode",
            "truncate-multiline",
            "attributes",
            "tabs",
        ],
    );
}

#[test]
fn entry_display_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "entry display properties",
        &[
            "has-frame",
            "inner-border",
            "shadow-type",
            "width-chars",
            "max-width-chars",
            "xalign",
        ],
    );
}

#[test]
fn entry_masking_and_progress_properties_round_trip_and_notify_like_gtk() {
    sweep_properties(
        "entry masking properties",
        &[
            "placeholder-text",
            "visibility",
            "invisible-char",
            "invisible-char-set",
            "progress-fraction",
            "progress-pulse-step",
        ],
    );
}

#[test]
fn entry_input_and_behaviour_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "entry input properties",
        &[
            "im-module",
            "input-hints",
            "input-purpose",
            "caps-lock-warning",
        ],
    );
}

#[test]
fn entry_activation_completion_and_emoji_properties_round_trip_and_notify_like_gtk() {
    sweep_properties(
        "entry behaviour properties",
        &[
            "activates-default",
            "completion",
            "enable-emoji-completion",
            "show-emoji-icon",
            "populate-all",
        ],
    );
}

#[test]
fn entry_endpoint_properties_follow_selection_and_text_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry read-only properties");
        let endpoints = |entry: &Entry| {
            [
                EntryProperty::CursorPosition,
                EntryProperty::SelectionBound,
                EntryProperty::ScrollOffset,
                EntryProperty::TextLength,
            ]
            .map(|property| read(entry, property))
            .join(" ")
        };
        for phase in Phase::ALL {
            let entry = Entry::new_lazy().expect("the entry builds");
            let _ = entry.set_text("abcd");
            let _placed = scene.place(
                &hex_toolkit::widget_object::OwnedWidget::new(entry.clone()),
                phase,
            );
            let notes = Notes::watch(&entry.widget());
            entry.editable().select_region(1, Some(3));
            let got = format!("{}|{}", endpoints(&entry), notes.take());
            let want = table.want(&format!("{}|ro:select_region", phase.label()));
            sweep.check("select_region", phase.label(), got.as_str(), want);
            let _ = entry.set_text("xy");
            let got = format!("{}|{}", endpoints(&entry), notes.take());
            let mut want = table.want(&format!("{}|ro:set_text", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_SET_TEXT_ROW;
            }
            sweep.check("set_text", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}
