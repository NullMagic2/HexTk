//! Module: hex_toolkit.tests.verify_gtk.k04.iter
//! Purpose: Sweep the GtkTextIter getters at every offset, every motion from every offset with
//! several counts, the setters with out-of-range values, comparisons, text access, search,
//! find_char and stale iterators against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: One tagged buffer (probes/iter_sweep.out from V/probes/gtk-k04/iter_sweep.c):
//! "Hi wörld. Next one!\nαβγ éx\n\nend" with a combining acute, tags bold [3,8) weight 700,
//! hidden [10,14) invisible, locked [20,23) not editable, lang [0,2) language fr. An iterator
//! is stale once the buffer is edited after it was taken; GTK warns (or crashes) there.

use crate::gtk_k04_support::{locale_language, section};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::TextSearchFlags;
use hex_toolkit::text_tag::TextTagPropertyAssignment;
use hex_toolkit::{TextBuffer, TextBufferSnapshot, TextIter, TextIterMoveKind, TextTagHandle};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/iter_sweep.out");
pub const TEXT: &str = "Hi wörld. Next one!\nαβγ e\u{301}x\n\nend";
const END: i64 = 32;

pub struct Fixture {
    pub buffer: TextBuffer,
    pub bold: TextTagHandle,
}

fn tag(buffer: &TextBuffer, name: &str, property: &str, value: TextTagValue) -> TextTagHandle {
    let assignment = TextTagPropertyAssignment {
        name: property.to_owned(),
        value,
    };
    let tag = buffer
        .create_tag_with_values(Some(name), &[assignment])
        .unwrap();
    tag.admission().unwrap()
}

pub fn fixture() -> Fixture {
    let buffer = TextBuffer::from_text(TEXT).unwrap();
    let bold = tag(&buffer, "bold", "weight", TextTagValue::I32(700));
    let hidden = tag(&buffer, "hidden", "invisible", TextTagValue::Bool(true));
    let locked = tag(&buffer, "locked", "editable", TextTagValue::Bool(false));
    let lang = tag(
        &buffer,
        "lang",
        "language",
        TextTagValue::Text(Some("fr".into())),
    );
    for (handle, start, end) in [
        (bold, 3, 8),
        (hidden, 10, 14),
        (locked, 20, 23),
        (lang, 0, 2),
    ] {
        let image = buffer.snapshot();
        let first = image.iter_at_offset(start).unwrap();
        let second = image.iter_at_offset(end).unwrap();
        buffer.apply_tag(handle, first, second).unwrap();
    }
    Fixture { buffer, bold }
}

fn at(image: &TextBufferSnapshot, offset: i64) -> TextIter {
    image.iter_at_offset(offset).unwrap()
}

fn bit(value: Result<bool, impl std::fmt::Debug>) -> &'static str {
    match value {
        Ok(true) => "1",
        Ok(false) => "0",
        Err(_) => "refused",
    }
}

fn number<E>(value: Result<usize, E>) -> String {
    value.map_or("refused".to_owned(), |n| n.to_string())
}

fn names(image: &TextBufferSnapshot, entries: Vec<hex_toolkit::TextTagEntry>) -> String {
    let names: Vec<String> = entries
        .iter()
        .map(|entry| {
            image
                .tag_table()
                .entry(entry.handle)
                .ok()
                .and_then(|tag| tag.tag.name.as_deref().map(str::to_owned))
                .unwrap_or_else(|| "?".to_owned())
        })
        .collect();
    format!("[{}]", names.join(","))
}

/// The probe's getters() rows for one iterator, keyed by group.
fn getters(
    fixture: &Fixture,
    image: &TextBufferSnapshot,
    i: TextIter,
) -> Vec<(&'static str, String)> {
    let character = i
        .get_char(image)
        .map_or("refused".to_owned(), |c| format!("U+{:04X}", u32::from(c)));
    let pos = [
        number(i.get_offset(image)),
        number(i.get_line(image)),
        number(i.get_line_offset(image)),
        number(i.get_line_index(image)),
        number(i.get_visible_line_offset(image)),
        number(i.get_visible_line_index(image)),
        number(i.get_chars_in_line(image)),
        number(i.get_bytes_in_line(image)),
        character,
        bit(i.is_start(image)).to_owned(),
        bit(i.is_end(image)).to_owned(),
        bit(i.starts_line(image)).to_owned(),
        bit(i.ends_line(image)).to_owned(),
        bit(i.is_cursor_position(image)).to_owned(),
    ];
    let words = [
        bit(i.starts_word(image)),
        bit(i.ends_word(image)),
        bit(i.inside_word(image)),
        bit(i.starts_sentence(image)),
        bit(i.ends_sentence(image)),
        bit(i.inside_sentence(image)),
    ];
    let list = |value: Result<Vec<hex_toolkit::TextTagEntry>, _>| {
        value.map_or("refused".to_owned(), |entries| names(image, entries))
    };
    let language = i
        .get_language(image, None)
        .map_or("refused".to_owned(), |l| l.unwrap_or_else(|| "null".into()));
    let tags = [
        bit(i.has_tag(fixture.bold, image)).to_owned(),
        bit(i.starts_tag(Some(fixture.bold), image)).to_owned(),
        bit(i.ends_tag(Some(fixture.bold), image)).to_owned(),
        bit(i.toggles_tag(Some(fixture.bold), image)).to_owned(),
        bit(i.starts_tag(None, image)).to_owned(),
        bit(i.ends_tag(None, image)).to_owned(),
        bit(i.toggles_tag(None, image)).to_owned(),
        list(i.get_tags(image)),
        list(i.get_toggled_tags(image, true)),
        list(i.get_toggled_tags(image, false)),
        bit(i.editable(true, image)).to_owned(),
        bit(i.editable(false, image)).to_owned(),
        bit(i.can_insert(true, image)).to_owned(),
        language,
    ];
    let objects = [
        i.get_child_anchor(image)
            .map_or("refused", |a| if a.is_some() { "anchor" } else { "null" }),
        i.get_pixbuf(image)
            .map_or("refused", |p| if p.is_some() { "pixbuf" } else { "null" }),
        i.get_buffer(image).map_or("refused", |b| match b {
            Some(b) if b.same_buffer(&fixture.buffer) => "buffer",
            _ => "null",
        }),
    ];
    vec![
        ("pos", pos.join(" ")),
        ("words", words.join(" ")),
        ("tags", tags.join(" ")),
        ("objects", objects.join(" ")),
    ]
}

/// GTK prints the language of untagged text under LC_ALL=C ("c"); the runner's locale is used.
fn localize(want: &str) -> String {
    match want.rsplit_once(' ') {
        Some((rest, "c")) => format!("{rest} {}", locale_language()),
        _ => want.to_owned(),
    }
}

fn sweep_getters(title: &str, groups: &[&str]) {
    let table = ProbeTable::parse(&section(TABLE, "live"), 3);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new(title);
    for offset in 0..=END {
        for (group, got) in getters(&fixture, &image, at(&image, offset)) {
            if !groups.contains(&group) {
                continue;
            }
            let want = localize(table.want(&format!("live|{offset}|{group}")));
            sweep.check(group, &offset.to_string(), got, want);
        }
    }
    sweep.finish();
}

#[test]
fn text_iter_position_getters_match_gtk_at_every_offset() {
    sweep_getters("iter position getters", &["pos"]);
}

#[test]
fn text_iter_word_and_sentence_getters_match_gtk_at_every_offset() {
    sweep_getters("iter word and sentence getters", &["words"]);
}

#[test]
fn text_iter_tag_language_and_object_getters_match_gtk_at_every_offset() {
    sweep_getters("iter tag getters", &["tags", "objects"]);
}

const SINGLES: [(&str, TextIterMoveKind); 16] = [
    ("forward_char", TextIterMoveKind::ForwardChars),
    ("backward_char", TextIterMoveKind::BackwardChars),
    ("forward_word_end", TextIterMoveKind::ForwardWordEnds),
    ("backward_word_start", TextIterMoveKind::BackwardWordStarts),
    (
        "forward_visible_word_end",
        TextIterMoveKind::ForwardVisibleWordEnds,
    ),
    (
        "backward_visible_word_start",
        TextIterMoveKind::BackwardVisibleWordStarts,
    ),
    (
        "forward_sentence_end",
        TextIterMoveKind::ForwardSentenceEnds,
    ),
    (
        "backward_sentence_start",
        TextIterMoveKind::BackwardSentenceStarts,
    ),
    (
        "forward_cursor_position",
        TextIterMoveKind::ForwardCursorPositions,
    ),
    (
        "backward_cursor_position",
        TextIterMoveKind::BackwardCursorPositions,
    ),
    (
        "forward_visible_cursor_position",
        TextIterMoveKind::ForwardVisibleCursorPositions,
    ),
    (
        "backward_visible_cursor_position",
        TextIterMoveKind::BackwardVisibleCursorPositions,
    ),
    ("forward_line", TextIterMoveKind::ForwardLines),
    ("backward_line", TextIterMoveKind::BackwardLines),
    (
        "forward_visible_line",
        TextIterMoveKind::ForwardVisibleLines,
    ),
    (
        "backward_visible_line",
        TextIterMoveKind::BackwardVisibleLines,
    ),
];

/// The counted twin of each single motion (forward_char -> forward_chars).
fn counted_name(single: &str) -> String {
    match single {
        "forward_char" => "forward_chars".to_owned(),
        "backward_char" => "backward_chars".to_owned(),
        other => format!("{other}s"),
    }
}

const COUNTS: [i32; 4] = [2, -1, 0, 100];

fn moved(result: Result<bool, impl std::fmt::Debug>, i: TextIter, before: usize) -> String {
    match result {
        Ok(moved) => format!("{} {}", u8::from(moved), i.offset()),
        Err(_) if i.offset() == before => "refused kept".to_owned(),
        Err(_) => "refused moved".to_owned(),
    }
}

fn sweep_motions(title: &str, kinds: &[&str], counted: bool) {
    let table = ProbeTable::parse(&section(TABLE, "move"), 3);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new(title);
    for (name, kind) in SINGLES
        .iter()
        .filter(|(n, _)| kinds.iter().any(|k| n.contains(k)))
    {
        for offset in 0..=END {
            let start = offset as usize;
            if !counted {
                let mut i = at(&image, offset);
                let got = moved(i.move_by(&image, *kind, 1), i, start);
                let want = table.want(&format!("move|{name}|{offset}"));
                sweep.check(name, &offset.to_string(), got.as_str(), want);
                continue;
            }
            for count in COUNTS {
                let mut i = at(&image, offset);
                let got = moved(i.move_by(&image, *kind, count), i, start);
                let member = format!("{} {count}", counted_name(name));
                let want = table.want(&format!("move|{member}|{offset}"));
                sweep.check(&member, &offset.to_string(), got.as_str(), want);
            }
        }
    }
    sweep.finish();
}

#[test]
fn text_iter_single_char_word_and_sentence_motions_match_gtk_from_every_offset() {
    sweep_motions("iter single motions", &["_char", "word", "sentence"], false);
}

#[test]
fn text_iter_single_cursor_and_line_motions_match_gtk_from_every_offset() {
    sweep_motions("iter single cursor motions", &["cursor", "line"], false);
}

#[test]
fn text_iter_counted_char_and_word_motions_match_gtk_for_every_count() {
    sweep_motions("iter counted char motions", &["_char", "word"], true);
}

#[test]
fn text_iter_counted_sentence_and_cursor_motions_match_gtk_for_every_count() {
    sweep_motions("iter counted cursor motions", &["sentence", "cursor"], true);
}

#[test]
fn text_iter_counted_line_motions_match_gtk_for_every_count() {
    sweep_motions("iter counted line motions", &["_line"], true);
}

#[test]
fn text_iter_line_end_tag_toggle_and_end_motions_match_gtk_from_every_offset() {
    let table = ProbeTable::parse(&section(TABLE, "move"), 3);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new("iter toggle motions");
    for offset in 0..=END {
        let start = offset as usize;
        let state = offset.to_string();
        let mut rows: Vec<(&str, String)> = Vec::new();
        let mut i = at(&image, offset);
        rows.push((
            "forward_to_line_end",
            moved(i.forward_to_line_end(&image), i, start),
        ));
        for (label, tag) in [("bold", Some(fixture.bold)), ("any", None)] {
            let mut i = at(&image, offset);
            let got = moved(i.forward_to_tag_toggle(&image, tag), i, start);
            rows.push((
                if label == "bold" {
                    "forward_to_tag_toggle bold"
                } else {
                    "forward_to_tag_toggle any"
                },
                got,
            ));
            let mut i = at(&image, offset);
            let got = moved(i.backward_to_tag_toggle(&image, tag), i, start);
            rows.push((
                if label == "bold" {
                    "backward_to_tag_toggle bold"
                } else {
                    "backward_to_tag_toggle any"
                },
                got,
            ));
        }
        let mut i = at(&image, offset);
        let got = match i.forward_to_end(&image) {
            Ok(()) => format!("- {}", i.offset()),
            Err(_) => "refused".to_owned(),
        };
        rows.push(("forward_to_end", got));
        for (member, got) in rows {
            let want = table.want(&format!("move|{member}|{offset}"));
            sweep.check(member, &state, got.as_str(), want);
        }
    }
    sweep.finish();
}

type Setter =
    fn(&mut TextIter, &TextBufferSnapshot, i32) -> Result<(), hex_toolkit::TextBufferError>;

const SETTERS: [(&str, Setter); 6] = [
    ("set_offset", TextIter::set_offset),
    ("set_line", TextIter::set_line),
    ("set_line_offset", TextIter::set_line_offset),
    ("set_line_index", TextIter::set_line_index),
    ("set_visible_line_offset", TextIter::set_visible_line_offset),
    ("set_visible_line_index", TextIter::set_visible_line_index),
];

/// A setter GTK refuses with a warning or critical may still move the iterator (a byte index
/// inside a character lands there, "this will crash the text buffer"); HexTk refuses and keeps.
fn refused_setter_want(gtk: &str, start: &str) -> String {
    match gtk.strip_prefix("refused ") {
        Some(_) => format!("refused {start}"),
        None => gtk.to_owned(),
    }
}

#[test]
fn text_iter_setters_clamp_or_refuse_out_of_range_positions_like_gtk() {
    let table = ProbeTable::parse(&section(TABLE, "set"), 3);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new("iter setters");
    for (key, want) in table.rows() {
        let Some(rest) = key.strip_prefix("set|") else {
            continue;
        };
        let (call, start) = rest.split_once('|').unwrap();
        let (name, value) = call.split_once(' ').unwrap();
        let setter = SETTERS.iter().find(|(n, _)| *n == name).unwrap().1;
        let mut i = at(&image, start.parse().unwrap());
        let got = match setter(&mut i, &image, value.parse().unwrap()) {
            Ok(()) => i.offset().to_string(),
            Err(_) => format!("refused {}", i.offset()),
        };
        sweep.check(call, start, got, refused_setter_want(want, start));
    }
    assert!(sweep.rows() > 100, "setter rows");
    sweep.finish();
}

#[test]
fn text_iter_compare_order_range_and_text_access_match_gtk() {
    let table = ProbeTable::parse(&section(TABLE, "cmp"), 2);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new("iter comparisons");
    for (a, b) in [(0, 0), (3, 8), (8, 3), (32, 0), (5, 5)] {
        let (first, second) = (at(&image, a), at(&image, b));
        let (mut lo, mut hi) = (first, second);
        lo.order(&mut hi, &image).unwrap();
        let compare = first.compare(second, &image).unwrap() as i8;
        let text = |value: Result<String, _>| {
            value.map_or("refused".to_owned(), |t: String| t.replace('\n', "\\n"))
        };
        let got = format!(
            "{compare} {} {} {} {} [{}] [{}] [{}] [{}]",
            bit(first.equal(second, &image)),
            lo.offset(),
            hi.offset(),
            bit(at(&image, 5).in_range(first, second, &image)),
            text(first.get_text(second, &image)),
            text(first.get_slice(second, &image)),
            text(first.get_visible_text(second, &image)),
            text(first.get_visible_slice(second, &image)),
        );
        let want = table.want(&format!("cmp|{a} {b}"));
        sweep.check("compare", &format!("{a} {b}"), got.as_str(), want);
    }
    sweep.finish();
}

#[test]
fn text_iter_search_and_find_char_match_gtk_for_flags_limits_and_directions() {
    let search = format!("{}\n{}", section(TABLE, "search"), section(TABLE, "find"));
    let table = ProbeTable::parse(&search, 2);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new("iter search");
    let case = TextSearchFlags::CASE_INSENSITIVE;
    let visible = TextSearchFlags::VISIBLE_ONLY;
    let none = TextSearchFlags::ALL;
    let rows: [(&str, TextSearchFlags, i64, i64, bool); 18] = [
        ("o", none, 0, -1, true),
        ("o", none, 5, -1, true),
        ("O", case, 0, -1, true),
        ("O", none, 0, -1, true),
        ("Next", none, 0, -1, true),
        ("Next", visible, 0, -1, true),
        ("Hi . one", visible, 0, -1, true),
        ("o", none, 0, 10, true),
        ("one!\nα", none, 0, -1, true),
        ("", none, 4, -1, true),
        ("e", none, 32, -1, false),
        ("e", none, 12, -1, false),
        ("E", case, 32, -1, false),
        ("e", none, 32, 30, false),
        ("ö", none, 0, -1, true),
        ("o", case, 0, -1, true),
        ("x", none, 32, 0, false),
        ("zz", none, 0, -1, true),
    ];
    for (k, (query, flags, start, limit, forward)) in rows.into_iter().enumerate() {
        let i = at(&image, start);
        let limit = (limit >= 0).then(|| at(&image, limit));
        let found = if forward {
            i.forward_search(&image, query, flags, limit)
        } else {
            i.backward_search(&image, query, flags, limit)
        };
        let got = match found {
            Ok(Some(m)) => format!("{} {}", m.start.offset(), m.end.offset()),
            Ok(None) => "none".to_owned(),
            Err(_) => "refused".to_owned(),
        };
        sweep.check(
            query,
            &k.to_string(),
            got.as_str(),
            table.want(&format!("search|{k}")),
        );
    }
    let limit = at(&image, 15);
    for start in [0, 2, 19, 31, 32] {
        let finds: [(&str, bool, bool); 4] = [
            ("forward space", true, false),
            ("backward space", false, false),
            ("forward never limit", true, true),
            ("backward never limit", false, true),
        ];
        for (label, forward, never) in finds {
            let mut i = at(&image, start);
            let predicate = |c: char| !never && c.is_whitespace();
            let bounded = never.then_some(limit);
            let found = if forward {
                i.forward_find_char(&image, predicate, bounded)
            } else {
                i.backward_find_char(&image, predicate, bounded)
            };
            let got = format!("{} {}", bit(found), i.offset());
            let key = format!("find|{label} {start}");
            sweep.check(label, &start.to_string(), got.as_str(), table.want(&key));
        }
    }
    sweep.finish();
}

#[test]
#[ignore = "question: GTK does not check that compare/equal/in_range iterators share a buffer \
            (returns 0/FALSE without a warning); HexTk refuses with ForeignHandle"]
fn text_iter_foreign_iterators_compare_like_gtk() {
    let table = ProbeTable::parse(&section(TABLE, "cmp"), 2);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let other = TextBuffer::from_text("foreign").unwrap();
    let foreign = other.snapshot().iter_at_offset(2).unwrap();
    let (a, b) = (at(&image, 2), at(&image, 6));
    let mut sweep = Sweep::new("iter foreign");
    let compare = match a.compare(foreign, &image) {
        Ok(std::cmp::Ordering::Equal) => "0",
        Ok(_) => "nonzero",
        Err(_) => "refused",
    };
    sweep.check(
        "compare",
        "foreign",
        compare,
        table.want("cmp|foreign compare"),
    );
    sweep.check(
        "equal",
        "foreign",
        bit(a.equal(foreign, &image)),
        table.want("cmp|foreign equal"),
    );
    let inside = bit(foreign.in_range(a, b, &image));
    sweep.check(
        "in_range",
        "foreign",
        inside,
        table.want("cmp|foreign in_range"),
    );
    sweep.finish();
}

/// An iterator at offset 5 made stale by an edit at the end and its removal, as stale_at().
fn stale(buffer: &TextBuffer) -> (TextIter, Rc<TextBufferSnapshot>) {
    let iter = buffer.iter_at_offset(5).unwrap();
    buffer.insert(buffer.end_iter(), "z").unwrap();
    let image = buffer.snapshot();
    let last = image.iter_at_offset(END).unwrap();
    buffer.delete(last, buffer.end_iter()).unwrap();
    (iter, buffer.snapshot())
}

/// Stale rows: GTK warns ("refused") or crashes on a stale iterator. HexTk's typed refusal
/// (TextBufferError::StaleIter, iterator kept) stands for both; a GTK crash is never encoded.
fn stale_want(gtk: &str) -> &'static str {
    assert!(
        gtk.starts_with("refused") || gtk == "crash",
        "GTK took a stale iterator: {gtk}"
    );
    "refused kept"
}

#[test]
fn text_iter_stale_iterators_are_refused_and_kept_where_gtk_warns_or_crashes() {
    let table = ProbeTable::parse(&section(TABLE, "stale"), 2);
    let fixture = fixture();
    let mut sweep = Sweep::new("iter stale");
    let rows: Vec<(String, String)> = table
        .rows()
        .filter(|(key, _)| key.starts_with("stale|"))
        .map(|(key, want)| (key.to_owned(), want.to_owned()))
        .collect();
    assert_eq!(rows.len(), 58, "one probe row per stale call");
    let (i, image) = stale(&fixture.buffer);
    for ((name, kind), n) in SINGLES.iter().zip(1..) {
        let mut moving = i;
        let got = moved(moving.move_by(&image, *kind, 1), moving, 5);
        let mut counted = i;
        let counted_got = moved(counted.move_by(&image, *kind, 2), counted, 5);
        sweep.check(name, "stale", got.as_str(), stale_want(&rows[n].1));
        let counted_want = stale_want(&rows[n + 17].1);
        sweep.check(
            &counted_name(name),
            "stale",
            counted_got.as_str(),
            counted_want,
        );
    }
    let mut end = i;
    sweep.check(
        "forward_to_line_end",
        "stale",
        moved(end.forward_to_line_end(&image), end, 5).as_str(),
        stale_want(&rows[17].1),
    );
    for ((name, setter), n) in SETTERS.iter().zip(34..) {
        let mut moving = i;
        let got = moved(setter(&mut moving, &image, 1).map(|()| true), moving, 5);
        sweep.check(name, "stale", got.as_str(), stale_want(&rows[n].1));
    }
    let other = at(&image, 8);
    let refused = |ok: bool| if ok { "taken" } else { "refused kept" };
    let checks: [(&str, bool, usize); 8] = [
        (
            "getters",
            getters(&fixture, &image, i)
                .iter()
                .any(|(_, row)| row.split(' ').any(|v| v != "refused")),
            0,
        ),
        ("compare", i.compare(other, &image).is_ok(), 40),
        ("get_text", i.get_text(other, &image).is_ok(), 41),
        (
            "copy then get_offset",
            {
                let copy = i;
                copy.get_offset(&image).is_ok()
            },
            42,
        ),
        (
            "forward_to_end",
            {
                let mut e = i;
                e.forward_to_end(&image).is_ok() || e.offset() != 5
            },
            43,
        ),
        (
            "forward_search",
            i.forward_search(&image, "o", TextSearchFlags::ALL, None)
                .is_ok(),
            44,
        ),
        (
            "forward_to_tag_toggle",
            {
                let mut t = i;
                t.forward_to_tag_toggle(&image, Some(fixture.bold)).is_ok() || t.offset() != 5
            },
            45,
        ),
        ("in_range", other.in_range(i, other, &image).is_ok(), 47),
    ];
    for (name, taken, n) in checks {
        let got = refused(taken);
        sweep.check(name, "stale", got, stale_want(&rows[n].1));
    }
    let mut find = i;
    let found = find.forward_find_char(&image, char::is_whitespace, None);
    sweep.check(
        "forward_find_char",
        "stale",
        moved(found, find, 5).as_str(),
        stale_want(&rows[46].1),
    );
    let mut back = i;
    let found = back.backward_find_char(&image, char::is_whitespace, None);
    let got = moved(found, back, 5);
    sweep.check(
        "backward_find_char",
        "stale",
        got.as_str(),
        stale_want(&rows[48].1),
    );
    let searched = i
        .backward_search(&image, "o", TextSearchFlags::ALL, None)
        .is_ok();
    sweep.check(
        "backward_search",
        "stale",
        refused(searched),
        stale_want(&rows[49].1),
    );
    let mut toggle = i;
    let found = toggle.backward_to_tag_toggle(&image, Some(fixture.bold));
    let got = moved(found, toggle, 5);
    sweep.check(
        "backward_to_tag_toggle",
        "stale",
        got.as_str(),
        stale_want(&rows[50].1),
    );
    // Row 51 (equal) is GTK's unchecked comparison, like the foreign question.
    let values = hex_toolkit::text_attributes::TextAttributes::new();
    let got = refused(i.get_attributes(&image, &values).is_ok());
    sweep.check("get_attributes", "stale", got, stale_want(&rows[52].1));
    let texts: [(&str, bool, usize); 3] = [
        ("get_slice", i.get_slice(other, &image).is_ok(), 53),
        (
            "get_visible_slice",
            i.get_visible_slice(other, &image).is_ok(),
            54,
        ),
        (
            "get_visible_text",
            i.get_visible_text(other, &image).is_ok(),
            55,
        ),
    ];
    for (name, taken, n) in texts {
        sweep.check(name, "stale", refused(taken), stale_want(&rows[n].1));
    }
    let (mut first, mut second) = (i, other);
    let ordered = first.order(&mut second, &image).is_ok() || first.offset() != 5;
    sweep.check("order", "stale", refused(ordered), stale_want(&rows[56].1));
    let marks = i.get_marks(&fixture.buffer).is_ok();
    sweep.check(
        "get_marks",
        "stale",
        refused(marks),
        stale_want(&rows[57].1),
    );
    sweep.finish();
}

#[test]
fn text_iter_attributes_resolve_tags_over_defaults_like_gtk_at_every_offset() {
    let table = ProbeTable::parse(&section(TABLE, "attrs"), 2);
    let fixture = fixture();
    let image = fixture.buffer.snapshot();
    let mut sweep = Sweep::new("iter attributes");
    for offset in 0..=END {
        let values = hex_toolkit::text_attributes::TextAttributes::new();
        let changed = at(&image, offset).get_attributes(&image, &values);
        let v = values.values();
        let weight = v.font.as_ref().map_or(400, |font| font.weight);
        let got = format!(
            "{} {weight} {} {} {}",
            bit(changed),
            u8::from(v.invisible),
            u8::from(v.editable),
            v.language.unwrap_or_else(|| "null".into())
        );
        let want = localize(table.want(&format!("attrs|{offset}")));
        sweep.check("get_attributes", &offset.to_string(), got, want);
    }
    sweep.finish();
}

#[test]
fn text_iter_marks_list_the_marks_at_each_position_like_gtk() {
    let table = ProbeTable::parse(&section(TABLE, "marks"), 2);
    let fixture = fixture();
    let buffer = &fixture.buffer;
    let left = hex_toolkit::TextMarkGravity::Left;
    let right = hex_toolkit::TextMarkGravity::Right;
    buffer
        .create_mark(Some("m4"), buffer.iter_at_offset(4).unwrap(), left)
        .unwrap();
    buffer
        .create_mark(Some("n4"), buffer.iter_at_offset(4).unwrap(), right)
        .unwrap();
    let image = buffer.snapshot();
    let mut sweep = Sweep::new("iter marks");
    for offset in [0, 4, 5, 32] {
        let marks = at(&image, offset).get_marks(buffer).unwrap();
        let mut names: Vec<String> = marks
            .iter()
            .map(|m| m.get_name().map_or("anon".to_owned(), |n| n.to_string()))
            .collect();
        names.sort();
        // GTK documents the list as "not in any meaningful order": compare the sorted names.
        let want = table.want(&format!("marks|{offset}"));
        let mut wanted: Vec<&str> = want.trim_matches(['[', ']']).split(',').collect();
        wanted.retain(|name| !name.is_empty());
        wanted.sort_unstable();
        let got = format!("[{}]", names.join(","));
        sweep.check(
            "get_marks",
            &offset.to_string(),
            got,
            format!("[{}]", wanted.join(",")),
        );
    }
    sweep.finish();
}
