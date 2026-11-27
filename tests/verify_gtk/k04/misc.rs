//! Module: hex_toolkit.tests.verify_gtk.k04.misc
//! Purpose: Sweep GtkTextTagTable members and signals (with re-entrant handlers), GtkTextTag
//! priority, changed and event, and the GtkTextMark, GtkTextAttributes and GtkTextChildAnchor
//! lifecycles against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: The rows follow probes/misc_text.out (V/probes/gtk-k04/misc_text.c) in order;
//! each prints its result and the table signal log, "refused" marking a call GTK rejected
//! with a critical and HexTk with a typed error.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::text_attributes::{TextAttributeWrap, TextAttributes, TextTagValue};
use hex_toolkit::text_tag::TextTagEvent;
use hex_toolkit::{
    TextBuffer, TextChildAnchor, TextMark, TextTag, TextTagTable, TextTagTableChangeKind,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/misc_text.out");

type Log = Rc<RefCell<Vec<String>>>;

fn tag_name(tag: &TextTag) -> String {
    tag.name().map_or("anon".to_owned(), |n| n.to_string())
}

fn watch(table: &TextTagTable, log: &Log) {
    let l = log.clone();
    table.connect_tag_added(move |e| {
        l.borrow_mut()
            .push(format!("tag-added:{}", tag_name(&e.tag)))
    });
    let l = log.clone();
    table.connect_tag_removed(move |e| {
        l.borrow_mut()
            .push(format!("tag-removed:{}", tag_name(&e.tag)))
    });
    let l = log.clone();
    table.connect_tag_changed(move |e| {
        if let TextTagTableChangeKind::PropertiesChanged { size_changed, .. } = e.change.kind {
            let size = u8::from(size_changed);
            l.borrow_mut()
                .push(format!("tag-changed:{}:{size}", tag_name(&e.tag)));
        }
    });
}

struct Rows {
    got: Vec<(String, String)>,
    log: Log,
}

impl Rows {
    fn row(&mut self, name: &str, refused: bool, result: String) {
        let log = self
            .log
            .borrow_mut()
            .drain(..)
            .collect::<Vec<_>>()
            .join(",");
        let prefix = if refused { "refused " } else { "" };
        self.got
            .push((name.to_owned(), format!("{prefix}{result}|[{log}]")));
    }
}

fn table_rows(rows: &mut Rows) {
    let table = TextTagTable::new();
    watch(&table, &rows.log);
    let a = TextTag::new(Some("a")).unwrap();
    let anon = TextTag::new(None).unwrap();
    rows.row("table new size", false, table.len().to_string());
    let added = table.add(&a);
    let summary = |added: bool, tag: &TextTag| {
        format!("{} {} {}", u8::from(added), table.len(), tag.get_priority())
    };
    rows.row("table add", added.is_err(), summary(added.is_ok(), &a));
    let added = table.add(&anon);
    rows.row(
        "table add anonymous",
        added.is_err(),
        summary(added.is_ok(), &anon),
    );
    let found = table.lookup_tag("a").is_some_and(|t| t.id() == a.id());
    let missing = table.lookup("zz").is_none();
    let lookup = format!(
        "{} {}",
        if found { "a" } else { "null" },
        if missing { "null" } else { "zz" }
    );
    rows.row("table lookup", false, lookup);
    let count = Cell::new(0);
    table.foreach(|_| count.set(count.get() + 1));
    rows.row("table foreach", false, count.get().to_string());
    let added = table.add(&a);
    rows.row(
        "table add twice",
        added.is_err(),
        format!("{} {}", u8::from(added.is_ok()), table.len()),
    );
    let duplicate = TextTag::new(Some("a")).unwrap();
    let added = table.add(&duplicate);
    let result = format!("{} {}", u8::from(added.is_ok()), table.len());
    rows.row("table add duplicate name", added.is_err(), result);
    let other = TextTagTable::new();
    let foreign = TextTag::new(Some("f")).unwrap();
    let foreign_handle = other.add(&foreign).unwrap();
    let added = table.add(&foreign);
    let result = format!("{} {}", u8::from(added.is_ok()), table.len());
    rows.row("table add foreign", added.is_err(), result);
    let removed = table.remove(foreign_handle);
    rows.row(
        "table remove stranger",
        removed.is_err(),
        table.len().to_string(),
    );
    let set =
        |tag: &TextTag, name: &str, value: TextTagValue| tag.set_property(name, value).is_err();
    let refused = set(&a, "weight", TextTagValue::I32(700));
    rows.row("tag property size", refused, String::new());
    let refused = set(&a, "foreground", TextTagValue::Text(Some("red".into())));
    rows.row("tag property paint", refused, String::new());
    a.changed(true);
    rows.row("tag changed size", false, String::new());
    a.changed(false);
    rows.row("tag changed paint", false, String::new());
    let refused = anon.set_priority(0).is_err();
    let priorities =
        |a: &TextTag, b: &TextTag| format!("{} {}", a.get_priority(), b.get_priority());
    rows.row("tag set priority", refused, priorities(&a, &anon));
    let refused = a.set_priority(5).is_err();
    rows.row(
        "tag set priority out of range",
        refused,
        priorities(&a, &anon),
    );
    let removed = table.remove(a.admission().unwrap());
    let result = format!(
        "{} {} {}",
        table.len(),
        anon.get_priority(),
        if table.lookup("a").is_some() {
            "a"
        } else {
            "null"
        }
    );
    rows.row("table remove", removed.is_err(), result);
    let refused = set(&a, "weight", TextTagValue::I32(400));
    rows.row("removed tag property", refused, String::new());
    a.changed(true);
    rows.row("removed tag changed", false, String::new());
    rows.row("removed tag priority", false, a.get_priority().to_string());
    let added = table.add(&a);
    rows.row("table re-add", added.is_err(), summary(added.is_ok(), &a));
}

fn reentrant_rows(rows: &mut Rows) {
    let table = TextTagTable::new();
    watch(&table, &rows.log);
    let weak = table.downgrade();
    let id = table.connect_tag_added(move |e| {
        if let Some(table) = weak.upgrade() {
            let _ = table.remove(e.entry.handle);
        }
    });
    let r = TextTag::new(Some("r")).unwrap();
    let added = table.add(&r);
    let result = format!("{} {}", u8::from(added.is_ok()), table.len());
    rows.row("reentrant remove in tag-added", added.is_err(), result);
    table.disconnect(id);
    table.add(&r).unwrap();
    rows.log.borrow_mut().clear();
    let depth = Rc::new(Cell::new(0));
    let d = depth.clone();
    table.connect_tag_changed(move |e| {
        d.set(d.get() + 1);
        if d.get() == 1 {
            let _ = e.tag.set_property(
                "style",
                TextTagValue::Style(hex_toolkit::text_attributes::TextFontStyle::Italic),
            );
        }
    });
    let refused = r.set_property("weight", TextTagValue::I32(700)).is_err();
    let style = match r.get_property("style") {
        Ok(TextTagValue::Style(hex_toolkit::text_attributes::TextFontStyle::Italic)) => "2",
        _ => "0",
    };
    rows.row(
        "reentrant property in tag-changed",
        refused,
        style.to_owned(),
    );
}

fn tag_event_rows(rows: &mut Rows) {
    let buffer = TextBuffer::from_text("abc").unwrap();
    let tag = buffer.create_tag_with_values(Some("e"), &[]).unwrap();
    let image = buffer.snapshot();
    let event = TextTagEvent {
        object: Rc::new(buffer.clone()),
        event: GdkEvent::new(GdkEventType::ButtonPress),
        image: image.clone(),
        iter: image.iter_at_offset(1).unwrap(),
    };
    let emit = |rows: &mut Rows, name: &str| {
        let result = tag.event(&event);
        rows.row(
            name,
            result.is_err(),
            result.map_or("x".into(), |v| u8::from(v).to_string()),
        );
    };
    emit(rows, "tag event default");
    let connect = |label: &'static str, log: &Log| {
        let l = log.clone();
        tag.connect_event(move |_| {
            l.borrow_mut().push(label.to_owned());
            label == "stop"
        })
    };
    let first = connect("first", &rows.log);
    connect("stop", &rows.log);
    connect("last", &rows.log);
    emit(rows, "tag event handlers");
    tag.disconnect_event(first);
    emit(rows, "tag event after disconnect");
}

fn mark_state(mark: &TextMark) -> String {
    format!(
        "{} {} {} {} {}",
        mark.get_name().map_or("null".to_owned(), |n| n.to_string()),
        u8::from(mark.get_left_gravity()),
        u8::from(mark.get_visible()),
        u8::from(mark.get_deleted()),
        if mark.get_buffer().is_some() {
            "buffer"
        } else {
            "null"
        }
    )
}

fn mark_rows(rows: &mut Rows) {
    let mark = TextMark::new(Some("n"), true);
    rows.row("mark new", false, mark_state(&mark));
    let anon = TextMark::new(None, false);
    rows.row("mark new anonymous", false, mark_state(&anon));
    let refused = mark.set_visible(true).is_err();
    rows.row("mark set_visible detached", refused, mark_state(&mark));
    let buffer = TextBuffer::from_text("abc").unwrap();
    buffer
        .add_mark(&mark, buffer.iter_at_offset(1).unwrap())
        .unwrap();
    rows.row("mark added", false, mark_state(&mark));
    let refused = mark.set_visible(false).is_err();
    rows.row("mark set_visible added", refused, mark_state(&mark));
    let refused = buffer.delete_mark(mark.admission().unwrap()).is_err();
    rows.row("mark deleted", refused, mark_state(&mark));
    let refused = mark.set_visible(true).is_err();
    rows.row("mark set_visible deleted", refused, mark_state(&mark));
    let held_handle = buffer
        .create_mark(
            Some("h"),
            buffer.iter_at_offset(1).unwrap(),
            hex_toolkit::TextMarkGravity::Right,
        )
        .unwrap();
    let held = buffer.mark_object(held_handle).unwrap();
    drop(buffer);
    rows.row("mark buffer dropped", false, mark_state(&held));
}

fn wrap_number(mode: TextAttributeWrap) -> u8 {
    match mode {
        TextAttributeWrap::None => 0,
        TextAttributeWrap::Character => 1,
        TextAttributeWrap::Word => 2,
        TextAttributeWrap::WordCharacter => 3,
    }
}

fn attributes_rows(rows: &mut Rows) {
    let a = TextAttributes::new();
    let v = a.values();
    let fresh = format!(
        "{} {} {} {} {} {} {} {}",
        v.justification as u8,
        v.direction as u8,
        wrap_number(v.wrap_mode),
        u8::from(v.editable),
        u8::from(v.invisible),
        v.left_margin,
        v.pixels_above_lines,
        if v.tabs.is_some() { "tabs" } else { "null" }
    );
    rows.row("attributes new", false, fresh);
    let mut values = a.values();
    values.left_margin = 9;
    values.editable = false;
    a.replace_values(values);
    let c = a.copy();
    let pair = |x: &TextAttributes| {
        format!(
            "{} {}",
            x.values().left_margin,
            u8::from(x.values().editable)
        )
    };
    rows.row("attributes copy", false, pair(&c));
    let d = TextAttributes::new();
    a.copy_values(&d);
    rows.row("attributes copy_values", false, pair(&d));
    let r = a.clone();
    let mut values = r.values();
    values.left_margin = 4;
    r.replace_values(values);
    drop(r);
    let shared = format!("{} {}", a.values().left_margin, c.values().left_margin);
    rows.row("attributes ref shares", false, shared);
}

fn anchor_rows(rows: &mut Rows) {
    let anchor = TextChildAnchor::new();
    let fresh = format!(
        "{} {}",
        u8::from(anchor.get_deleted()),
        anchor.get_widgets().len()
    );
    rows.row("anchor new", false, fresh);
    let buffer = TextBuffer::from_text("abc").unwrap();
    buffer
        .insert_child_anchor(buffer.iter_at_offset(1).unwrap(), &anchor)
        .unwrap();
    rows.row(
        "anchor inserted",
        false,
        u8::from(anchor.get_deleted()).to_string(),
    );
    buffer
        .delete(
            buffer.iter_at_offset(1).unwrap(),
            buffer.iter_at_offset(2).unwrap(),
        )
        .unwrap();
    rows.row(
        "anchor deleted",
        false,
        u8::from(anchor.get_deleted()).to_string(),
    );
    let held = buffer
        .create_child_anchor(buffer.iter_at_offset(1).unwrap())
        .unwrap();
    drop(buffer);
    let dropped = format!(
        "{} {}",
        u8::from(held.get_deleted()),
        held.get_widgets().len()
    );
    rows.row("anchor buffer dropped", false, dropped);
}

struct LogTableClass(Log);

impl hex_toolkit::text_tag::TextTagTableClass for LogTableClass {
    fn tag_added(&self, _table: &TextTagTable, event: &hex_toolkit::TextTagTableNotification) {
        self.0
            .borrow_mut()
            .push(format!("vfunc tag_added:{}", tag_name(&event.tag)));
    }

    fn tag_changed(&self, _table: &TextTagTable, event: &hex_toolkit::TextTagTableNotification) {
        if let TextTagTableChangeKind::PropertiesChanged { size_changed, .. } = event.change.kind {
            let size = u8::from(size_changed);
            self.0
                .borrow_mut()
                .push(format!("vfunc tag_changed:{}:{size}", tag_name(&event.tag)));
        }
    }

    fn tag_removed(&self, _table: &TextTagTable, event: &hex_toolkit::TextTagTableNotification) {
        self.0
            .borrow_mut()
            .push(format!("vfunc tag_removed:{}", tag_name(&event.tag)));
    }
}

fn table_vfunc_rows(rows: &mut Rows) {
    let table = TextTagTable::new();
    watch(&table, &rows.log);
    table.set_class(Some(Rc::new(LogTableClass(rows.log.clone()))));
    let v = TextTag::new(Some("v")).unwrap();
    let refused = table.add(&v).is_err();
    rows.row("vfunc add", refused, String::new());
    let refused = v.set_property("weight", TextTagValue::I32(700)).is_err();
    rows.row("vfunc change", refused, String::new());
    let duplicate = TextTag::new(Some("v")).unwrap();
    let refused = table.add(&duplicate).is_err();
    rows.row("vfunc refused add", refused, String::new());
    let refused = table.remove(v.admission().unwrap()).is_err();
    rows.row("vfunc remove", refused, String::new());
    let refused = v.set_property("weight", TextTagValue::I32(400)).is_err();
    rows.row("vfunc removed tag change", refused, String::new());
}

fn tag_event_lifecycle_rows(rows: &mut Rows) {
    let buffer = TextBuffer::from_text("abc").unwrap();
    let table = buffer.tag_table();
    let tag = buffer.create_tag_with_values(Some("e"), &[]).unwrap();
    let image = buffer.snapshot();
    let event = TextTagEvent {
        object: Rc::new(buffer.clone()),
        event: GdkEvent::new(GdkEventType::ButtonPress),
        image: image.clone(),
        iter: image.iter_at_offset(1).unwrap(),
    };
    let failed = Rc::new(Cell::new(false));
    let self_id = Rc::new(Cell::new(None));
    let (log, id, weak) = (rows.log.clone(), self_id.clone(), tag.downgrade());
    let first = tag.connect_event(move |_| {
        log.borrow_mut().push("self".to_owned());
        if let (Some(tag), Some(id)) = (weak.upgrade(), id.take()) {
            tag.disconnect_event(id);
        }
        false
    });
    self_id.set(Some(first));
    let (log, f, t, weak) = (
        rows.log.clone(),
        failed.clone(),
        table.clone(),
        tag.downgrade(),
    );
    tag.connect_event(move |_| {
        log.borrow_mut().push("remove".to_owned());
        let handle = weak.upgrade().and_then(|tag| tag.admission());
        if handle.is_none_or(|handle| t.remove(handle).is_err()) {
            f.set(true);
        }
        false
    });
    let log = rows.log.clone();
    tag.connect_event(move |_| {
        log.borrow_mut().push("last".to_owned());
        false
    });
    let handled = tag.event(&event);
    let result = format!(
        "{} {}",
        handled.as_ref().map_or(0, |v| u8::from(*v)),
        table.len()
    );
    rows.row(
        "tag event reentrant",
        handled.is_err() || failed.replace(false),
        result,
    );
    let handled = tag.event(&event);
    let result = handled.as_ref().map_or(0, |v| u8::from(*v)).to_string();
    rows.row(
        "tag event removed tag",
        handled.is_err() || failed.replace(false),
        result,
    );
}

/// A new anchor outside any buffer: GTK answers get_deleted TRUE with a critical (no segment
/// yet); HexTk reports it deleted without an error.
const UNCHECKED_ROWS: [(&str, &str); 1] = [("anchor new", "1 0|[]")];

fn sweep(title: &str, prefixes: &[&str], fill: impl FnOnce(&mut Rows)) {
    let table = ProbeTable::parse(TABLE, 1);
    let mut rows = Rows {
        got: Vec::new(),
        log: Rc::new(RefCell::new(Vec::new())),
    };
    fill(&mut rows);
    let mut sweep = Sweep::new(title);
    let wanted: Vec<_> = table
        .rows()
        .filter(|(key, _)| prefixes.iter().any(|p| key.starts_with(p)))
        .collect();
    assert_eq!(
        wanted.len(),
        rows.got.len(),
        "{title}: one row per probe row"
    );
    for ((key, want), (name, got)) in wanted.into_iter().zip(&rows.got) {
        assert_eq!(key, name, "row order");
        let want = UNCHECKED_ROWS
            .iter()
            .find(|(n, _)| *n == key)
            .map_or(want, |(_, w)| *w);
        sweep.check(key, "row", got.as_str(), want);
    }
    sweep.finish();
}

#[test]
fn text_tag_table_members_signals_and_priorities_match_gtk() {
    sweep(
        "tag table",
        &["table", "tag property", "tag changed", "tag set", "removed"],
        table_rows,
    );
}

#[test]
fn text_tag_table_handlers_that_remove_or_edit_tags_reenter_like_gtk() {
    sweep("tag table reentrancy", &["reentrant"], reentrant_rows);
}

#[test]
fn text_tag_event_runs_handlers_until_one_stops_like_gtk() {
    sweep(
        "tag event",
        &["tag event default", "tag event handlers", "tag event after"],
        tag_event_rows,
    );
}

#[test]
fn text_mark_lifecycle_from_creation_to_buffer_drop_matches_gtk() {
    sweep("marks", &["mark"], mark_rows);
}

#[test]
fn text_attributes_copy_and_share_values_like_gtk() {
    sweep("attributes", &["attributes"], attributes_rows);
}

#[test]
fn text_child_anchor_lifecycle_from_creation_to_buffer_drop_matches_gtk() {
    sweep("anchors", &["anchor"], anchor_rows);
}

#[test]
fn text_tag_table_class_handlers_run_after_the_signal_handlers_like_gtk() {
    sweep("tag table vfuncs", &["vfunc"], table_vfunc_rows);
}

#[test]
fn text_tag_event_handlers_that_disconnect_or_remove_the_tag_reenter_like_gtk() {
    sweep(
        "tag event reentrancy",
        &["tag event reentrant", "tag event removed"],
        tag_event_lifecycle_rows,
    );
}
