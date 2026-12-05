//! Module: hex_toolkit.tests.verify_gtk.r03.text_misc_more
//! Purpose: Sweep GtkTextIter, GtkTextMark, GtkTextTag, GtkTextAttributes and
//! GtkTextChildAnchor members at their edges against GTK 3.24 (end iterators, stale and
//! dropped buffers, empty names, built-in marks, detached and removed tags, shared tab arrays,
//! anchors outliving their view or their text).
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/text_misc_more.c (probes/text_misc_more.out),
//! each on a fresh "abc def" buffer with tag "t" over [1,3) and an empty tag "u"; the log holds
//! tag-changed and event emissions. Stale rows follow the gtk-k04 rule (GTK warns or crashes;
//! HexTk refuses with StaleIter and keeps).

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_attributes::{TextAttributes, TextTabArray};
use hex_toolkit::text_buffer::{TextChildAnchor, TextIterMoveKind};
use hex_toolkit::text_tag::{
    TextTag, TextTagClass, TextTagEvent, TextTagPropertyAssignment, TextTagTableChangeKind,
};
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter, TextMark, TextTagHandle};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/text_misc_more.out");
/// Stale iterator rows (gtk-k04 rule): GTK warns about the invalidated iterator and crashes;
/// HexTk refuses with StaleIter and changes nothing.
const STALE_ROWS: [(&str, &str); 1] = [("begins_tag stale", "refused |[]")];

type Log = Rc<RefCell<Vec<String>>>;

struct Subject {
    buffer: Option<TextBuffer>,
    t: TextTagHandle,
    u: TextTagHandle,
    log: Log,
}

impl Subject {
    fn b(&self) -> &TextBuffer {
        self.buffer.as_ref().unwrap()
    }

    fn at(&self, offset: i64) -> TextIter {
        self.b().iter_at_offset(offset).unwrap()
    }
}

fn subject() -> Subject {
    let buffer = TextBuffer::from_text("abc def").unwrap();
    let weight = TextTagPropertyAssignment {
        name: "weight".to_owned(),
        value: TextTagValue::I32(700),
    };
    let t = buffer
        .create_tag_with_values(Some("t"), &[weight])
        .unwrap()
        .admission()
        .unwrap();
    let u = buffer
        .create_tag_with_values(Some("u"), &[])
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(
            t,
            buffer.iter_at_offset(1).unwrap(),
            buffer.iter_at_offset(3).unwrap(),
        )
        .unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    buffer.tag_table().connect_tag_changed(move |event| {
        if let TextTagTableChangeKind::PropertiesChanged { size_changed, .. } = event.change.kind {
            sink.borrow_mut()
                .push(format!("tag-changed:{}", u8::from(size_changed)));
        }
    });
    Subject {
        buffer: Some(buffer),
        t,
        u,
        log,
    }
}

fn bit(value: bool) -> u8 {
    u8::from(value)
}

fn mark_state(mark: &TextMark) -> String {
    format!(
        "{} {} {} {}",
        mark.get_name()
            .map_or("null".to_owned(), |n| format!("[{n}]")),
        bit(mark.get_left_gravity()),
        bit(mark.get_visible()),
        bit(mark.get_deleted())
    )
}

struct EventClass(Log);

impl TextTagClass for EventClass {
    fn event(&self, _tag: &TextTag, event: &TextTagEvent) -> bool {
        self.0
            .borrow_mut()
            .push(format!("vfunc event@{}", event.iter.offset()));
        false
    }
}

fn row(s: &mut Subject, name: &str) -> Result<String, TextBufferError> {
    Ok(match name {
        "iter assign" => {
            let (a, mut b) = (s.at(2), s.at(0));
            b.assign(a);
            let image = s.b().snapshot();
            format!("{} {}", b.offset(), bit(a.equal(b, &image)?))
        }
        "iter assign end" => {
            let (a, mut b) = (s.at(-1), s.at(0));
            b.assign(a);
            format!("{} {}", b.offset(), bit(b.is_end(&s.b().snapshot())?))
        }
        "iter copy" => {
            let mut a = s.at(5);
            let copy = a;
            a.move_by(&s.b().snapshot(), TextIterMoveKind::ForwardChars, 1)?;
            format!("{} {}", copy.offset(), a.offset())
        }
        "iter copy end" => {
            let copy = s.at(-1);
            format!("{} {}", copy.offset(), bit(copy.is_end(&s.b().snapshot())?))
        }
        "iter free after buffer" => {
            let copy = s.at(1);
            s.buffer = None;
            let _ = copy;
            "freed".to_owned()
        }
        "iter equal ends" => {
            let image = s.b().snapshot();
            let ends = s.at(-1).equal(s.at(7), &image)?;
            let other = s.at(0).equal(s.at(-1), &image)?;
            format!("{} {}", bit(ends), bit(other))
        }
        "iter equal stale" => {
            let (a, b) = (s.at(2), s.at(2));
            s.b().insert(s.at(0), "X")?;
            bit(a.equal(b, &s.b().snapshot())?).to_string()
        }
        "begins_tag" => {
            let image = s.b().snapshot();
            format!(
                "{} {} {} {}",
                bit(s.at(1).starts_tag(Some(s.t), &image)?),
                bit(s.at(1).starts_tag(None, &image)?),
                bit(s.at(2).starts_tag(Some(s.t), &image)?),
                bit(s.at(0).starts_tag(None, &image)?)
            )
        }
        "begins_tag edges" => {
            let image = s.b().snapshot();
            format!(
                "{} {} {}",
                bit(s.at(-1).starts_tag(None, &image)?),
                bit(s.at(1).starts_tag(Some(s.u), &image)?),
                bit(s.at(-1).starts_tag(Some(s.t), &image)?)
            )
        }
        "begins_tag stale" => {
            let a = s.at(1);
            s.b().insert(s.at(0), "X")?;
            bit(a.starts_tag(Some(s.t), &s.b().snapshot())?).to_string()
        }
        "mark empty name" => mark_state(&TextMark::new(Some(""), true)),
        "mark builtin" => format!(
            "{} / {}",
            mark_state(&s.b().get_insert()),
            mark_state(&s.b().get_selection_bound())
        ),
        "mark visible twice" => {
            let mark = TextMark::new(Some("v"), false);
            mark.set_visible(true)?;
            mark.set_visible(true)?;
            mark_state(&mark)
        }
        "mark insert hidden" => {
            let mark = s.b().get_insert();
            mark.set_visible(false)?;
            mark_state(&mark)
        }
        "mark properties" => {
            let mark = TextMark::new(Some("p"), true);
            s.b().add_mark(&mark, s.at(2))?;
            s.b().delete_mark(mark.admission().unwrap())?;
            format!(
                "{} {} []",
                mark.get_name().unwrap(),
                bit(mark.get_left_gravity())
            )
        }
        "tag empty name" => {
            let tag = TextTag::new(Some("")).unwrap();
            format!(
                "[{}]",
                tag.name().map_or("null".to_owned(), |n| n.to_string())
            )
        }
        "tag changed detached" => {
            let tag = TextTag::new(Some("d")).unwrap();
            tag.changed(true);
            tag.changed(false);
            "done".to_owned()
        }
        "tag changed twice" => {
            let tag = s.b().tag_table().tag(s.t).unwrap();
            tag.changed(true);
            tag.changed(true);
            "done".to_owned()
        }
        "tag name property" => {
            let tag = TextTag::new(Some("n")).unwrap();
            let notes: Log = Rc::default();
            let sink = notes.clone();
            tag.connect_notify(None, move |event| {
                sink.borrow_mut().push(event.property.to_owned())
            })
            .unwrap();
            s.b().tag_table().add(&tag).unwrap();
            let _ = tag.set_priority(0);
            let name = tag.name().unwrap();
            format!("{name} [{}]", notes.borrow().join(","))
        }
        n if n.starts_with("tag event") => {
            let tag = TextTag::new(Some("e")).unwrap();
            tag.set_class(Some(Rc::new(EventClass(s.log.clone()))));
            let handle = if n.contains("detached") {
                None
            } else {
                Some(s.b().tag_table().add(&tag).unwrap())
            };
            let sink = s.log.clone();
            tag.connect_event(move |event| {
                sink.borrow_mut()
                    .push(format!("event@{}", event.iter.offset()));
                false
            });
            if n.contains("removed") {
                s.b().tag_table().remove(handle.unwrap()).unwrap();
            }
            let image = s.b().snapshot();
            let offset = if n.ends_with("end") { 7 } else { 1 };
            let event = TextTagEvent {
                object: Rc::new(s.b().clone()),
                event: GdkEvent::new(GdkEventType::ButtonPress),
                image: image.clone(),
                iter: image.iter_at_offset(offset).unwrap(),
            };
            bit(tag.event(&event)?).to_string()
        }
        "attributes copy defaults" => {
            let copy = TextAttributes::new().copy();
            let v = copy.values();
            format!(
                "{} {} {} {}",
                v.left_margin,
                v.justification as u8,
                bit(v.editable),
                bit(v.tabs.is_some())
            )
        }
        "attributes copy tabs" => {
            let a = TextAttributes::new();
            let mut values = a.values();
            values.tabs = Some(TextTabArray::new(true, &[8, 16]).unwrap());
            a.replace_values(values);
            let copy = a.copy();
            let tabs = copy.values().tabs.map_or(0, |t| t.positions.len());
            format!("{tabs} own")
        }
        "attributes ref twice" => {
            let a = TextAttributes::new();
            let (first, second) = (a.clone(), a.clone());
            let mut values = a.values();
            values.left_margin = 3;
            a.replace_values(values);
            drop((first, second));
            a.values().left_margin.to_string()
        }
        "anchor widgets unviewed" => {
            let anchor = s.b().create_child_anchor(s.at(2))?;
            format!(
                "{} {}",
                anchor.get_widgets().len(),
                bit(anchor.get_deleted())
            )
        }
        "anchor widgets after view" | "anchor deleted widgets" => {
            let view = TextView::new_with_buffer(s.b().clone()).unwrap();
            let anchor: TextChildAnchor = s.b().create_child_anchor(s.at(2))?;
            view.add_child_at_anchor(OwnedWidget::new(Label::new("c")), &anchor)
                .unwrap();
            if n_is_deleted(name) {
                s.b().delete(s.at(2), s.at(3))?;
                let widgets = anchor.get_widgets().len();
                let deleted = bit(anchor.get_deleted());
                view.widget().destroy();
                format!("{widgets} {deleted}")
            } else {
                let live = anchor.get_widgets().len();
                view.widget().destroy();
                format!("{live} {}", anchor.get_widgets().len())
            }
        }
        other => panic!("no row {other}"),
    })
}

fn n_is_deleted(name: &str) -> bool {
    name == "anchor deleted widgets"
}

fn sweep(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 1);
        let mut sweep = Sweep::new(title);
        for name in names {
            let mut s = subject();
            s.log.borrow_mut().clear();
            let field = row(&mut s, name).unwrap_or_else(|_| "refused ".to_owned());
            let got = format!("{field}|[{}]", s.log.borrow().join(","));
            let mut want = table.want(name).to_owned();
            if let Some((_, named)) = STALE_ROWS.iter().find(|(m, _)| m == name) {
                want = (*named).to_owned();
            }
            sweep.check(name, "edge", got, want);
        }
        sweep.finish();
    });
}

#[test]
fn text_iterators_assign_copy_free_and_test_tags_at_the_buffer_ends_like_gtk() {
    sweep(
        "iter edges",
        &[
            "iter assign",
            "iter assign end",
            "iter copy",
            "iter copy end",
            "iter free after buffer",
            "iter equal ends",
            "begins_tag",
            "begins_tag edges",
            "begins_tag stale",
        ],
    );
}

#[test]
fn text_iterator_equality_of_stale_iterators_answers_like_gtk() {
    sweep("iter stale equality", &["iter equal stale"]);
}

#[test]
fn text_marks_take_empty_names_builtin_marks_and_repeated_visibility_like_gtk() {
    sweep(
        "mark edges",
        &[
            "mark empty name",
            "mark builtin",
            "mark visible twice",
            "mark insert hidden",
            "mark properties",
        ],
    );
}

#[test]
fn text_tags_take_empty_names_detached_changes_and_events_on_removed_tags_like_gtk() {
    sweep(
        "tag edges",
        &[
            "tag empty name",
            "tag changed detached",
            "tag changed twice",
            "tag name property",
            "tag event",
            "tag event end",
            "tag event detached",
            "tag event removed",
        ],
    );
}

#[test]
fn text_attributes_and_child_anchors_copy_share_and_outlive_their_owners_like_gtk() {
    sweep(
        "attributes and anchor edges",
        &[
            "attributes copy defaults",
            "attributes copy tabs",
            "attributes ref twice",
            "anchor widgets unviewed",
            "anchor widgets after view",
            "anchor deleted widgets",
        ],
    );
}
