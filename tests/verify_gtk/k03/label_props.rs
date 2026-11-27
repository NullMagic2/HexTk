//! Module: hex_toolkit.tests.verify_gtk.k03.label_props
//! Purpose: Sweep the GtkLabel properties (default, round trip, notify once on change and none
//! on an equal write) and the read-only endpoint and mnemonic properties through every phase,
//! against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each property runs on a fresh label "a_bc" placed in the phase, read, written
//! through Label::set_property, read back and written again (probes/label_props.out from
//! V/probes/gtk-k03/label_props.c). Rows print the probe's show_value forms.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::fraction;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::Entry;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{
    Label, LabelAttributes, LabelJustification, LabelMnemonicTarget, LabelPropertyValue,
    LabelWrapMode,
};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/label_props.out");
const KEY_FIELDS: usize = 2;
const SAMPLE_WIDTH: i32 = 7;
const SAMPLE_LINES: i32 = 3;

/// Destroyed row under HexTk's terminal-destroy rule: every write is refused, so GTK's default
/// (first field of "default|after|first|second") reads before and after and nothing notifies.
fn terminal_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

/// Destroyed endpoint row under the same rule: the read-only properties stay at GTK's initial
/// destroyed reading (values only) and nothing notifies.
fn terminal_endpoints(initial: &str) -> String {
    let values = initial.split('|').next().unwrap_or_default();
    format!("{values}|[]")
}

pub fn ellipsize_nick(mode: TextEllipsizeMode) -> &'static str {
    match mode {
        TextEllipsizeMode::None => "none",
        TextEllipsizeMode::Start => "start",
        TextEllipsizeMode::Middle => "middle",
        TextEllipsizeMode::End => "end",
    }
}

pub fn justify_nick(justify: LabelJustification) -> &'static str {
    match justify {
        LabelJustification::Left => "left",
        LabelJustification::Right => "right",
        LabelJustification::Center => "center",
        LabelJustification::Fill => "fill",
    }
}

pub fn wrap_nick(mode: LabelWrapMode) -> &'static str {
    match mode {
        LabelWrapMode::Word => "word",
        LabelWrapMode::Character => "char",
        LabelWrapMode::WordCharacter => "word-char",
    }
}

fn show(value: Option<LabelPropertyValue>) -> String {
    use LabelPropertyValue as V;
    let Some(value) = value else {
        return "missing".to_owned();
    };
    match value {
        V::MnemonicWidget(target) => if target.widget().is_some() {
            "object"
        } else {
            "null"
        }
        .to_owned(),
        V::Text(text) => text,
        V::Bool(value) => value.to_string(),
        V::Number(value) => value.to_string(),
        V::Fraction(value) => fraction(f64::from(value)),
        V::Angle(value) => fraction(value),
        V::Pattern(value) => value.unwrap_or_else(|| "null".to_owned()),
        V::Attributes(value) => if value.is_some() { "boxed" } else { "null" }.to_owned(),
        V::Keyval(value) => value.to_string(),
        V::WrapMode(mode) => wrap_nick(mode).to_owned(),
        V::Justification(justify) => justify_nick(justify).to_owned(),
        V::Ellipsize(mode) => ellipsize_nick(mode).to_owned(),
    }
}

type Sample = fn(&Entry) -> LabelPropertyValue;

fn rows() -> Vec<(&'static str, Sample)> {
    use LabelPropertyValue as V;
    vec![
        ("angle", |_| V::Angle(90.0)),
        ("attributes", |_| {
            V::Attributes(Some(LabelAttributes::new(&[])))
        }),
        ("ellipsize", |_| V::Ellipsize(TextEllipsizeMode::End)),
        ("justify", |_| V::Justification(LabelJustification::Center)),
        ("label", |_| V::Text("x_yz".to_owned())),
        ("lines", |_| V::Number(SAMPLE_LINES)),
        ("max-width-chars", |_| V::Number(SAMPLE_WIDTH)),
        ("mnemonic-widget", |target| {
            V::MnemonicWidget(LabelMnemonicTarget::new(Some(&target.widget())))
        }),
        ("selectable", |_| V::Bool(true)),
        ("single-line-mode", |_| V::Bool(true)),
        ("track-visited-links", |_| V::Bool(true)),
        ("use-markup", |_| V::Bool(true)),
        ("use-underline", |_| V::Bool(true)),
        ("width-chars", |_| V::Number(SAMPLE_WIDTH)),
        ("wrap", |_| V::Bool(true)),
        ("wrap-mode", |_| V::WrapMode(LabelWrapMode::Character)),
        ("xalign", |_| V::Fraction(0.25)),
        ("yalign", |_| V::Fraction(0.25)),
    ]
}

fn sweep_properties(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, sample) in rows().into_iter().filter(|(n, _)| names.contains(n)) {
                let label = Label::new("a_bc");
                let target = Entry::new_lazy().unwrap();
                let _placed = scene.place(&OwnedWidget::new(label.clone()), phase);
                let notes = Notes::watch(label.widget());
                let default = show(label.property(name));
                let value = sample(&target);
                let _ = label.set_property(name, value.clone());
                let after = show(label.property(name));
                let first = notes.take();
                let _ = label.set_property(name, value);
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
fn label_text_and_markup_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "label text properties",
        &["label", "use-markup", "use-underline", "attributes"],
    );
}

#[test]
fn label_link_mnemonic_and_selection_properties_round_trip_and_notify_like_gtk() {
    sweep_properties(
        "label link properties",
        &["track-visited-links", "mnemonic-widget", "selectable"],
    );
}

#[test]
fn label_layout_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "label layout properties",
        &["angle", "ellipsize", "justify", "xalign", "yalign"],
    );
}

#[test]
fn label_width_and_wrapping_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "label wrapping properties",
        &[
            "lines",
            "max-width-chars",
            "width-chars",
            "single-line-mode",
            "wrap",
            "wrap-mode",
        ],
    );
}

#[test]
fn label_endpoint_and_mnemonic_properties_follow_edits_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("label read-only properties");
        for phase in Phase::ALL {
            let label = Label::new_with_mnemonic("a_bcd").unwrap();
            let _ = label.set_selectable(true);
            let _placed = scene.place(&OwnedWidget::new(label.clone()), phase);
            let notes = Notes::watch(label.widget());
            let read = |step: &str| {
                let values = ["cursor-position", "selection-bound", "mnemonic-keyval"]
                    .map(|name| show(label.property(name)))
                    .join(" ");
                let got = format!("{values}|{}", notes.take());
                let mut want = table
                    .want(&format!("{}|ro:{step}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed && step != "initial" {
                    want = terminal_endpoints(table.want("destroyed|ro:initial"));
                }
                (got, want)
            };
            let mut steps = vec![("initial", read("initial"))];
            let _ = label.select_region(1, 3);
            steps.push(("select_region", read("select_region")));
            let _ = label.set_text_with_mnemonic("_xy");
            steps.push(("set_text_with_mnemonic", read("set_text_with_mnemonic")));
            let _ = label.set_selectable(false);
            steps.push(("unselectable", read("unselectable")));
            for (step, (got, want)) in steps {
                sweep.check(step, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}
