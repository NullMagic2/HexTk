//! Module: hex_toolkit.tests.verify_gtk.k03.entry_boundary
//! Purpose: Feed the GtkEntry and GtkEditable members the inputs GTK 3.24 clamps or guards and
//! compare the resulting state and notifications.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh unrealized entry holding "abcdef"
//! (probes/entry_boundary.out from V/probes/gtk-k03/entry_boundary.c, one process per row).
//! Rows GTK aborts on ("crash") are left out: gtk_editable_get_chars with end before start asks
//! g_malloc for a negative length. Negative insertion positions have no HexTk spelling (the
//! position is unsigned), so that row is not swept either.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::or_error;
use crate::sweep::{Notes, ProbeTable, Sweep};
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::EntryCompletion;
use hex_toolkit::text_attributes::TextTabArray;

const TABLE: &str = include_str!("probes/entry_boundary.out");
const KEY_FIELDS: usize = 2;
const NOT_SWEPT: [&str; 2] = ["get_chars reversed", "insert_text negative"];
/// The swept entry's widget name, set before notifications are watched (identity checks).
const SUBJECT: &str = "k03-subject";

fn ends(entry: &Entry) -> String {
    let bounds = entry.editable().get_selection_bounds();
    format!(
        "{} {} {} {}",
        i32::from(bounds.selected),
        bounds.bounds.start,
        bounds.bounds.end,
        entry.editable().get_position()
    )
}

fn text(entry: &Entry) -> String {
    or_error(entry.get_text(), |text| text)
}

type Member = fn(&Entry, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_alignment low", |e, _| {
            let _ = e.set_alignment(-1.0);
            format!("{:.3}", e.alignment())
        }),
        ("set_alignment high", |e, _| {
            let _ = e.set_alignment(2.0);
            format!("{:.3}", e.alignment())
        }),
        ("set_width_chars negative", |e, _| {
            e.set_width_chars(-5);
            e.width_chars().to_string()
        }),
        ("set_max_width_chars negative", |e, _| {
            e.set_max_width_chars(-5);
            e.max_width_chars().to_string()
        }),
        ("set_max_length negative", |e, _| {
            let _ = e.set_max_length(-1);
            let length = or_error(e.get_max_length(), |n| n.to_string());
            format!("{length} {}", text(e))
        }),
        ("set_max_length huge", |e, _| {
            let _ = e.set_max_length(70000);
            or_error(e.get_max_length(), |n| n.to_string())
        }),
        ("set_max_length zero", |e, _| {
            let _ = e.set_max_length(2);
            let _ = e.set_max_length(0);
            let length = or_error(e.get_max_length(), |n| n.to_string());
            format!("{length} {}", text(e))
        }),
        ("set_progress_fraction low", |e, _| {
            let _ = e.set_progress_fraction(-0.5);
            format!("{:.3}", e.get_progress_fraction())
        }),
        ("set_progress_fraction high", |e, _| {
            let _ = e.set_progress_fraction(1.5);
            format!("{:.3}", e.get_progress_fraction())
        }),
        ("set_progress_pulse_step low", |e, _| {
            let _ = e.set_progress_pulse_step(-1.0);
            format!("{:.3}", e.get_progress_pulse_step())
        }),
        ("set_progress_pulse_step high", |e, _| {
            let _ = e.set_progress_pulse_step(3.0);
            format!("{:.3}", e.get_progress_pulse_step())
        }),
        ("set_invisible_char zero", |e, notes| {
            e.set_visibility(false);
            notes.take();
            e.set_invisible_char('\0');
            let layout = or_error(e.get_layout(), |layout| layout.text().to_owned());
            format!("{} [{layout}]", u32::from(e.get_invisible_char()))
        }),
        ("layout_index negative", |e, _| {
            let layout = or_error(e.layout_index_to_text_index(-1), |n| n.to_string());
            let text = or_error(e.text_index_to_layout_index(-1), |n| n.to_string());
            format!("{layout} {text}")
        }),
        ("layout_index far", |e, _| {
            let layout = or_error(e.layout_index_to_text_index(100), |n| n.to_string());
            let text = or_error(e.text_index_to_layout_index(100), |n| n.to_string());
            format!("{layout} {text}")
        }),
        ("get_icon_at_pos negative", |e, _| {
            or_error(e.get_icon_at_pos(-10, -10), |icon| {
                icon.map_or(-1, |position| position as i32).to_string()
            })
        }),
        ("set_buffer null", |e, _| {
            let _ = e.set_buffer_optional(None);
            let buffer = if e.peek_buffer().is_some() {
                "object"
            } else {
                "null"
            };
            format!("{buffer} [{}]", text(e))
        }),
        ("set_placeholder_text null", |e, notes| {
            let _ = e.set_placeholder_text(Some("p"));
            notes.take();
            let _ = e.set_placeholder_text(None);
            e.placeholder_text().unwrap_or_else(|| "null".to_owned())
        }),
        ("set_completion shared", |e, _| {
            let completion = EntryCompletion::new().unwrap();
            let other = Entry::new_lazy().unwrap();
            let _ = other.set_completion(Some(&completion));
            let _ = e.set_completion(Some(&completion));
            let held = |entry: &Entry| {
                entry
                    .get_completion()
                    .is_some_and(|current| current.same_completion(&completion))
            };
            let this = completion
                .get_entry()
                .is_some_and(|owner| &*owner.widget().get_name() == SUBJECT);
            format!(
                "{} {} {}",
                if held(e) { "set" } else { "null" },
                if held(&other) { "kept" } else { "lost" },
                if this { "this" } else { "other" }
            )
        }),
        ("set_tabs empty", |e, _| {
            let _ = e.set_tabs(Some(&TextTabArray::new(true, &[]).unwrap()));
            e.get_tabs()
                .map_or(-1, |tabs| tabs.positions.len() as i32)
                .to_string()
        }),
        ("select_region negative", |e, _| {
            e.editable().select_region_signed(-1, -1);
            ends(e)
        }),
        ("select_region reversed", |e, _| {
            e.editable().select_region(5, Some(2));
            ends(e)
        }),
        ("select_region far", |e, _| {
            e.editable().select_region(2, Some(100));
            ends(e)
        }),
        ("set_position negative", |e, notes| {
            e.editable().set_position(Some(2));
            notes.take();
            e.editable().set_position(None);
            ends(e)
        }),
        ("set_position far", |e, _| {
            e.editable().set_position(Some(100));
            ends(e)
        }),
        ("delete_text reversed", |e, _| {
            let _ = e.editable().delete_text(4, Some(1));
            text(e)
        }),
        ("delete_text negative end", |e, _| {
            let _ = e.editable().delete_text(2, None);
            text(e)
        }),
        ("delete_text far", |e, _| {
            let _ = e.editable().delete_text(4, Some(100));
            text(e)
        }),
        ("insert_text far", |e, _| {
            let end = or_error(e.editable().insert_text(100, "XY"), |n| n.to_string());
            format!("{} {end}", text(e))
        }),
        ("insert_text empty", |e, _| {
            let end = or_error(e.editable().insert_text(2, ""), |n| n.to_string());
            format!("{} {end}", text(e))
        }),
        ("get_chars negative end", |e, _| {
            or_error(e.editable().get_chars(2, None), |text| text)
        }),
        ("get_chars far", |e, _| {
            or_error(e.editable().get_chars(3, Some(100)), |text| text)
        }),
        ("delete_selection none", |e, _| {
            let _ = e.editable().delete_selection();
            text(e)
        }),
        ("max_length cuts insert", |e, notes| {
            let _ = e.set_max_length(7);
            notes.take();
            let end = or_error(e.editable().insert_text(1, "XYZ"), |n| n.to_string());
            format!("{} {end}", text(e))
        }),
        ("set_text same", |e, _| {
            let _ = e.set_text("abcdef");
            text(e)
        }),
    ]
}

fn sweep_rows(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new(title);
        for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
            assert!(!NOT_SWEPT.contains(&name));
            let entry = Entry::new_lazy().expect("the entry builds");
            entry.set_text("abcdef").unwrap();
            let _ = entry.widget().set_name(Some(SUBJECT));
            let notes = Notes::watch(&entry.widget());
            let result = run(&entry, &notes);
            let got = format!("{result}|{}", notes.take());
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn entry_numeric_setters_clamp_like_gtk() {
    sweep_rows(
        "entry numeric boundaries",
        &[
            "set_alignment low",
            "set_alignment high",
            "set_width_chars negative",
            "set_max_width_chars negative",
            "set_max_length negative",
            "set_max_length huge",
            "set_max_length zero",
            "set_progress_fraction low",
            "set_progress_fraction high",
            "set_progress_pulse_step low",
            "set_progress_pulse_step high",
        ],
    );
}

#[test]
fn entry_object_and_index_inputs_at_their_limits_act_like_gtk() {
    sweep_rows(
        "entry object boundaries",
        &[
            "layout_index negative",
            "layout_index far",
            "get_icon_at_pos negative",
            "set_buffer null",
            "set_placeholder_text null",
            "set_completion shared",
            "set_tabs empty",
            "set_text same",
        ],
    );
}

#[test]
fn editable_ranges_and_positions_outside_the_text_resolve_like_gtk() {
    sweep_rows(
        "editable range boundaries",
        &[
            "select_region negative",
            "select_region reversed",
            "select_region far",
            "set_position negative",
            "set_position far",
            "get_chars negative end",
            "get_chars far",
        ],
    );
}

#[test]
fn editable_edits_outside_the_text_resolve_like_gtk() {
    sweep_rows(
        "editable edit boundaries",
        &[
            "delete_text reversed",
            "delete_text negative end",
            "delete_text far",
            "insert_text far",
            "insert_text empty",
            "delete_selection none",
            "max_length cuts insert",
        ],
    );
}

#[test]
#[ignore = "open: with invisible char 0 GTK lays out one space per character; HexTk's blank mask lays out nothing"]
fn entry_blank_invisible_char_lays_out_spaces_like_gtk() {
    sweep_rows("entry blank mask", &["set_invisible_char zero"]);
}
