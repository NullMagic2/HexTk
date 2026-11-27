//! Module: hex_toolkit.tests.verify_gtk.k04.buffer
//! Purpose: Sweep the GtkTextBuffer members (edits, interactive edits, tags, marks, selection,
//! modified flag, user actions, iterator getters, properties) and their guarded inputs in three
//! buffer lifecycles, with the signal and notify order, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh buffer "abc\ndef" (tag "t", mark "m" at 2) that is
//! fresh, shown in a mapped TextView, or orphaned by its view's destroy (probes/buffer_sweep.out
//! from V/probes/gtk-k04/buffer_sweep.c). A logging TextBufferClass chains to every default, so
//! the log has GTK's order for handlers connected before the class handlers.

use crate::fixture::on_scenario_stack;
use crate::gtk_k04_support::section;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::{TextBufferChange, TextBufferClass, TextChildAnchor};
use hex_toolkit::text_tag::TextTagPropertyAssignment;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{
    TextBuffer, TextBufferError, TextIter, TextMark, TextMarkGravity, TextMarkNotification,
    TextTagHandle, TextUserActionEvent,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/buffer_sweep.out");
const STATES: [&str; 3] = ["fresh", "viewed", "orphaned"];

pub type Log = Rc<RefCell<Vec<String>>>;

/// Logs each class handler with the probe's names, then runs the default.
pub struct LoggingClass {
    pub log: Log,
}

fn tag_name(buffer: &TextBuffer, tag: TextTagHandle) -> String {
    buffer
        .tag_table()
        .tag(tag)
        .ok()
        .and_then(|tag| tag.name().map(|n| n.to_string()))
        .unwrap_or_else(|| "anon".to_owned())
}

fn mark_name(event: &TextMarkNotification) -> String {
    event
        .mark
        .get_name()
        .map_or("anon".to_owned(), |n| n.to_string())
}

impl LoggingClass {
    fn push(&self, entry: String) {
        self.log.borrow_mut().push(entry);
    }
}

impl TextBufferClass for LoggingClass {
    fn insert_text(
        &self,
        buffer: &TextBuffer,
        position: TextIter,
        text: &str,
    ) -> Result<TextIter, TextBufferError> {
        self.push(format!("insert-text:{text}@{}", position.offset()));
        buffer.insert_default(position, text)
    }

    fn delete_range(
        &self,
        buffer: &TextBuffer,
        start: TextIter,
        end: TextIter,
    ) -> Result<TextIter, TextBufferError> {
        self.push(format!("delete-range:{}-{}", start.offset(), end.offset()));
        buffer.delete_default(start, end)
    }

    fn apply_tag(
        &self,
        buffer: &TextBuffer,
        tag: TextTagHandle,
        start: TextIter,
        end: TextIter,
    ) -> Result<(), TextBufferError> {
        let name = tag_name(buffer, tag);
        self.push(format!(
            "apply-tag:{name}:{}-{}",
            start.offset(),
            end.offset()
        ));
        buffer.apply_tag_default(tag, start, end)
    }

    fn remove_tag(
        &self,
        buffer: &TextBuffer,
        tag: TextTagHandle,
        start: TextIter,
        end: TextIter,
    ) -> Result<(), TextBufferError> {
        let name = tag_name(buffer, tag);
        self.push(format!(
            "remove-tag:{name}:{}-{}",
            start.offset(),
            end.offset()
        ));
        buffer.remove_tag_default(tag, start, end)
    }

    fn insert_child_anchor(
        &self,
        buffer: &TextBuffer,
        position: TextIter,
        anchor: &TextChildAnchor,
    ) -> Result<TextIter, TextBufferError> {
        self.push(format!("insert-child-anchor@{}", position.offset()));
        buffer.insert_child_anchor_default(position, anchor)
    }

    fn insert_pixbuf(
        &self,
        buffer: &TextBuffer,
        position: TextIter,
        pixels: Arc<ImagePixels>,
    ) -> Result<TextIter, TextBufferError> {
        self.push(format!("insert-pixbuf@{}", position.offset()));
        buffer.insert_pixbuf_default(position, pixels)
    }

    fn changed(&self, buffer: &TextBuffer, change: &TextBufferChange) {
        self.push("changed".to_owned());
        buffer.changed_default(change);
    }

    fn modified_changed(&self, _buffer: &TextBuffer, _change: &TextBufferChange) {
        self.push("modified-changed".to_owned());
    }

    fn mark_set(&self, buffer: &TextBuffer, event: &TextMarkNotification) {
        let name = mark_name(event);
        self.push(format!("mark-set:{name}@{}", event.placement.offset));
        buffer.mark_set_default(event);
    }

    fn mark_deleted(&self, _buffer: &TextBuffer, event: &TextMarkNotification) {
        self.push(format!("mark-deleted:{}", mark_name(event)));
    }

    fn begin_user_action(&self, _buffer: &TextBuffer, _event: &TextUserActionEvent) {
        self.push("begin-user-action".to_owned());
    }

    fn end_user_action(&self, _buffer: &TextBuffer, _event: &TextUserActionEvent) {
        self.push("end-user-action".to_owned());
    }
}

pub struct Subject {
    pub buffer: TextBuffer,
    pub tag: TextTagHandle,
    pub log: Log,
    _view: Option<(TextView, Placed)>,
}

impl Subject {
    pub fn at(&self, offset: i64) -> TextIter {
        self.buffer.iter_at_offset(offset).unwrap()
    }

    pub fn take(&self) -> String {
        format!(
            "[{}]",
            self.log
                .borrow_mut()
                .drain(..)
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    pub fn clear(&self) {
        self.log.borrow_mut().clear();
    }

    /// The whole text with objects as "<obj>" and newlines escaped, as text_of().
    pub fn text(&self) -> String {
        let image = self.buffer.snapshot();
        let (start, end) = (
            image.iter_at_offset(0).unwrap(),
            image.iter_at_offset(-1).unwrap(),
        );
        escape(&start.get_slice(end, &image).unwrap())
    }
}

pub fn escape(text: &str) -> String {
    text.replace('\n', "\\n").replace('\u{fffc}', "<obj>")
}

pub fn subject(scene: &Scene, state: &str) -> Subject {
    let buffer = TextBuffer::from_text("abc\ndef").unwrap();
    let weight = TextTagPropertyAssignment {
        name: "weight".to_owned(),
        value: TextTagValue::I32(700),
    };
    let tag = buffer.create_tag_with_values(Some("t"), &[weight]).unwrap();
    let mark_at = buffer.iter_at_offset(2).unwrap();
    buffer
        .create_mark(Some("m"), mark_at, TextMarkGravity::Left)
        .unwrap();
    buffer.set_modified(false);
    let view = (state != "fresh").then(|| {
        let view = TextView::new_with_buffer(buffer.clone()).unwrap();
        let phase = if state == "viewed" {
            Phase::Mapped
        } else {
            Phase::Destroyed
        };
        let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
        (view, placed)
    });
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    buffer.set_class(Some(Rc::new(LoggingClass { log: log.clone() })));
    let notes = log.clone();
    buffer.connect_property_notify(move |event| {
        notes
            .borrow_mut()
            .push(format!("notify:{}", event.property.name()));
    });
    let notes = log.clone();
    buffer.connect_text_property_notify(move || notes.borrow_mut().push("notify:text".to_owned()));
    Subject {
        buffer,
        tag: tag.admission().unwrap(),
        log,
        _view: view,
    }
}

pub fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(2, 2).unwrap();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn bit(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

/// Runs one probe member and returns its result field ("refused " prefix on an error).
fn member(s: &Subject, name: &str) -> String {
    let b = &s.buffer;
    let refused = |r: Result<String, String>| r.unwrap_or_else(|e| format!("refused {e}"));
    let e = |_: TextBufferError| String::new();
    let result: Result<String, String> = match name {
        "insert" => b
            .insert(s.at(1), "XY")
            .map(|i| i.offset().to_string())
            .map_err(e),
        "insert empty" => b
            .insert(s.at(1), "")
            .map(|i| i.offset().to_string())
            .map_err(e),
        "insert_at_cursor" => b.insert_at_cursor("Q").map(|_| String::new()).map_err(e),
        "insert_interactive" => b
            .insert_interactive(s.at(1), "Z", true)
            .map(|v| bit(v).into())
            .map_err(e),
        "insert_interactive locked" => b
            .insert_interactive(s.at(1), "Z", false)
            .map(|v| bit(v).into())
            .map_err(e),
        "insert_interactive_at_cursor" => b
            .insert_interactive_at_cursor("Z", true)
            .map(|v| bit(v).into())
            .map_err(e),
        "insert_range" => {
            let image = b.snapshot();
            b.insert_range(s.at(7), &image, s.at(0), s.at(2))
                .map(|_| String::new())
                .map_err(e)
        }
        "insert_range_interactive" => {
            let image = b.snapshot();
            b.insert_range_interactive(s.at(7), &image, s.at(0), s.at(2), true)
                .map(|v| bit(v).into())
                .map_err(e)
        }
        "insert_with_tags" => b
            .insert_with_tags(s.at(4), "W", &[s.tag])
            .map(|_| String::new())
            .map_err(e),
        "insert_with_tags_by_name" => b
            .insert_with_tags_by_name(s.at(4), "W", &["t"])
            .map(|_| String::new())
            .map_err(e),
        "insert_markup" => b
            .insert_markup(s.at(0), "<b>B</b>")
            .map(|i| i.offset().to_string())
            .map_err(|_| String::new()),
        "insert_pixbuf" => b
            .insert_pixbuf(s.at(1), pixels())
            .map(|i| i.offset().to_string())
            .map_err(e),
        "create_child_anchor" => b
            .create_child_anchor(s.at(1))
            .map(|a| {
                // GTK revalidates the iterator to just after the new anchor.
                let after = b.iter_at_child_anchor(&a).unwrap().offset() + 1;
                format!("{} {after}", bit(a.get_deleted()))
            })
            .map_err(e),
        "insert_child_anchor" => {
            let anchor = TextChildAnchor::new();
            b.insert_child_anchor(s.at(1), &anchor)
                .map(|i| {
                    let k = b.iter_at_child_anchor(&anchor).unwrap();
                    format!("{} {}", i.offset(), k.offset())
                })
                .map_err(e)
        }
        "delete" => b
            .delete(s.at(1), s.at(3))
            .map(|i| format!("{0} {0}", i.offset()))
            .map_err(e),
        "delete reversed" => b
            .delete(s.at(3), s.at(1))
            .map(|i| format!("{0} {0}", i.offset()))
            .map_err(e),
        "delete empty" => b
            .delete(s.at(2), s.at(2))
            .map(|i| i.offset().to_string())
            .map_err(e),
        "delete_interactive" => b
            .delete_interactive(s.at(1), s.at(3), true)
            .map(|v| bit(v).into())
            .map_err(e),
        "delete_interactive locked" => b
            .delete_interactive(s.at(1), s.at(3), false)
            .map(|v| bit(v).into())
            .map_err(e),
        "backspace" => b
            .backspace(s.at(2), true, true)
            .map(|v| bit(v).into())
            .map_err(e),
        "backspace start" => b
            .backspace(s.at(0), true, true)
            .map(|v| bit(v).into())
            .map_err(e),
        "delete_selection none" => b
            .delete_selection(true, true)
            .map(|v| bit(v).into())
            .map_err(e),
        "delete_selection" => {
            b.select_range(s.at(1), s.at(5)).unwrap();
            s.clear();
            b.delete_selection(true, true)
                .map(|v| bit(v).into())
                .map_err(e)
        }
        "set_text" => b.set_text("new").map(|_| String::new()).map_err(e),
        "set_text empty" => b.set_text("").map(|_| String::new()).map_err(e),
        "get_text" => b
            .get_text(s.at(1), s.at(6), false)
            .map(|t| format!("[{}]", escape(&t)))
            .map_err(e),
        "get_slice" => b
            .get_slice(s.at(6), s.at(1), true)
            .map(|t| format!("[{}]", escape(&t)))
            .map_err(e),
        "apply_tag" => b
            .apply_tag(s.tag, s.at(1), s.at(5))
            .map(|_| String::new())
            .map_err(e),
        "apply_tag reversed" => b
            .apply_tag(s.tag, s.at(5), s.at(1))
            .map(|_| String::new())
            .map_err(e),
        "apply_tag_by_name" => b
            .apply_tag_by_name("t", s.at(1), s.at(5))
            .map(|_| String::new())
            .map_err(e),
        "remove_tag" => b
            .remove_tag(s.tag, s.at(0), s.at(7))
            .map(|_| String::new())
            .map_err(e),
        "remove_tag tagged" => {
            b.apply_tag(s.tag, s.at(1), s.at(5)).unwrap();
            s.clear();
            b.remove_tag(s.tag, s.at(2), s.at(3))
                .map(|_| String::new())
                .map_err(e)
        }
        "remove_tag_by_name" => {
            b.apply_tag(s.tag, s.at(1), s.at(5)).unwrap();
            s.clear();
            b.remove_tag_by_name("t", s.at(0), s.at(7))
                .map(|_| String::new())
                .map_err(e)
        }
        "remove_all_tags" => {
            b.apply_tag(s.tag, s.at(1), s.at(5)).unwrap();
            s.clear();
            b.remove_all_tags(s.at(0), s.at(7))
                .map(|_| String::new())
                .map_err(e)
        }
        "create_mark" => b
            .create_mark(Some("n"), s.at(5), TextMarkGravity::Right)
            .map(|h| mark_summary(b, h))
            .map_err(e),
        "create_mark anonymous" => b
            .create_mark(None, s.at(5), TextMarkGravity::Left)
            .map(|h| mark_summary(b, h))
            .map_err(e),
        "move_mark" => b
            .move_mark(b.named_mark("m").unwrap(), s.at(6))
            .map(|_| String::new())
            .map_err(e),
        "move_mark_by_name" => b
            .move_mark_by_name("m", s.at(6))
            .map(|_| String::new())
            .map_err(e),
        "move_mark same" => b
            .move_mark(b.named_mark("m").unwrap(), s.at(2))
            .map(|_| String::new())
            .map_err(e),
        "delete_mark" => {
            let mark = b.get_mark("m").unwrap();
            b.delete_mark(mark.admission().unwrap())
                .map(|_| {
                    format!(
                        "{} {}",
                        bit(mark.get_deleted()),
                        if mark.get_buffer().is_some() {
                            "buffer"
                        } else {
                            "null"
                        }
                    )
                })
                .map_err(e)
        }
        "delete_mark_by_name" => b
            .delete_mark_by_name("m")
            .map(|_| {
                if b.get_mark("m").is_some() {
                    "kept"
                } else {
                    "gone"
                }
                .to_owned()
            })
            .map_err(e),
        "get_mark" => Ok(format!(
            "{} {}",
            if b.get_mark("m").is_some() {
                "m"
            } else {
                "null"
            },
            if b.get_mark("zz").is_some() {
                "zz"
            } else {
                "null"
            }
        )),
        "add_mark" => {
            let mark = TextMark::new(Some("p"), true);
            b.add_mark(&mark, s.at(3))
                .map(|_| {
                    let at = b.iter_at_mark_object(&mark).unwrap().offset();
                    let same = b.get_mark("p").is_some_and(|m| m == mark);
                    format!("{at} {}", if same { "same" } else { "other" })
                })
                .map_err(e)
        }
        "place_cursor" => b
            .place_cursor(s.at(5))
            .map(|_| bit(b.has_selection()).into())
            .map_err(e),
        "select_range" => b
            .select_range(s.at(1), s.at(5))
            .map(|_| selection(b))
            .map_err(e),
        "select_range backward" => b
            .select_range(s.at(5), s.at(1))
            .map(|_| selection(b))
            .map_err(e),
        "get_selection_bounds none" => Ok(selection(b)),
        "set_modified" => {
            b.set_modified(true);
            b.set_modified(true);
            Ok(bit(b.modified()).into())
        }
        "set_modified same" => {
            b.set_modified(false);
            Ok(bit(b.modified()).into())
        }
        "user_action nested" => {
            b.begin_user_action();
            b.begin_user_action();
            let inserted = b.insert(s.at(0), "U").map(|_| String::new()).map_err(e);
            b.end_user_action().unwrap();
            b.end_user_action().unwrap();
            inserted
        }
        "insert_interactive user action" => b
            .insert_interactive(s.at(0), "U", true)
            .map(|_| String::new())
            .map_err(e),
        "counts" => Ok(format!(
            "{} {} {}",
            b.character_count(),
            b.line_count(),
            bit(b.modified())
        )),
        "bounds" => {
            let (start, end) = b.bounds();
            Ok(format!(
                "{} {} {} {}",
                start.offset(),
                end.offset(),
                b.start_iter().offset(),
                b.end_iter().offset()
            ))
        }
        "get_iter_at_line" => Ok([0, 1, 2, 9]
            .map(|line| b.iter_at_line(line).offset().to_string() + " ")
            .concat()),
        "get_iter_at_offset" => Ok([-1, 0, 3, 7, 8, 99]
            .map(|o| {
                b.iter_at_offset(o)
                    .map_or("refused".into(), |i| i.offset().to_string())
                    + " "
            })
            .concat()),
        "get_iter_at_line_offset" => Ok([(0, 0), (0, 3), (1, 2), (1, 3), (5, 0), (-1, 1)]
            .map(|(l, o)| {
                b.get_iter_at_line_offset(l, o)
                    .map_or("refused".into(), |i| i.offset().to_string())
                    + " "
            })
            .concat()),
        "get_iter_at_line_index" => Ok([(0, 0), (0, 3), (1, 2), (1, 3), (5, 0), (-1, 1)]
            .map(|(l, o)| {
                b.get_iter_at_line_index(l, o)
                    .map_or("refused".into(), |i| i.offset().to_string())
                    + " "
            })
            .concat()),
        "get_iter_at_mark" => Ok(format!(
            "{} {}",
            b.iter_at_mark(b.named_mark("m").unwrap()).unwrap().offset(),
            b.iter_at_mark_object(&b.get_insert()).unwrap().offset()
        )),
        "insert and selection marks" => Ok(format!(
            "{} {}",
            text_or_anon(b.get_insert().get_name()),
            text_or_anon(b.get_selection_bound().get_name())
        )),
        "get_tag_table" => {
            let table = b.tag_table();
            let same = table.lookup("t") == Some(s.tag);
            Ok(format!(
                "{} {}",
                table.len(),
                if same { "t" } else { "null" }
            ))
        }
        "create_tag" => b
            .create_tag_with_values(Some("u"), &[])
            .map(|_| format!("tag {}", b.tag_table().len()))
            .map_err(|_| String::new()),
        "create_tag anonymous" => b
            .create_tag_with_values(None, &[])
            .map(|_| format!("tag {}", b.tag_table().len()))
            .map_err(|_| String::new()),
        "text property" => Ok(format!(
            "[{}] {} {}",
            escape(&b.text_property().unwrap()),
            b.cursor_position(),
            bit(b.has_selection())
        )),
        "set text property" => b
            .set_text_property("prop")
            .map(|_| String::new())
            .map_err(e),
        other => panic!("no member {other}"),
    };
    refused(result)
}

/// Rows whose GTK result also prints an argument HexTk's API has no form for: backspace's
/// revalidated iterator (HexTk returns only the flag) and get_iter_at_line(-1) (lines are usize).
fn api_shape(name: &str, want: &str) -> String {
    let (result, rest) = want.split_once('|').unwrap();
    let result = match name {
        "backspace" | "backspace start" => result.split(' ').next().unwrap().to_owned(),
        "get_iter_at_line" => result.split_once(' ').unwrap().1.to_owned(),
        _ => result.to_owned(),
    };
    format!("{result}|{rest}")
}

fn text_or_anon(name: Option<Rc<str>>) -> String {
    name.map_or("anon".to_owned(), |n| n.to_string())
}

fn mark_summary(b: &TextBuffer, handle: hex_toolkit::TextMarkHandle) -> String {
    let mark = b.mark_object(handle).unwrap();
    format!(
        "{} {}",
        text_or_anon(mark.get_name()),
        bit(mark.get_left_gravity())
    )
}

fn selection(b: &TextBuffer) -> String {
    let bounds = b.get_selection_bounds();
    format!(
        "{} {} {}",
        bit(bounds.selected),
        bounds.start.offset(),
        bounds.end.offset()
    )
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for name in names {
                let s = subject(&scene, state);
                s.clear();
                let result = member(&s, name);
                let got = format!("{result}|{}|{}", s.text(), s.take());
                let want = api_shape(name, table.want(&format!("{state}|member|{name}")));
                sweep.check(name, state, got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_buffer_insertions_emit_and_edit_like_gtk_in_every_buffer_lifecycle() {
    sweep_members(
        "buffer insertions",
        &[
            "insert",
            "insert empty",
            "insert_at_cursor",
            "insert_interactive",
            "insert_interactive locked",
            "insert_interactive_at_cursor",
            "insert_range",
            "insert_range_interactive",
            "insert_with_tags",
            "insert_with_tags_by_name",
            "insert_markup",
            "insert_pixbuf",
            "create_child_anchor",
            "insert_child_anchor",
        ],
    );
}

#[test]
fn text_buffer_deletions_emit_and_edit_like_gtk_in_every_buffer_lifecycle() {
    sweep_members(
        "buffer deletions",
        &[
            "delete",
            "delete reversed",
            "delete empty",
            "delete_interactive",
            "delete_interactive locked",
            "backspace",
            "backspace start",
            "delete_selection none",
            "delete_selection",
            "set_text",
            "set_text empty",
            "set text property",
        ],
    );
}

#[test]
fn text_buffer_tag_members_emit_like_gtk_in_every_buffer_lifecycle() {
    sweep_members(
        "buffer tags",
        &[
            "apply_tag",
            "apply_tag reversed",
            "apply_tag_by_name",
            "remove_tag",
            "remove_tag tagged",
            "remove_tag_by_name",
            "remove_all_tags",
            "get_tag_table",
            "create_tag",
            "create_tag anonymous",
        ],
    );
}

#[test]
fn text_buffer_mark_and_selection_members_emit_like_gtk_in_every_buffer_lifecycle() {
    sweep_members(
        "buffer marks",
        &[
            "create_mark",
            "create_mark anonymous",
            "move_mark",
            "move_mark_by_name",
            "move_mark same",
            "delete_mark",
            "delete_mark_by_name",
            "get_mark",
            "add_mark",
            "place_cursor",
            "select_range",
            "select_range backward",
            "get_selection_bounds none",
            "insert and selection marks",
            "get_iter_at_mark",
        ],
    );
}

#[test]
fn text_buffer_getters_modified_flag_and_user_actions_match_gtk_in_every_buffer_lifecycle() {
    sweep_members(
        "buffer getters",
        &[
            "get_text",
            "get_slice",
            "set_modified",
            "set_modified same",
            "user_action nested",
            "insert_interactive user action",
            "counts",
            "bounds",
            "get_iter_at_line",
            "get_iter_at_offset",
            "get_iter_at_line_offset",
            "get_iter_at_line_index",
            "text property",
        ],
    );
}

/// The probe's boundary inputs; Err is HexTk's typed refusal.
fn boundary(s: &Subject, name: &str) -> Result<String, String> {
    let b = &s.buffer;
    let other = TextBuffer::from_text("other").unwrap();
    let foreign = other.iter_at_offset(1).unwrap();
    let e = |error: TextBufferError| format!("{error:?}");
    match name {
        "insert foreign" => b.insert(foreign, "X").map(|_| String::new()).map_err(e),
        "delete foreign" => b.delete(s.at(1), foreign).map(|_| String::new()).map_err(e),
        "apply_tag foreign" => b
            .apply_tag(s.tag, s.at(1), foreign)
            .map(|_| String::new())
            .map_err(e),
        "apply_tag other table" => {
            let tag = other.create_tag_with_values(Some("o"), &[]).unwrap();
            b.apply_tag(tag.admission().unwrap(), s.at(1), s.at(3))
                .map(|_| String::new())
                .map_err(e)
        }
        "apply_tag_by_name unknown" => b
            .apply_tag_by_name("zz", s.at(1), s.at(3))
            .map(|_| String::new())
            .map_err(e),
        "remove_tag_by_name unknown" => b
            .remove_tag_by_name("zz", s.at(1), s.at(3))
            .map(|_| String::new())
            .map_err(e),
        "place_cursor foreign" => b.place_cursor(foreign).map(|_| String::new()).map_err(e),
        "select_range foreign" => b
            .select_range(s.at(1), foreign)
            .map(|_| String::new())
            .map_err(e),
        "create_mark foreign" => b
            .create_mark(Some("q"), foreign, TextMarkGravity::Left)
            .map(|_| "mark".into())
            .map_err(|_| "null".into()),
        "create_mark duplicate" => b
            .create_mark(Some("m"), s.at(5), TextMarkGravity::Left)
            .map(|_| {
                format!(
                    "mark {}",
                    b.iter_at_mark(b.named_mark("m").unwrap()).unwrap().offset()
                )
            })
            .map_err(e),
        "move_mark_by_name unknown" => b
            .move_mark_by_name("zz", s.at(5))
            .map(|_| String::new())
            .map_err(e),
        "delete_mark_by_name unknown" => b
            .delete_mark_by_name("zz")
            .map(|_| String::new())
            .map_err(e),
        "delete_mark insert" => b
            .delete_mark(b.insert_mark())
            .map(|_| String::new())
            .map_err(e),
        "delete_mark twice" => {
            let handle = b.named_mark("m").unwrap();
            b.delete_mark(handle).unwrap();
            s.clear();
            b.delete_mark(handle)
                .map(|_| "second ok".into())
                .map_err(|_| "second refused".into())
        }
        "add_mark twice" => {
            let mark = TextMark::new(Some("p"), true);
            b.add_mark(&mark, s.at(3)).unwrap();
            s.clear();
            b.add_mark(&mark, s.at(5))
                .map(|_| "second ok".into())
                .map_err(|_| "second refused".into())
        }
        "add_mark duplicate name" => {
            let mark = TextMark::new(Some("m"), true);
            b.add_mark(&mark, s.at(3)).map(|_| String::new()).map_err(e)
        }
        "create_tag duplicate" => b
            .create_tag_with_values(Some("t"), &[])
            .map(|_| "tag".into())
            .map_err(|_| "null".into()),
        "end_user_action unbalanced" => b.end_user_action().map(|_| String::new()).map_err(e),
        "get_iter_at_child_anchor deleted" => {
            let anchor = b.create_child_anchor(s.at(1)).unwrap();
            b.delete(s.at(1), s.at(2)).unwrap();
            s.clear();
            let found = b.iter_at_child_anchor(&anchor);
            let deleted = bit(anchor.get_deleted());
            found
                .map(|_| format!("{deleted} ok"))
                .map_err(|_| format!("{deleted} refused"))
        }
        "insert_child_anchor twice" => {
            let anchor = TextChildAnchor::new();
            b.insert_child_anchor(s.at(1), &anchor).unwrap();
            s.clear();
            b.insert_child_anchor(s.at(3), &anchor)
                .map(|_| "second ok".into())
                .map_err(|_| "second refused".into())
        }
        "insert_range foreign target" => {
            let image = b.snapshot();
            b.insert_range(foreign, &image, s.at(0), s.at(2))
                .map(|_| String::new())
                .map_err(e)
        }
        "insert_range other buffer" => {
            let image = other.snapshot();
            let (start, end) = (
                image.iter_at_offset(0).unwrap(),
                image.iter_at_offset(-1).unwrap(),
            );
            b.insert_range(s.at(7), &image, start, end)
                .map(|_| String::new())
                .map_err(e)
        }
        other => panic!("no boundary row {other}"),
    }
}

/// GTK rows that warned ("refused ...") may have emitted or moved marks before refusing; HexTk
/// refuses up front (text kept, nothing logged). Rows GTK accepted compare in full.
fn boundary_want(gtk: &str) -> (bool, String) {
    let fields: Vec<&str> = gtk.split('|').collect();
    match fields[0].strip_prefix("refused") {
        Some(detail) => (true, format!("{}|{}|[]", detail.trim(), fields[1])),
        None => (false, gtk.to_owned()),
    }
}

#[test]
fn text_buffer_guarded_inputs_are_refused_without_change_where_gtk_refuses() {
    on_scenario_stack(|| {
        let all = format!(
            "{}\n{}\n{}",
            section(TABLE, "fresh"),
            section(TABLE, "viewed"),
            section(TABLE, "orphaned")
        );
        let table = ProbeTable::parse(&all, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new("buffer boundary");
        for state in STATES {
            for (key, want) in table.rows() {
                let Some(name) = key.strip_prefix(&format!("{state}|boundary|")) else {
                    continue;
                };
                let s = subject(&scene, state);
                s.clear();
                let (refused, want) = boundary_want(want);
                let result = boundary(&s, name);
                let detail = match &result {
                    Ok(value) => value.clone(),
                    Err(value)
                        if value.starts_with("second")
                            || value.ends_with("refused")
                            || value == "null" =>
                    {
                        value.clone()
                    }
                    Err(_) => String::new(),
                };
                let got = format!("{detail}|{}|{}", s.text(), s.take());
                let state_label =
                    format!("{state} {}", if refused { "refused" } else { "accepted" });
                sweep.check(name, &state_label, got, want);
                if refused {
                    sweep.check(name, "typed refusal", result.is_err(), true);
                }
            }
        }
        sweep.finish();
    });
}
