//! Module: hex_toolkit.tests.verify_gtk.k03.label_methods
//! Purpose: Sweep the GtkLabel getters and setters through every phase and feed them the inputs
//! GTK 3.24 clamps or guards, comparing values and notify names.
//! Created: 2026-11-22
//! Architecture: Each member runs on a fresh label "a_bc" placed in the phase; boundary rows run
//! on an unrealized one (probes/label_methods.out from V/probes/gtk-k03/label_methods.c). Setters
//! run twice, so a setter that always notifies shows a second name. Layout offsets print
//! "placed" when mapped, "computed" otherwise and "untouched" when refused.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_label_props::{ellipsize_nick, justify_nick, wrap_nick};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::Entry;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{Label, LabelAttributes, LabelJustification, LabelLayout, LabelWrapMode};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/label_methods.out");
const KEY_FIELDS: usize = 2;
/// Destroyed rows under HexTk's terminal-destroy rule: no layout or offsets (no style left), and
/// every write refused with WidgetError::Destroyed, keeping the state and notifying nothing.
const DESTROYED_ROWS: [(&str, &str); 27] = [
    ("get_layout", "null |[]"),
    ("get_layout_offsets", "untouched|[]"),
    ("set_label", "a_bc|[]"),
    ("set_text", "a_bc a_bc|[]"),
    ("set_markup", "a_bc a_bc false|[]"),
    ("set_markup_with_mnemonic", "a_bc 16777215 false|[]"),
    ("set_text_with_mnemonic", "a_bc 16777215|[]"),
    ("set_use_markup", "false|[]"),
    ("set_use_underline", "false 16777215|[]"),
    ("set_pattern", "a_bc null|[]"),
    ("set_attributes", "null|[]"),
    ("get_current_uri", "null|[]"),
    ("set_track_visited_links", "true|[]"),
    ("set_mnemonic_widget", "other 0|[]"),
    ("set_selectable", "false false|[]"),
    ("select_region", "false 0 0|[]"),
    ("set_angle", "0.000|[]"),
    ("set_justify", "left|[]"),
    ("set_xalign", "0.500|[]"),
    ("set_yalign", "0.500|[]"),
    ("set_ellipsize", "none|[]"),
    ("set_line_wrap", "false|[]"),
    ("set_line_wrap_mode", "word|[]"),
    ("set_lines", "-1|[]"),
    ("set_width_chars", "-1|[]"),
    ("set_max_width_chars", "-1|[]"),
    ("set_single_line_mode", "false|[]"),
];

/// gtk_label_get_selection_bounds: zeros for a label that is not selectable, else the sorted
/// endpoints and whether they differ.
fn bounds(label: &Label) -> String {
    if !label.selectable() {
        return "false 0 0".to_owned();
    }
    let selection = label.selection();
    let (start, end) = (
        selection.cursor.min(selection.anchor),
        selection.cursor.max(selection.anchor),
    );
    format!("{} {start} {end}", start != end)
}

thread_local! {
    /// Mnemonic targets kept alive past their row: a finalized target notifies its label.
    static TARGETS: std::cell::RefCell<Vec<Entry>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn layout_text(layout: &LabelLayout) -> String {
    match layout {
        LabelLayout::Shaped(layout) => layout.text().to_owned(),
        LabelLayout::Itemized(layout) => layout.text().to_owned(),
    }
}

type Member = fn(&Label, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_label", |l, _| {
            let _ = l.set_label("x_y");
            let _ = l.set_label("x_y");
            l.label()
        }),
        ("set_text", |l, _| {
            let _ = l.set_text("plain");
            let _ = l.set_text("plain");
            format!("{} {}", l.label(), l.text())
        }),
        ("set_markup", |l, _| {
            let _ = l.set_markup("<b>m</b>");
            let _ = l.set_markup("<b>m</b>");
            format!("{} {} {}", l.label(), l.text(), l.use_markup())
        }),
        ("set_markup_with_mnemonic", |l, _| {
            let _ = l.set_markup_with_mnemonic("<i>_k</i>");
            format!("{} {} {}", l.text(), l.mnemonic_keyval(), l.use_underline())
        }),
        ("set_text_with_mnemonic", |l, _| {
            let _ = l.set_text_with_mnemonic("_go");
            let _ = l.set_text_with_mnemonic("_go");
            format!("{} {}", l.text(), l.mnemonic_keyval())
        }),
        ("set_use_markup", |l, _| {
            let _ = l.set_use_markup(true);
            let _ = l.set_use_markup(true);
            l.use_markup().to_string()
        }),
        ("set_use_underline", |l, _| {
            let _ = l.set_use_underline(true);
            let _ = l.set_use_underline(true);
            format!("{} {}", l.use_underline(), l.mnemonic_keyval())
        }),
        ("set_track_visited_links", |l, _| {
            let _ = l.set_track_visited_links(false);
            let _ = l.set_track_visited_links(false);
            l.track_visited_links().to_string()
        }),
        ("set_attributes", |l, _| {
            let attributes = LabelAttributes::new(&[]);
            let _ = l.set_attributes(Some(&attributes));
            let _ = l.set_attributes(Some(&attributes));
            if l.attributes().is_some() {
                "set"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_angle", |l, _| {
            let _ = l.set_angle(45.0);
            let _ = l.set_angle(45.0);
            format!("{:.3}", l.angle())
        }),
        ("set_xalign", |l, _| {
            let _ = l.set_xalign(0.75);
            let _ = l.set_xalign(0.75);
            format!("{:.3}", l.xalign())
        }),
        ("set_yalign", |l, _| {
            let _ = l.set_yalign(0.75);
            let _ = l.set_yalign(0.75);
            format!("{:.3}", l.yalign())
        }),
        ("set_justify", |l, _| {
            let _ = l.set_justify(LabelJustification::Right);
            let _ = l.set_justify(LabelJustification::Right);
            justify_nick(l.justify()).to_owned()
        }),
        ("set_ellipsize", |l, _| {
            let _ = l.set_ellipsize(TextEllipsizeMode::Middle);
            let _ = l.set_ellipsize(TextEllipsizeMode::Middle);
            ellipsize_nick(l.ellipsize()).to_owned()
        }),
        ("set_line_wrap", |l, _| {
            let _ = l.set_line_wrap(true);
            let _ = l.set_line_wrap(true);
            l.line_wrap().to_string()
        }),
        ("set_line_wrap_mode", |l, _| {
            let _ = l.set_line_wrap_mode(LabelWrapMode::WordCharacter);
            let _ = l.set_line_wrap_mode(LabelWrapMode::WordCharacter);
            wrap_nick(l.line_wrap_mode()).to_owned()
        }),
        ("set_lines", |l, _| {
            let _ = l.set_lines(2);
            let _ = l.set_lines(2);
            l.lines().to_string()
        }),
        ("set_width_chars", |l, _| {
            let _ = l.set_width_chars(4);
            let _ = l.set_width_chars(4);
            l.width_chars().to_string()
        }),
        ("set_max_width_chars", |l, _| {
            let _ = l.set_max_width_chars(6);
            let _ = l.set_max_width_chars(6);
            l.max_width_chars().to_string()
        }),
        ("set_single_line_mode", |l, _| {
            let _ = l.set_single_line_mode(true);
            let _ = l.set_single_line_mode(true);
            l.single_line_mode().to_string()
        }),
        ("set_selectable", |l, _| {
            let _ = l.set_selectable(true);
            let _ = l.set_selectable(true);
            format!("{} {}", l.selectable(), l.widget().can_focus())
        }),
        ("select_region", |l, notes| {
            let _ = l.set_selectable(true);
            notes.take();
            let _ = l.select_region(1, 3);
            bounds(l)
        }),
        ("select_region unselectable", |l, _| {
            let _ = l.select_region(1, 3);
            bounds(l)
        }),
        ("set_mnemonic_widget", |l, _| {
            let target = Entry::new_lazy().unwrap();
            let _ = l.set_mnemonic_widget(Some(&target.widget()));
            let _ = l.set_mnemonic_widget(Some(&target.widget()));
            let _ = target.widget().set_name(Some("k03-target"));
            let same = l
                .get_mnemonic_widget()
                .is_some_and(|widget| &*widget.get_name() == "k03-target");
            let same = if same { "same" } else { "other" };
            let labels = target.widget().list_mnemonic_labels().len();
            TARGETS.with(|targets| targets.borrow_mut().push(target));
            format!("{same} {labels}")
        }),
        ("get_mnemonic_keyval", |l, _| {
            l.mnemonic_keyval().to_string()
        }),
        ("set_pattern", |l, notes| {
            let _ = l.set_text("abcd");
            notes.take();
            let _ = l.set_pattern(Some("_ _"));
            let _ = l.set_pattern(Some("_ _"));
            let attributes = if l.attributes().is_some() {
                "set"
            } else {
                "null"
            };
            format!("{} {attributes}", l.text())
        }),
        ("get_current_uri", |l, notes| {
            let _ = l.set_markup("<a href=\"http://x\">x</a>");
            notes.take();
            l.get_current_uri().unwrap_or_else(|| "null".to_owned())
        }),
        ("get_layout", |l, _| match l.get_layout() {
            Ok(layout) => format!("layout {}", layout_text(&layout)),
            Err(_) => "null ".to_owned(),
        }),
        ("get_layout_offsets", |l, _| match l.get_layout_offsets() {
            Ok(_) if l.widget().get_mapped() => "placed".to_owned(),
            Ok(_) => "computed".to_owned(),
            Err(_) => "untouched".to_owned(),
        }),
    ]
}

fn boundaries() -> Vec<(&'static str, Member)> {
    vec![
        ("set_xalign low", |l, _| {
            let _ = l.set_xalign(-1.0);
            format!("{:.3}", l.xalign())
        }),
        ("set_yalign high", |l, _| {
            let _ = l.set_yalign(2.0);
            format!("{:.3}", l.yalign())
        }),
        ("set_angle high", |l, _| {
            let _ = l.set_angle(400.0);
            format!("{:.3}", l.angle())
        }),
        ("set_angle negative", |l, _| {
            let _ = l.set_angle(-10.0);
            format!("{:.3}", l.angle())
        }),
        ("set_angle 360", |l, _| {
            let _ = l.set_angle(360.0);
            format!("{:.3}", l.angle())
        }),
        ("set_lines negative", |l, _| {
            let _ = l.set_lines(-5);
            l.lines().to_string()
        }),
        ("set_width_chars negative", |l, _| {
            let _ = l.set_width_chars(-5);
            l.width_chars().to_string()
        }),
        ("set_max_width_chars negative", |l, _| {
            let _ = l.set_max_width_chars(-5);
            l.max_width_chars().to_string()
        }),
        ("select_region negative", |l, notes| {
            let _ = l.set_selectable(true);
            notes.take();
            let _ = l.select_region(-1, -1);
            bounds(l)
        }),
        ("select_region far", |l, notes| {
            let _ = l.set_selectable(true);
            notes.take();
            let _ = l.select_region(2, 100);
            bounds(l)
        }),
        ("select_region reversed", |l, notes| {
            let _ = l.set_selectable(true);
            notes.take();
            let _ = l.select_region(3, 1);
            bounds(l)
        }),
        ("set_markup malformed", |l, _| {
            let _ = l.set_markup("<b>bad");
            format!("[{}] [{}]", l.label(), l.text())
        }),
        ("set_text_with_mnemonic escaped", |l, _| {
            let _ = l.set_text_with_mnemonic("a__b");
            format!("{} {}", l.text(), l.mnemonic_keyval())
        }),
        ("set_mnemonic_widget null", |l, _| {
            let _ = l.set_mnemonic_widget(None);
            if l.get_mnemonic_widget().is_some() {
                "set"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_pattern null", |l, notes| {
            let _ = l.set_pattern(Some("__"));
            notes.take();
            let _ = l.set_pattern(None);
            if l.attributes().is_some() {
                "set"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_text empty", |l, _| {
            let _ = l.set_text("");
            format!("[{}] {}", l.text(), l.mnemonic_keyval())
        }),
        ("get_selection_bounds none", |l, _| bounds(l)),
        ("get_current_uri none", |l, _| {
            l.get_current_uri().unwrap_or_else(|| "null".to_owned())
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let label = Label::new("a_bc");
                let _placed = scene.place(&OwnedWidget::new(label.clone()), phase);
                let notes = Notes::watch(label.widget());
                let result = run(&label, &notes);
                let got = format!("{result}|{}", notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
                TARGETS.with(|targets| targets.borrow_mut().clear());
            }
        }
        sweep.finish();
    });
}

#[test]
fn label_text_markup_and_mnemonic_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "label text members",
        &[
            "set_label",
            "set_text",
            "set_markup",
            "set_use_markup",
            "set_pattern",
            "get_current_uri",
        ],
    );
}

#[test]
fn label_mnemonic_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "label mnemonic members",
        &[
            "set_markup_with_mnemonic",
            "set_text_with_mnemonic",
            "set_use_underline",
            "set_track_visited_links",
            "set_mnemonic_widget",
            "get_mnemonic_keyval",
        ],
    );
}

#[test]
fn label_layout_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "label layout members",
        &[
            "set_attributes",
            "set_angle",
            "set_xalign",
            "set_yalign",
            "set_justify",
            "get_layout",
            "get_layout_offsets",
        ],
    );
}

#[test]
fn label_wrapping_and_width_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "label wrapping members",
        &[
            "set_ellipsize",
            "set_line_wrap",
            "set_line_wrap_mode",
            "set_lines",
            "set_width_chars",
            "set_max_width_chars",
            "set_single_line_mode",
        ],
    );
}

#[test]
fn label_selection_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "label selection members",
        &[
            "set_selectable",
            "select_region",
            "select_region unselectable",
        ],
    );
}

#[test]
fn label_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("label boundaries");
        for (name, run) in boundaries() {
            let label = Label::new("a_bc");
            let notes = Notes::watch(label.widget());
            let result = run(&label, &notes);
            let got = format!("{result}|{}", notes.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        sweep.finish();
    });
}
