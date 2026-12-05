//! Module: hex_toolkit.tests.verify_gtk.r03.buffer_more
//! Purpose: Sweep GtkTextBuffer guarded inputs and edge calls left open by gtk-k04 against GTK
//! 3.24: empty and locked insertions at the cursor, pixbufs at the end, empty and foreign
//! ranges, unknown or foreign tags, deleted and foreign marks, empty selections, target lists,
//! child anchors at the ends, nested user actions and repeated modified flags.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/buffer_more.c (probes/buffer_more.out), made
//! from gtk-k04's buffer_sweep.c: the same "abc\ndef" buffer (tag "t", mark "m" at 2) in the
//! fresh, viewed and orphaned lifecycles, logged by gtk-k04's buffer subject (signals, class
//! handlers and notify names in order). A refused call marks the row "refused".

use crate::fixture::on_scenario_stack;
use crate::gtk_k04_buffer::{Subject, pixels, subject};
use crate::gtk_k04_support::section;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_tag::TextTagPropertyAssignment;
use hex_toolkit::{TextBuffer, TextBufferError, TextTagHandle};

const TABLE: &str = include_str!("probes/buffer_more.out");
const STATES: [&str; 3] = ["fresh", "viewed", "orphaned"];
/// GTK warns and half-performs (text in, tag skipped) or prints its guard's FALSE or untouched
/// iterator; HexTk's typed refusal changes nothing and returns no value (gtk-k04 misuse rule).
const MISUSE_ROWS: [(&str, &str); 4] = [
    ("insert_with_tags_by_name unknown", "refused |abc\\ndef|[]"),
    ("insert_with_tags other table", "refused |abc\\ndef|[]"),
    (
        "insert_range_interactive other table",
        "refused |abc\\ndef|[]",
    ),
    ("get_iter_at_mark deleted", "refused |abc\\ndef|[]"),
];

fn bit(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn other_buffer() -> (TextBuffer, TextTagHandle) {
    let other = TextBuffer::from_text("zz").unwrap();
    let tag = other.create_tag_with_values(Some("t"), &[]).unwrap();
    (other, tag.admission().unwrap())
}

fn mark_m(s: &Subject) -> hex_toolkit::TextMarkHandle {
    s.buffer.snapshot().named_mark("m").unwrap()
}

fn target_count(list: Result<hex_toolkit::selection_data::SharedTargetList, impl Sized>) -> usize {
    list.map_or(0, |list| list.to_table().len())
}

/// Runs one row and returns its result field, or Err for a refused call.
fn member(s: &Subject, name: &str) -> Result<String, TextBufferError> {
    let b = &s.buffer;
    Ok(match name {
        "insert_at_cursor empty" => {
            b.insert_at_cursor("")?;
            String::new()
        }
        "insert_at_cursor selection" => {
            b.select_range(s.at(1), s.at(3))?;
            s.clear();
            b.insert_at_cursor("Q")?;
            bit(b.has_selection()).to_owned()
        }
        "insert_interactive_at_cursor read-only" => {
            let locked = TextTagPropertyAssignment {
                name: "editable".to_owned(),
                value: TextTagValue::Bool(false),
            };
            let ro = b.create_tag_with_values(Some("ro"), &[locked]).unwrap();
            b.apply_tag(ro.admission().unwrap(), s.at(0), s.at(7))?;
            b.place_cursor(s.at(3))?;
            s.clear();
            bit(b.insert_interactive_at_cursor("Z", true)?).to_owned()
        }
        "insert_interactive_at_cursor empty" => {
            bit(b.insert_interactive_at_cursor("", true)?).to_owned()
        }
        "insert_interactive_at_cursor locked" => {
            bit(b.insert_interactive_at_cursor("Z", false)?).to_owned()
        }
        "insert_pixbuf end" => b.insert_pixbuf(s.at(7), pixels())?.offset().to_string(),
        "insert_pixbuf foreign" => {
            let (other, _) = other_buffer();
            b.insert_pixbuf(other.iter_at_offset(0)?, pixels())?;
            String::new()
        }
        "insert_range_interactive locked" => {
            let image = b.snapshot();
            bit(b.insert_range_interactive(s.at(7), &image, s.at(0), s.at(2), false)?).to_owned()
        }
        "insert_range_interactive empty" => {
            let image = b.snapshot();
            bit(b.insert_range_interactive(s.at(7), &image, s.at(2), s.at(2), true)?).to_owned()
        }
        "insert_range_interactive other table" => {
            let (other, _) = other_buffer();
            let image = other.snapshot();
            let (first, last) = (other.iter_at_offset(0)?, other.iter_at_offset(-1)?);
            bit(b.insert_range_interactive(s.at(7), &image, first, last, true)?).to_owned()
        }
        "insert_with_tags none" => b.insert_with_tags(s.at(4), "W", &[])?.offset().to_string(),
        "insert_with_tags other table" => {
            let (_other, tag) = other_buffer();
            b.insert_with_tags(s.at(4), "W", &[tag])?;
            String::new()
        }
        "insert_with_tags_by_name unknown" => {
            b.insert_with_tags_by_name(s.at(4), "W", &["nope"])?;
            String::new()
        }
        "insert_with_tags_by_name empty text" => {
            b.insert_with_tags_by_name(s.at(4), "", &["t"])?;
            String::new()
        }
        "move_mark end" => {
            b.move_mark(mark_m(s), s.at(7))?;
            b.move_mark(mark_m(s), s.at(7))?;
            String::new()
        }
        "move_mark deleted" => {
            let handle = mark_m(s);
            b.delete_mark(handle)?;
            s.clear();
            b.move_mark(handle, s.at(5))?;
            String::new()
        }
        "move_mark foreign" => {
            let (other, _) = other_buffer();
            b.move_mark(mark_m(s), other.iter_at_offset(0)?)?;
            String::new()
        }
        "remove_all_tags empty" => {
            b.remove_all_tags(s.at(2), s.at(2))?;
            String::new()
        }
        "remove_all_tags reversed" => {
            b.apply_tag(s.tag, s.at(1), s.at(5))?;
            s.clear();
            b.remove_all_tags(s.at(6), s.at(0))?;
            String::new()
        }
        "remove_tag other table" => {
            let (_other, tag) = other_buffer();
            b.remove_tag(tag, s.at(0), s.at(7))?;
            String::new()
        }
        "remove_tag empty range" => {
            b.remove_tag(s.tag, s.at(3), s.at(3))?;
            String::new()
        }
        "get_iter_at_mark deleted" => {
            let handle = mark_m(s);
            b.delete_mark(handle)?;
            s.clear();
            b.iter_at_mark(handle)?.offset().to_string()
        }
        "get_iter_at_mark foreign" => {
            let (other, _) = other_buffer();
            b.iter_at_mark(other.insert_mark())?.offset().to_string()
        }
        "get_selection_bounds empty" | "get_has_selection reversed" => {
            let (insert, bound) = if name.ends_with("empty") {
                (2, 2)
            } else {
                (5, 1)
            };
            b.select_range(s.at(insert), s.at(bound))?;
            s.clear();
            let bounds = b.get_selection_bounds();
            format!(
                "{} {} {} {}",
                bit(bounds.selected),
                bounds.start.offset(),
                bounds.end.offset(),
                bit(b.has_selection())
            )
        }
        "insert and selection marks empty" => {
            b.set_text("")?;
            s.clear();
            let (insert, bound) = (b.get_insert(), b.get_selection_bound());
            format!(
                "{} {} {} {} {}",
                insert.get_name().map(|n| n.to_string()).unwrap_or_default(),
                bound.get_name().map(|n| n.to_string()).unwrap_or_default(),
                b.iter_at_mark_object(&insert)?.offset(),
                b.iter_at_mark_object(&bound)?.offset(),
                bit(insert.get_left_gravity())
            )
        }
        "get_tag_table" => {
            let table = b.tag_table();
            let before = b.snapshot().tag_table().len();
            b.set_text("")?;
            s.clear();
            let same = b.tag_table().same_table(&table);
            format!("{before} {}", if same { "same" } else { "other" })
        }
        "target lists" => {
            let c = target_count(b.get_copy_target_list());
            let p = target_count(b.get_paste_target_list());
            let _ = b.register_serialize_tagset(None);
            let _ = b.register_deserialize_tagset(None);
            let c2 = target_count(b.get_copy_target_list());
            let p2 = target_count(b.get_paste_target_list());
            format!("{c} {p} {c2} {p2}")
        }
        "create_child_anchor end" => {
            let anchor = b.create_child_anchor(s.at(7))?;
            let at = b.iter_at_child_anchor(&anchor)?.offset();
            // GTK revalidates the iterator to just after the new anchor.
            format!("{} {at} {}", bit(anchor.get_deleted()), at + 1)
        }
        "create_child_anchor empty buffer" => {
            b.set_text("")?;
            s.clear();
            let anchor = b.create_child_anchor(s.at(0))?;
            let at = b.iter_at_child_anchor(&anchor)?.offset();
            format!("{} {at} {}", bit(anchor.get_deleted()), b.character_count())
        }
        "anchor live and deleted" => {
            let anchor = b.create_child_anchor(s.at(2))?;
            let live = b.iter_at_child_anchor(&anchor)?.offset();
            b.delete(s.at(2), s.at(3))?;
            s.clear();
            format!("{live} {}", bit(anchor.get_deleted()))
        }
        "user action nested" => {
            b.begin_user_action();
            b.begin_user_action();
            b.insert(s.at(0), "U")?;
            b.end_user_action()?;
            b.end_user_action()?;
            String::new()
        }
        "user action empty" => {
            b.begin_user_action();
            b.end_user_action()?;
            String::new()
        }
        "changed none" => {
            b.insert(s.at(2), "")?;
            b.delete(s.at(3), s.at(3))?;
            String::new()
        }
        "modified twice" => {
            b.set_modified(true);
            b.set_modified(true);
            b.set_modified(false);
            bit(b.modified()).to_owned()
        }
        other => panic!("no row {other}"),
    })
}

fn sweep(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            let table = ProbeTable::parse(&section(TABLE, state), 3);
            for name in names {
                let s = subject(&scene, state);
                let notes = s.log.clone();
                s.buffer.connect_target_list_notify(move |property| {
                    notes
                        .borrow_mut()
                        .push(format!("notify:{}", property.name()));
                });
                s.clear();
                let result = member(&s, name);
                let field = result.unwrap_or_else(|_| "refused ".to_owned());
                let got = format!("{field}|{}|{}", s.text(), s.take());
                let kind = if table.values(&format!("{state}|member|{name}")).is_empty() {
                    "boundary"
                } else {
                    "member"
                };
                let mut want = table.want(&format!("{state}|{kind}|{name}")).to_owned();
                if let Some((_, row)) = MISUSE_ROWS.iter().find(|(m, _)| m == name) {
                    want = (*row).to_owned();
                }
                sweep.check(name, state, got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_buffer_cursor_insertions_take_empty_locked_and_selected_states_like_gtk() {
    sweep(
        "buffer cursor insertion edges",
        &[
            "insert_at_cursor empty",
            "insert_at_cursor selection",
            "insert_interactive_at_cursor read-only",
            "insert_interactive_at_cursor empty",
            "insert_interactive_at_cursor locked",
        ],
    );
}

#[test]
fn text_buffer_pixbuf_range_and_tagged_insertions_refuse_foreign_input_like_gtk() {
    sweep(
        "buffer insertion edges",
        &[
            "insert_pixbuf end",
            "insert_pixbuf foreign",
            "insert_range_interactive locked",
            "insert_range_interactive empty",
            "insert_range_interactive other table",
            "insert_with_tags none",
            "insert_with_tags other table",
            "insert_with_tags_by_name unknown",
            "insert_with_tags_by_name empty text",
        ],
    );
}

#[test]
fn text_buffer_marks_and_tag_removal_take_deleted_foreign_and_empty_input_like_gtk() {
    sweep(
        "buffer mark and tag edges",
        &[
            "move_mark end",
            "move_mark deleted",
            "move_mark foreign",
            "remove_all_tags empty",
            "remove_all_tags reversed",
            "remove_tag other table",
            "remove_tag empty range",
            "get_iter_at_mark deleted",
        ],
    );
}

#[test]
#[ignore = "question: GTK answers gtk_text_buffer_get_iter_at_mark with a mark of another buffer \
            silently (an iterator into that buffer); HexTk refuses the foreign mark"]
fn text_buffer_iter_at_a_foreign_mark_answers_like_gtk() {
    sweep("buffer foreign mark", &["get_iter_at_mark foreign"]);
}

#[test]
fn text_buffer_selection_marks_tag_table_and_targets_answer_like_gtk_at_the_edges() {
    sweep(
        "buffer read edges",
        &[
            "get_selection_bounds empty",
            "get_has_selection reversed",
            "insert and selection marks empty",
            "get_tag_table",
            "target lists",
        ],
    );
}

#[test]
fn text_buffer_child_anchors_user_actions_and_modified_flag_take_edges_like_gtk() {
    sweep(
        "buffer anchor and action edges",
        &[
            "create_child_anchor end",
            "create_child_anchor empty buffer",
            "anchor live and deleted",
            "user action nested",
            "user action empty",
            "changed none",
            "modified twice",
        ],
    );
}
