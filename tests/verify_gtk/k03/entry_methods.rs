//! Module: hex_toolkit.tests.verify_gtk.k03.entry_methods
//! Purpose: Sweep the GtkEntry getters and setters through every phase against GTK 3.24: the
//! returned values, the state change and the notify names of each call.
//! Created: 2026-11-22
//! Architecture: Each member runs on a fresh lazily buffered entry placed in the phase
//! (probes/entry_methods.out from V/probes/gtk-k03/entry_methods.c). Geometry prints "sized" or
//! "empty", since theme metrics differ. Setters run twice where GTK's probe does, so an equal
//! write that notifies shows up as a second name.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::{or_error, placed_entry};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::GdkRectangle;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::editable::EditableBuffer;
use hex_toolkit::entry::{Entry, EntryIconPosition, EntryInputHints, EntryInputPurpose};
use hex_toolkit::entry_completion::EntryCompletion;
use hex_toolkit::text_attributes::TextTabArray;
use hex_toolkit::widget::LabelAttributes;
use hex_toolkit::widget_layout::Border;

const TABLE: &str = include_str!("probes/entry_methods.out");
/// The same probe on the installed fonts (V/probes/gtk-k03/probe-sysfonts.sh): an entry outside
/// the fixture toplevel (never placed, or destroyed and so unparented) resolves the system fonts.
const SYSTEM_FONTS: &str = include_str!("probes/entry_methods.sysfonts.out");
/// Rows whose invisible character comes from the fonts of an entry outside the fixture (the
/// destroyed row is a terminal row below).
const SYSTEM_FONT_ROWS: [(Phase, &str); 1] = [(Phase::Unrealized, "unset_invisible_char")];
const KEY_FIELDS: usize = 2;
/// Destroyed rows (terminal destroy): a destroyed entry refuses a layout, focus and every
/// setter, keeping its last state and notifying nothing; GTK's disposed entry commits.
const DESTROYED_ROWS: [(&str, &str); 25] = [
    ("completion", "null other unbound|[]"),
    ("get_layout", "error|[]"),
    ("grab_focus", "false false|[]"),
    ("attributes", "null null|[]"),
    ("tabs", "null -1|[]"),
    ("cursor_hadjustment", "null other|[]"),
    ("set_buffer", " other|[]"),
    ("max_length", "0 0 |[]"),
    ("visibility", "true true|[]"),
    ("set_invisible_char", "9679|[]"),
    ("unset_invisible_char", "9679 false|[]"),
    ("has_frame", "true true|[]"),
    ("inner_border", "null null|[]"),
    ("progress_fraction", "0.000 0.000|[]"),
    ("progress_pulse_step", "0.100 0.100|[]"),
    ("input_purpose", "0 0|[]"),
    ("input_hints", "0x0 0x0|[]"),
    ("set_text", "|[]"),
    ("get_text_length", "0 0|[]"),
    ("width_chars", "-1 -1|[]"),
    ("max_width_chars", "-1 -1|[]"),
    ("alignment", "0.000 0.000|[]"),
    ("placeholder_text", "null null|[]"),
    ("overwrite_mode", "false false|[]"),
    ("activates_default", "false false|[]"),
];
/// The swept entry's widget name, set before notifications are watched, so identity checks do
/// not notify "name" during a row.
const SUBJECT: &str = "k03-subject";

fn is_subject(entry: &Entry) -> bool {
    &*entry.widget().get_name() == SUBJECT
}

fn area(rectangle: GdkRectangle) -> String {
    let sized = rectangle.width > 0 && rectangle.height > 0;
    if sized { "sized" } else { "empty" }.to_owned()
}

fn icon(position: Option<EntryIconPosition>) -> String {
    match position {
        None => "-1",
        Some(EntryIconPosition::Primary) => "0",
        Some(EntryIconPosition::Secondary) => "1",
    }
    .to_owned()
}

fn text(entry: &Entry) -> String {
    or_error(entry.get_text(), |text| text)
}

fn selected(entry: &Entry) -> bool {
    entry.editable().get_selection_bounds().selected
}

type Member = fn(&Entry, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_text", |e, _| text(e)),
        ("set_text", |e, _| {
            let _ = e.set_text("hello");
            let _ = e.set_text("hello");
            text(e)
        }),
        ("get_text_length", |e, _| {
            let before = or_error(e.text_length(), |n| n.to_string());
            let _ = e.set_text("abc");
            format!("{before} {}", or_error(e.text_length(), |n| n.to_string()))
        }),
        ("get_buffer", |e, _| {
            or_error(e.get_buffer(), |_| "object".to_owned())
        }),
        ("set_buffer", |e, _| {
            let buffer = EditableBuffer::new("xyz").unwrap();
            let _ = e.set_buffer(&buffer);
            let same = e.peek_buffer().is_some_and(|current| current == buffer);
            format!("{} {}", text(e), if same { "same" } else { "other" })
        }),
        ("max_length", |e, notes| {
            let _ = e.set_text("abcdef");
            notes.take();
            let before = or_error(e.get_max_length(), |n| n.to_string());
            let _ = e.set_max_length(3);
            let after = or_error(e.get_max_length(), |n| n.to_string());
            format!("{before} {after} {}", text(e))
        }),
        ("visibility", |e, _| {
            let before = e.get_visibility();
            e.set_visibility(false);
            e.set_visibility(false);
            format!("{before} {}", e.get_visibility())
        }),
        ("set_invisible_char", |e, _| {
            e.set_invisible_char('x');
            u32::from(e.get_invisible_char()).to_string()
        }),
        ("unset_invisible_char", |e, notes| {
            e.set_invisible_char('x');
            notes.take();
            e.unset_invisible_char();
            e.unset_invisible_char();
            let set = e.get_invisible_char_set();
            format!("{} {set}", u32::from(e.get_invisible_char()))
        }),
        ("has_frame", |e, _| {
            let before = e.has_frame();
            e.set_has_frame(false);
            e.set_has_frame(false);
            format!("{before} {}", e.has_frame())
        }),
        ("inner_border", |e, _| {
            let before = if e.get_inner_border().is_some() {
                "set"
            } else {
                "null"
            };
            let border = Border {
                left: 1,
                right: 2,
                top: 3,
                bottom: 4,
            };
            e.set_inner_border(Some(&border));
            let after = e.get_inner_border().map_or("null".to_owned(), |b| {
                format!("{},{},{},{}", b.left, b.right, b.top, b.bottom)
            });
            e.set_inner_border(None);
            format!("{before} {after}")
        }),
        ("width_chars", |e, _| {
            let before = e.width_chars();
            e.set_width_chars(5);
            e.set_width_chars(5);
            format!("{before} {}", e.width_chars())
        }),
        ("max_width_chars", |e, _| {
            let before = e.max_width_chars();
            e.set_max_width_chars(9);
            e.set_max_width_chars(9);
            format!("{before} {}", e.max_width_chars())
        }),
        ("alignment", |e, _| {
            let before = e.alignment();
            let _ = e.set_alignment(0.75);
            let _ = e.set_alignment(0.75);
            format!("{before:.3} {:.3}", e.alignment())
        }),
        ("placeholder_text", |e, _| {
            let before = e.placeholder_text().unwrap_or_else(|| "null".to_owned());
            let _ = e.set_placeholder_text(Some("p"));
            let _ = e.set_placeholder_text(Some("p"));
            let after = e.placeholder_text().unwrap_or_else(|| "null".to_owned());
            format!("{before} {after}")
        }),
        ("overwrite_mode", |e, _| {
            let before = e.overwrite_mode();
            e.set_overwrite_mode(true);
            e.set_overwrite_mode(true);
            format!("{before} {}", e.overwrite_mode())
        }),
        ("activates_default", |e, _| {
            let before = e.activates_default();
            e.set_activates_default(true);
            e.set_activates_default(true);
            format!("{before} {}", e.activates_default())
        }),
        ("progress_fraction", |e, _| {
            let before = e.get_progress_fraction();
            let _ = e.set_progress_fraction(0.3);
            let _ = e.set_progress_fraction(0.3);
            format!("{before:.3} {:.3}", e.get_progress_fraction())
        }),
        ("progress_pulse_step", |e, _| {
            let before = e.get_progress_pulse_step();
            let _ = e.set_progress_pulse_step(0.2);
            let _ = e.set_progress_pulse_step(0.2);
            format!("{before:.3} {:.3}", e.get_progress_pulse_step())
        }),
        ("progress_pulse", |e, notes| {
            let _ = e.set_progress_fraction(0.4);
            notes.take();
            let _ = e.progress_pulse(1);
            format!("{:.3}", e.get_progress_fraction())
        }),
        ("input_purpose", |e, _| {
            let before = e.get_input_purpose().raw();
            e.set_input_purpose(EntryInputPurpose::Email);
            e.set_input_purpose(EntryInputPurpose::Email);
            format!("{before} {}", e.get_input_purpose().raw())
        }),
        ("input_hints", |e, _| {
            let before = e.get_input_hints().bits();
            e.set_input_hints(EntryInputHints::EMOJI);
            e.set_input_hints(EntryInputHints::EMOJI);
            format!("0x{before:x} 0x{:x}", e.get_input_hints().bits())
        }),
        ("attributes", |e, _| {
            let before = if e.get_attributes().is_some() {
                "set"
            } else {
                "null"
            };
            let _ = e.set_attributes(Some(&LabelAttributes::new(&[])));
            let after = if e.get_attributes().is_some() {
                "set"
            } else {
                "null"
            };
            format!("{before} {after}")
        }),
        ("tabs", |e, _| {
            let before = if e.get_tabs().is_some() {
                "set"
            } else {
                "null"
            };
            let _ = e.set_tabs(Some(&TextTabArray::new(true, &[0, 0, 0]).unwrap()));
            let after = e.get_tabs().map_or(-1, |tabs| tabs.positions.len() as i32);
            format!("{before} {after}")
        }),
        ("completion", |e, _| {
            let before = if e.get_completion().is_some() {
                "set"
            } else {
                "null"
            };
            let completion = EntryCompletion::new().unwrap();
            let _ = e.set_completion(Some(&completion));
            let _ = e.set_completion(Some(&completion));
            let same = e
                .get_completion()
                .is_some_and(|current| current.same_completion(&completion));
            let bound = completion
                .get_entry()
                .is_some_and(|owner| is_subject(&owner));
            let same = if same { "same" } else { "other" };
            format!(
                "{before} {same} {}",
                if bound { "bound" } else { "unbound" }
            )
        }),
        ("unset_completion", |e, notes| {
            let completion = EntryCompletion::new().unwrap();
            let _ = e.set_completion(Some(&completion));
            notes.take();
            let _ = e.set_completion(None);
            let set = if e.get_completion().is_some() {
                "set"
            } else {
                "null"
            };
            let bound = completion.get_entry().is_some();
            format!("{set} {}", if bound { "bound" } else { "unbound" })
        }),
        ("cursor_hadjustment", |e, _| {
            let before = if e.get_cursor_hadjustment().is_some() {
                "set"
            } else {
                "null"
            };
            let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
            e.set_cursor_hadjustment(Some(&adjustment));
            let same = e
                .get_cursor_hadjustment()
                .is_some_and(|current| current.same_owner(&adjustment));
            e.set_cursor_hadjustment(None);
            format!("{before} {}", if same { "same" } else { "other" })
        }),
        ("get_layout", |e, notes| {
            let _ = e.set_text("abcd");
            notes.take();
            or_error(e.get_layout(), |layout| format!("layout {}", layout.text()))
        }),
        ("layout_index", |e, notes| {
            let _ = e.set_text("abcd");
            notes.take();
            let layout = or_error(e.layout_index_to_text_index(2), |n| n.to_string());
            let text = or_error(e.text_index_to_layout_index(2), |n| n.to_string());
            format!("{layout} {text}")
        }),
        ("get_text_area", |e, _| or_error(e.get_text_area(), area)),
        ("get_icon_area", |e, _| {
            or_error(e.allocated_icon_area(EntryIconPosition::Primary), area)
        }),
        ("get_icon_at_pos", |e, _| {
            or_error(e.get_icon_at_pos(5, 5), icon)
        }),
        ("get_current_icon_drag_source", |e, _| {
            icon(e.get_current_icon_drag_source())
        }),
        ("grab_focus_without_selecting", |e, notes| {
            let _ = e.set_text("abcd");
            notes.take();
            let _ = e.grab_focus_without_selecting();
            format!("{} {}", e.widget().has_focus(), selected(e))
        }),
        ("grab_focus", |e, notes| {
            let _ = e.set_text("abcd");
            notes.take();
            let _ = e.widget().grab_focus();
            format!("{} {}", e.widget().has_focus(), selected(e))
        }),
        ("reset_im_context", |e, _| {
            or_error(e.reset_im_context(), |_| "done".to_owned())
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let system = ProbeTable::parse(SYSTEM_FONTS, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let (entry, _placed) = placed_entry(&scene, phase);
                let _ = entry.widget().set_name(Some(SUBJECT));
                let notes = Notes::watch(&entry.widget());
                let result = run(&entry, &notes);
                let got = format!("{result}|{}", notes.take());
                let key = format!("{}|{name}", phase.label());
                let fonts = SYSTEM_FONT_ROWS.contains(&(phase, name));
                let mut want = if fonts {
                    system.want(&key)
                } else {
                    table.want(&key)
                };
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_text_buffer_and_length_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry text members",
        &["get_text", "set_text", "get_text_length"],
    );
}

#[test]
fn entry_buffer_and_limit_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry buffer members",
        &["get_buffer", "set_buffer", "max_length"],
    );
}

#[test]
fn entry_masking_and_frame_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry masking members",
        &[
            "visibility",
            "set_invisible_char",
            "unset_invisible_char",
            "has_frame",
            "inner_border",
        ],
    );
}

#[test]
fn entry_width_alignment_and_mode_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry width members",
        &[
            "width_chars",
            "max_width_chars",
            "alignment",
            "placeholder_text",
            "overwrite_mode",
            "activates_default",
        ],
    );
}

#[test]
fn entry_progress_and_input_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry progress members",
        &[
            "progress_fraction",
            "progress_pulse_step",
            "progress_pulse",
            "input_purpose",
            "input_hints",
        ],
    );
}

#[test]
fn entry_attribute_completion_and_adjustment_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry attribute members",
        &[
            "attributes",
            "tabs",
            "completion",
            "unset_completion",
            "cursor_hadjustment",
        ],
    );
}

#[test]
fn entry_layout_geometry_and_focus_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry layout members",
        &[
            "get_layout",
            "layout_index",
            "get_text_area",
            "get_icon_area",
            "get_icon_at_pos",
            "get_current_icon_drag_source",
        ],
    );
}

#[test]
fn entry_focus_and_input_method_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "entry focus members",
        &[
            "grab_focus_without_selecting",
            "grab_focus",
            "reset_im_context",
        ],
    );
}
