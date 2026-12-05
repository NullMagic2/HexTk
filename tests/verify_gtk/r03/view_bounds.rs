//! Module: hex_toolkit.tests.verify_gtk.r03.view_bounds
//! Purpose: Sweep the GtkTextView accessors and queries at their edges (extreme and repeated
//! writes, iterators at the buffer ends, coordinates outside the text, strangers and deleted
//! anchors) against GTK 3.24, unrealized, mapped and destroyed before any realize.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh view of "line one\nline two two\nthree" in the state
//! (probes/view_bounds.out from V/probes/gtk2-r03/view_bounds.c) and prints value|notify names;
//! a refusal marks the row "refused" as GTK's warnings do. Metric-dependent pixels print
//! "sized" (fixture line metrics are an open k04 difference); early rows skip GTK's writes.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::text_attributes::{TextAttributeWrap, TextJustification, TextTabArray};
use hex_toolkit::text_view::{TextView, TextViewWindowType};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::{TextBuffer, TextIter, TextMarkGravity};
use std::cell::Cell;
use std::fmt::Display;
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_bounds.out");
const TEXT: &str = "line one\nline two two\nthree";
const KEY_A: u32 = 0x61;
const SETTLE: Duration = Duration::from_millis(50);
/// Members swept destroyed before realize (reads, plus the named rows below); the other early
/// rows are GTK's disposed view taking writes, which terminal destroy refuses.
const EARLY_MEMBERS: [&str; 5] = [
    "visible_rect",
    "window_type",
    "display_line_ends",
    "move_child",
    "filter_release",
];
/// Terminal destroy: a destroyed view refuses layout queries, children and its input method;
/// GTK's disposed view lays out again, parents the child and filters the key.
const EARLY_ROWS: [(&str, &str); 3] = [
    ("display_line_ends", "refused x 0 x 0 x 27 x|[]"),
    ("move_child", "refused orphan stranger refused|[]"),
    ("filter_release", "refused x 27|[]"),
];
/// GTK warns here only from GDK's keymap lookup for a windowless key event (no display yet).
const KEYMAP_ONLY_WARNINGS: [(&str, &str); 2] = [
    ("unrealized", "filter_release"),
    ("unrealized", "filter_read_only"),
];

/// Layout queries on a view destroyed after mapping answer from its last live layout (the
/// mapped row, as in gtk-k04); GTK's disposed view warns with zero or garbage results.
const LAST_LAYOUT_MEMBERS: [&str; 4] = [
    "iter_location",
    "line_yrange",
    "line_at_y",
    "cursor_locations",
];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Unrealized,
    Mapped,
    Early,
    Destroyed,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Unrealized => "unrealized",
            State::Mapped => "mapped",
            State::Early => "early",
            State::Destroyed => "destroyed",
        }
    }
}

struct Row<'a> {
    view: &'a TextView,
    buffer: &'a TextBuffer,
    toplevel: Option<&'a Window>,
    refused: Cell<bool>,
}

impl Row<'_> {
    fn v<T: Display, E>(&self, value: Result<T, E>) -> String {
        match value {
            Ok(value) => value.to_string(),
            Err(_) => {
                self.refused.set(true);
                "x".to_owned()
            }
        }
    }

    fn ok<T, E>(&self, value: Result<T, E>) -> bool {
        let failed = value.is_err();
        if failed {
            self.refused.set(true);
        }
        !failed
    }

    fn at(&self, offset: i64) -> TextIter {
        self.buffer.iter_at_offset(offset).unwrap()
    }

    fn end(&self) -> TextIter {
        self.buffer.iter_at_offset(-1).unwrap()
    }
}

fn bit(value: bool) -> u8 {
    u8::from(value)
}

fn sized(value: i32) -> &'static str {
    if value > 0 { "sized" } else { "empty" }
}

fn wrap_number(mode: TextAttributeWrap) -> i32 {
    match mode {
        TextAttributeWrap::None => 0,
        TextAttributeWrap::Character => 1,
        TextAttributeWrap::Word => 2,
        TextAttributeWrap::WordCharacter => 3,
    }
}

fn justification_number(value: TextJustification) -> i32 {
    match value {
        TextJustification::Left => 0,
        TextJustification::Right => 1,
        TextJustification::Center => 2,
        TextJustification::Fill => 3,
    }
}

fn window_number(window: TextViewWindowType) -> i32 {
    match window {
        TextViewWindowType::Private => 0,
        TextViewWindowType::Widget => 1,
        TextViewWindowType::Text => 2,
        TextViewWindowType::Left => 3,
        TextViewWindowType::Right => 4,
        TextViewWindowType::Top => 5,
        TextViewWindowType::Bottom => 6,
    }
}

fn key_event(kind: GdkEventType, keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: char::from_u32(keyval).unwrap().to_string().into_bytes(),
        })
        .unwrap();
    event
}

fn flags(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "accepts_tab" => {
            row.ok(view.set_accepts_tab(false));
            row.ok(view.set_accepts_tab(false));
            bit(view.get_accepts_tab()).to_string()
        }
        "cursor_visible" => {
            row.ok(view.set_cursor_visible(false));
            row.ok(view.set_cursor_visible(false));
            bit(view.get_cursor_visible()).to_string()
        }
        "editable" => {
            row.ok(view.set_editable(false));
            row.ok(view.set_editable(false));
            bit(view.get_editable()).to_string()
        }
        "monospace" => {
            row.ok(view.set_monospace(true));
            row.ok(view.set_monospace(true));
            bit(view.get_monospace()).to_string()
        }
        "overwrite" => {
            row.ok(view.set_overwrite(true));
            row.ok(view.set_overwrite(true));
            bit(view.get_overwrite()).to_string()
        }
        _ => numbers(row, name),
    }
}

fn numbers(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "bottom_margin" => {
            row.ok(view.set_bottom_margin(-5));
            let a = view.get_bottom_margin();
            row.ok(view.set_bottom_margin(i32::MAX));
            row.ok(view.set_bottom_margin(i32::MAX));
            format!("{a} {}", view.get_bottom_margin())
        }
        "right_margin" => {
            row.ok(view.set_right_margin(-5));
            let a = view.get_right_margin();
            row.ok(view.set_right_margin(i32::MAX));
            row.ok(view.set_right_margin(i32::MAX));
            format!("{a} {}", view.get_right_margin())
        }
        "left_margin" => {
            row.ok(view.set_left_margin(i32::MAX));
            row.ok(view.set_left_margin(i32::MAX));
            view.get_left_margin().to_string()
        }
        "top_margin" => {
            row.ok(view.set_top_margin(i32::MAX));
            row.ok(view.set_top_margin(0));
            view.get_top_margin().to_string()
        }
        "indent" => {
            row.ok(view.set_indent(i32::MIN));
            view.get_indent().to_string()
        }
        "pixels_below_lines" => {
            row.ok(view.set_pixels_below_lines(-3));
            let a = view.get_pixels_below_lines();
            row.ok(view.set_pixels_below_lines(i32::MAX));
            format!("{a} {}", view.get_pixels_below_lines())
        }
        "pixels_inside_wrap" => {
            row.ok(view.set_pixels_inside_wrap(-3));
            row.ok(view.set_pixels_inside_wrap(-3));
            view.get_pixels_inside_wrap().to_string()
        }
        "pixels_above_lines" => {
            row.ok(view.set_pixels_above_lines(i32::MIN));
            view.get_pixels_above_lines().to_string()
        }
        _ => modes(row, name),
    }
}

fn modes(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "input_hints" => {
            row.ok(view.set_input_hints(EntryInputHints::NONE));
            let a = view.get_input_hints().bits();
            row.ok(view.set_input_hints(EntryInputHints::ALL_KNOWN));
            row.ok(view.set_input_hints(EntryInputHints::ALL_KNOWN));
            format!("0x{a:x} 0x{:x}", view.get_input_hints().bits())
        }
        "input_purpose" => {
            row.ok(view.set_input_purpose(EntryInputPurpose::FreeForm));
            row.ok(view.set_input_purpose(EntryInputPurpose::Terminal));
            row.ok(view.set_input_purpose(EntryInputPurpose::Terminal));
            (view.get_input_purpose() as i32).to_string()
        }
        "justification" => {
            let mut out = String::new();
            for value in [
                TextJustification::Left,
                TextJustification::Right,
                TextJustification::Center,
                TextJustification::Fill,
            ] {
                row.ok(view.set_justification(value));
                out.push_str(&justification_number(view.get_justification()).to_string());
            }
            row.ok(view.set_justification(TextJustification::Fill));
            out
        }
        "wrap_mode" => {
            let mut out = String::new();
            for value in [
                TextAttributeWrap::None,
                TextAttributeWrap::Character,
                TextAttributeWrap::Word,
                TextAttributeWrap::WordCharacter,
            ] {
                row.ok(view.set_wrap_mode(value));
                out.push_str(&wrap_number(view.get_wrap_mode()).to_string());
            }
            row.ok(view.set_wrap_mode(TextAttributeWrap::WordCharacter));
            out
        }
        "tabs" => {
            row.ok(view.set_tabs(Some(TextTabArray::new(true, &[]).unwrap())));
            let n = view.get_tabs().map_or(-1, |t| t.positions.len() as i32);
            row.ok(view.set_tabs(None));
            row.ok(view.set_tabs(None));
            let after = if view.get_tabs().is_some() {
                "tabs"
            } else {
                "null"
            };
            format!("{n} {after}")
        }
        "default_attributes" => {
            row.ok(view.set_left_margin(-4));
            row.ok(view.set_wrap_mode(TextAttributeWrap::Character));
            let values = view.get_default_attributes().values();
            format!(
                "{} {} {} {}",
                values.left_margin,
                wrap_number(values.wrap_mode),
                bit(values.editable),
                values.pixels_above_lines
            )
        }
        _ => geometry(row, name),
    }
}

fn geometry(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "adjustments" => {
            let (h, v) = (view.get_hadjustment(), view.get_vadjustment());
            format!(
                "{:.0} {:.0} {:.0} {:.0}",
                h.get_upper(),
                h.get_page_size(),
                v.get_upper(),
                v.get_page_size()
            )
        }
        "visible_rect" => row.v(view
            .get_visible_rect()
            .map(|r| format!("{} {} {} {}", r.x, r.y, r.width, r.height))),
        "window_type" => {
            let number = |w: Option<hex_toolkit::gdk_window::GdkWindow>| {
                w.map_or(-1, |w| window_number(view.get_window_type(&w)))
            };
            let foreign = row.toplevel.and_then(|t| t.widget().get_window());
            format!(
                "{} {} {}",
                number(view.get_window(TextViewWindowType::Widget)),
                number(view.get_window(TextViewWindowType::Text)),
                number(foreign)
            )
        }
        "iter_at_position" => {
            let at = |x, y| {
                row.v(view
                    .get_iter_at_position(x, y)
                    .map(|(i, trailing, inside)| {
                        format!("{} {} {trailing}", bit(inside), i.offset())
                    }))
            };
            format!("{} {} {}", at(-20, -20), at(9000, 9000), at(9000, 0))
        }
        "iter_location" => {
            let a = row.v(view
                .get_iter_location(row.at(0))
                .map(|r| format!("{} {} {} {}", r.x, r.y, sized(r.width), sized(r.height))));
            let b = row.v(view
                .get_iter_location(row.end())
                .map(|r| format!("{} {} {}", sized(r.x), sized(r.y), sized(r.height))));
            format!("{a} {b}")
        }
        "line_yrange" => {
            let a = row.v(view
                .get_line_yrange(row.at(3))
                .map(|(y, h)| format!("{y} {}", sized(h))));
            let b = row.v(view
                .get_line_yrange(row.end())
                .map(|(y, h)| format!("{} {}", sized(y), sized(h))));
            format!("{a} {b}")
        }
        "line_at_y" => {
            let a = row.v(view
                .get_line_at_y(0)
                .map(|(i, top)| format!("{} {top}", i.offset())));
            let b = row.v(view
                .get_line_at_y(9000)
                .map(|(i, top)| format!("{} {}", i.offset(), sized(top))));
            format!("{a} {b}")
        }
        "cursor_locations" => {
            let a = row.v(view.get_cursor_locations(None).map(|(s, w)| {
                format!(
                    "{} {} {} {} {} {}",
                    sized(s.x),
                    sized(s.y),
                    s.width,
                    sized(s.height),
                    bit(w.x == s.x),
                    sized(w.height)
                )
            }));
            let b = row.v(view
                .get_cursor_locations(Some(row.end()))
                .map(|(s, w)| format!("{} {}", bit(s.x == w.x), sized(s.y))));
            format!("{a} {b}")
        }
        _ => motion(row, name),
    }
}

fn motion(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "display_line_ends" => {
            let (mut a, mut b, mut c) = (row.at(0), row.end(), row.at(0));
            let r1 = row.v(view.backward_display_line(&mut a).map(bit));
            let r2 = row.v(view.backward_display_line_start(&mut c).map(bit));
            let r3 = row.v(view.forward_display_line_end(&mut b).map(bit));
            let r4 = row.v(view.starts_display_line(row.end()).map(bit));
            format!(
                "{r1} {} {r2} {} {r3} {} {r4}",
                a.offset(),
                c.offset(),
                b.offset()
            )
        }
        "display_line_middle" => {
            let (mut b, mut c, mut d) = (row.at(13), row.at(13), row.at(22));
            let r1 = row.v(view.backward_display_line_start(&mut b).map(bit));
            let r2 = row.v(view.forward_display_line_end(&mut c).map(bit));
            let r3 = row.v(view.starts_display_line(row.at(9)).map(bit));
            let r4 = row.v(view.forward_display_line_end(&mut d).map(bit));
            format!(
                "{r1} {} {r2} {} {r3} {r4} {}",
                b.offset(),
                c.offset(),
                d.offset()
            )
        }
        "mark_onscreen" => {
            let mark = row
                .buffer
                .create_mark(Some("far"), row.end(), TextMarkGravity::Right)
                .unwrap();
            let moved = row.v(view.move_mark_onscreen(mark).map(bit));
            let at = row.buffer.iter_at_mark(mark).unwrap().offset();
            let placed = row.v(view.place_cursor_onscreen().map(bit));
            let insert = row.buffer.iter_at_mark(row.buffer.insert_mark()).unwrap();
            format!("{moved} {at} {placed} {}", insert.offset())
        }
        "cursor_onscreen_empty" => {
            row.buffer.set_text("").unwrap();
            let placed = row.v(view.place_cursor_onscreen().map(bit));
            let moved = row.v(view.move_mark_onscreen(row.buffer.insert_mark()).map(bit));
            format!("{placed} {moved}")
        }
        _ => children(row, name),
    }
}

fn parented(label: &Label) -> &'static str {
    if label.widget().container_parent().is_some() {
        "parented"
    } else {
        "orphan"
    }
}

fn children(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "move_child" => {
            let stranger = Label::new("s");
            let child = Label::new("c");
            row.ok(view.add_child_in_window(
                OwnedWidget::new(child.clone()),
                TextViewWindowType::Text,
                1,
                2,
            ));
            row.ok(view.move_child(&child.widget(), -40, -50));
            let moved = row.ok(view.move_child(&stranger.widget(), 3, 4));
            let stranger = if moved {
                "stranger ok"
            } else {
                "stranger refused"
            };
            format!("{} {stranger}", parented(&child))
        }
        "child_anchor" => {
            let anchor = row.buffer.create_child_anchor(row.at(2)).unwrap();
            row.buffer.delete(row.at(2), row.at(3)).unwrap();
            let c = Label::new("c");
            let deleted = if row.ok(view.add_child_at_anchor(OwnedWidget::new(c.clone()), &anchor))
            {
                "deleted ok"
            } else {
                "deleted refused"
            };
            let second = row.buffer.create_child_anchor(row.at(4)).unwrap();
            let d = Label::new("d");
            row.ok(view.add_child_at_anchor(OwnedWidget::new(d.clone()), &second));
            let again = if row.ok(view.add_child_at_anchor(OwnedWidget::new(d.clone()), &second)) {
                "again ok"
            } else {
                "again refused"
            };
            format!(
                "{deleted} {} {again} {}",
                parented(&c),
                second.get_widgets().len()
            )
        }
        "filter_release" => {
            let event = key_event(GdkEventType::KeyRelease, KEY_A);
            let handled = row.v(view.im_context_filter_keypress(&event).map(bit));
            format!("{handled} {}", row.end().offset())
        }
        "filter_read_only" => {
            row.ok(view.set_editable(false));
            let event = key_event(GdkEventType::KeyPress, KEY_A);
            let handled = row.v(view.im_context_filter_keypress(&event).map(bit));
            format!("{handled} {}", row.end().offset())
        }
        "blink_and_im" => {
            row.ok(view.set_cursor_visible(false));
            row.ok(view.reset_cursor_blink());
            row.ok(view.reset_im_context());
            row.ok(view.reset_im_context());
            bit(view.get_cursor_visible()).to_string()
        }
        other => panic!("no member {other}"),
    }
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        let states = [
            State::Unrealized,
            State::Mapped,
            State::Early,
            State::Destroyed,
        ];
        for state in states {
            for name in names {
                if state == State::Early && !EARLY_MEMBERS.contains(name) {
                    continue;
                }
                if state == State::Destroyed && !LAST_LAYOUT_MEMBERS.contains(name) {
                    continue;
                }
                let buffer = TextBuffer::from_text(TEXT).unwrap();
                let view = TextView::new_with_buffer(buffer.clone()).unwrap();
                let phase = match state {
                    State::Mapped => Phase::Mapped,
                    State::Destroyed => Phase::Destroyed,
                    _ => Phase::Unrealized,
                };
                let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                if state == State::Early {
                    view.widget().destroy();
                }
                scene.settle_for(SETTLE);
                let notes = Notes::watch(&view.widget());
                let row = Row {
                    view: &view,
                    buffer: &buffer,
                    toplevel: placed.window(),
                    refused: Cell::new(false),
                };
                let result = flags(&row, name);
                let prefix = if row.refused.get() { "refused " } else { "" };
                let got = format!("{prefix}{result}|{}", notes.take());
                let source = if state == State::Destroyed {
                    State::Mapped
                } else {
                    state
                };
                let mut want = table.want(&format!("{}|{name}", source.label())).to_owned();
                if state == State::Early {
                    if let Some((_, row)) = EARLY_ROWS.iter().find(|(m, _)| m == name) {
                        want = (*row).to_owned();
                    }
                }
                if KEYMAP_ONLY_WARNINGS.contains(&(state.label(), *name)) {
                    want = want.trim_start_matches("refused ").to_owned();
                }
                sweep.check(name, state.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_flag_setters_take_repeated_writes_and_notify_once_like_gtk() {
    sweep_members(
        "view flag edges",
        &[
            "accepts_tab",
            "cursor_visible",
            "editable",
            "monospace",
            "overwrite",
        ],
    );
}

#[test]
fn text_view_margin_and_pixel_setters_take_extreme_values_like_gtk() {
    sweep_members(
        "view margin edges",
        &[
            "bottom_margin",
            "right_margin",
            "left_margin",
            "top_margin",
            "indent",
            "pixels_below_lines",
            "pixels_inside_wrap",
            "pixels_above_lines",
        ],
    );
}

#[test]
fn text_view_mode_setters_take_every_value_and_empty_tabs_like_gtk() {
    sweep_members(
        "view mode edges",
        &[
            "input_hints",
            "input_purpose",
            "justification",
            "wrap_mode",
            "tabs",
            "default_attributes",
        ],
    );
}

#[test]
fn text_view_geometry_reads_answer_like_gtk_unrealized_mapped_and_destroyed_early() {
    sweep_members(
        "view geometry edges",
        &["visible_rect", "window_type", "iter_at_position"],
    );
}

#[test]
fn text_view_adjustments_follow_the_initial_text_window_before_allocation_like_gtk() {
    sweep_members("view adjustments", &["adjustments"]);
}

#[test]
fn text_view_line_and_cursor_queries_take_buffer_ends_and_far_coordinates_like_gtk() {
    sweep_members(
        "view line query edges",
        &[
            "iter_location",
            "line_yrange",
            "line_at_y",
            "cursor_locations",
        ],
    );
}

#[test]
fn text_view_display_line_motion_and_onscreen_moves_stop_at_the_buffer_ends_like_gtk() {
    sweep_members(
        "view motion edges",
        &[
            "display_line_ends",
            "display_line_middle",
            "mark_onscreen",
            "cursor_onscreen_empty",
        ],
    );
}

#[test]
fn text_view_children_keys_and_blink_refuse_strangers_and_deleted_anchors_like_gtk() {
    sweep_members(
        "view child and input edges",
        &[
            "move_child",
            "child_anchor",
            "filter_release",
            "filter_read_only",
            "blink_and_im",
        ],
    );
}

#[test]
fn text_view_constructors_bind_a_fresh_or_shared_buffer_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("view constructors");
        let plain = TextView::new().unwrap();
        let own = plain.get_buffer();
        let got = format!("{} table|-", own.snapshot().character_count());
        sweep.check("new", "ctor", got.as_str(), table.want("ctor|new"));
        let shared = TextBuffer::from_text("shared").unwrap();
        let a = TextView::new_with_buffer(shared.clone()).unwrap();
        let b = TextView::new_with_buffer(shared.clone()).unwrap();
        a.get_buffer().insert_at_cursor("!").unwrap();
        let same = a.get_buffer().same_buffer(&b.get_buffer());
        let got = format!(
            "{} {}|-",
            bit(same),
            b.get_buffer().snapshot().character_count()
        );
        let want = table.want("ctor|new_with_buffer shared");
        sweep.check("new_with_buffer", "shared", got.as_str(), want);
        sweep.finish();
    });
}
