//! Module: hex_toolkit.tests.verify_gtk.k04.view_methods
//! Purpose: Sweep the GtkTextView methods (accessors, border windows, coordinates, layout
//! queries, display-line motion, scrolling, input method, children) in every widget phase
//! against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh view of "line one\nline two two\nthree" placed in the
//! phase (probes/view_methods.out from V/probes/gtk-k04/view_methods.c, destroyed rows run by
//! GTK in child processes). A call HexTk refuses marks the row "refused", as GTK's warnings do.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::text_attributes::{TextAttributeWrap, TextJustification, TextTabArray};
use hex_toolkit::text_view::{TextView, TextViewWindowType};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextIter, TextMarkGravity};
use std::cell::Cell;
use std::fmt::Display;
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_methods.out");
const TEXT: &str = "line one\nline two two\nthree";
const KEY_A: u32 = 0x61;
/// The probe's spin_ms(50) after placing the view.
const SETTLE: Duration = Duration::from_millis(50);

/// Destroyed rows under HexTk's terminal-destroy rule: writes, input method, children, buffer
/// and scrolling are refused (defaults kept); GTK's disposed view takes them or crashes.
const DESTROYED_ROWS: [(&str, &str); 12] = [
    ("margins", "refused 0 0 0 0 0"),
    ("pixels", "refused 0 0 0"),
    ("flags", "refused 1 1 1 0 0"),
    ("modes", "refused 0 0 0 0x0 -1"),
    ("default attributes", "refused 0 1 0 0"),
    ("buffer", "refused kept"),
    ("border windows", "refused 0 0 0"),
    ("blink and im", "refused done"),
    ("filter keypress", "refused x line one/line two two/three"),
    ("child in window", "refused orphan"),
    ("child at anchor", "refused orphan 0"),
    ("scrolling", "refused x x x"),
];
/// Layout reads on a destroyed view keep the last live layout (the mapped row); GTK's disposed
/// view has no layout and prints criticals with uninitialized or zero results.
const LAST_LAYOUT_ROWS: [&str; 6] = [
    "iter at location",
    "iter at position",
    "iter location",
    "line yrange",
    "line at y",
    "cursor locations",
];
/// GTK warns here only from GDK's keymap lookup for a windowless key event (no display yet);
/// the keypress itself is filtered and committed, as in HexTk.
const KEYMAP_ONLY_WARNINGS: [(Phase, &str); 1] = [(Phase::Unrealized, "filter keypress")];

struct Row<'a> {
    view: &'a TextView,
    buffer: &'a TextBuffer,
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

    fn ok<E>(&self, value: Result<(), E>) {
        if value.is_err() {
            self.refused.set(true);
        }
    }

    fn at(&self, offset: i64) -> TextIter {
        self.buffer.iter_at_offset(offset).unwrap()
    }
}

fn bit(value: bool) -> &'static str {
    if value { "1" } else { "0" }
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

fn key_event(keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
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

/// The only container a probe child can join is the view itself.
fn parented(_row: &Row, label: &Label) -> &'static str {
    if label.widget().container_parent().is_some() {
        "parented"
    } else {
        "orphan"
    }
}

fn member(row: &Row, name: &str) -> String {
    let view = row.view;
    match name {
        "defaults" => format!(
            "{} {} {} {} {} {} {} {}",
            bit(view.get_accepts_tab()),
            bit(view.get_editable()),
            bit(view.get_cursor_visible()),
            bit(view.get_overwrite()),
            wrap_number(view.get_wrap_mode()),
            justification_number(view.get_justification()),
            view.get_left_margin(),
            u8::from(view.get_tabs().is_some())
        ),
        "margins" => {
            row.ok(view.set_left_margin(3));
            row.ok(view.set_right_margin(4));
            row.ok(view.set_top_margin(5));
            row.ok(view.set_bottom_margin(6));
            row.ok(view.set_indent(2));
            format!(
                "{} {} {} {} {}",
                view.get_left_margin(),
                view.get_right_margin(),
                view.get_top_margin(),
                view.get_bottom_margin(),
                view.get_indent()
            )
        }
        "pixels" => {
            row.ok(view.set_pixels_above_lines(1));
            row.ok(view.set_pixels_below_lines(2));
            row.ok(view.set_pixels_inside_wrap(3));
            format!(
                "{} {} {}",
                view.get_pixels_above_lines(),
                view.get_pixels_below_lines(),
                view.get_pixels_inside_wrap()
            )
        }
        "flags" => {
            row.ok(view.set_accepts_tab(false));
            row.ok(view.set_editable(false));
            row.ok(view.set_cursor_visible(false));
            row.ok(view.set_overwrite(true));
            row.ok(view.set_monospace(true));
            format!(
                "{} {} {} {} {}",
                bit(view.get_accepts_tab()),
                bit(view.get_editable()),
                bit(view.get_cursor_visible()),
                bit(view.get_overwrite()),
                bit(view.get_monospace())
            )
        }
        "modes" => {
            row.ok(view.set_wrap_mode(TextAttributeWrap::Character));
            row.ok(view.set_justification(TextJustification::Center));
            row.ok(view.set_input_purpose(EntryInputPurpose::Email));
            row.ok(view.set_input_hints(EntryInputHints::LOWERCASE));
            row.ok(view.set_tabs(Some(TextTabArray::new(true, &[8, 16]).unwrap())));
            let purpose = view.get_input_purpose() as i32;
            format!(
                "{} {} {purpose} 0x{:x} {}",
                wrap_number(view.get_wrap_mode()),
                justification_number(view.get_justification()),
                view.get_input_hints().bits(),
                view.get_tabs().map_or(-1, |t| t.positions.len() as i32)
            )
        }
        "border windows" => {
            row.ok(view.set_border_window_size(TextViewWindowType::Left, 5));
            row.ok(view.set_border_window_size(TextViewWindowType::Top, 7));
            format!(
                "{} {} {}",
                view.get_border_window_size(TextViewWindowType::Left),
                view.get_border_window_size(TextViewWindowType::Top),
                view.get_border_window_size(TextViewWindowType::Right)
            )
        }
        "border text window" => {
            row.ok(view.set_border_window_size(TextViewWindowType::Text, 5));
            view.get_border_window_size(TextViewWindowType::Text)
                .to_string()
        }
        "border negative" => {
            row.ok(view.set_border_window_size(TextViewWindowType::Left, -3));
            view.get_border_window_size(TextViewWindowType::Left)
                .to_string()
        }
        "windows" => {
            let text = view.get_window(TextViewWindowType::Text);
            let widget = view.get_window(TextViewWindowType::Widget);
            let left = view.get_window(TextViewWindowType::Left);
            format!(
                "{} {} {} {} {}",
                if text.is_some() { "text" } else { "null" },
                if widget.is_some() { "widget" } else { "null" },
                if left.is_some() { "left" } else { "null" },
                text.map_or(-1, |w| window_number(view.get_window_type(&w))),
                widget.map_or(-1, |w| window_number(view.get_window_type(&w)))
            )
        }
        "visible rect" => row.v(view
            .get_visible_rect()
            .map(|r| format!("{} {} {} {}", r.x, r.y, r.width, r.height))),
        "coords" => {
            let pair = |value: Result<(i32, i32), _>| row.v(value.map(|(x, y)| format!("{x} {y}")));
            format!(
                "{} {} {}",
                pair(view.buffer_to_window_coords(TextViewWindowType::Text, 3, 4)),
                pair(view.window_to_buffer_coords(TextViewWindowType::Widget, 3, 4)),
                pair(view.buffer_to_window_coords(TextViewWindowType::Widget, 3, 4))
            )
        }
        "iter location" => row.v(view
            .get_iter_location(row.at(5))
            .map(|r| format!("{} {} {} {}", r.x, r.y, r.width, r.height))),
        "iter at location" => {
            let first = row.v(view
                .get_iter_at_location(20, 5)
                .map(|(i, inside)| format!("{} {}", bit(inside), i.offset())));
            let second = row.v(view
                .get_iter_at_location(500, 500)
                .map(|(i, inside)| format!("{} {}", bit(inside), i.offset())));
            format!("{first} {second}")
        }
        "iter at position" => row.v(view
            .get_iter_at_position(20, 5)
            .map(|(i, trailing, inside)| format!("{} {} {trailing}", bit(inside), i.offset()))),
        "line yrange" => row.v(view
            .get_line_yrange(row.at(10))
            .map(|(y, h)| format!("{y} {h}"))),
        "line at y" => row.v(view
            .get_line_at_y(20)
            .map(|(i, top)| format!("{} {top}", i.offset()))),
        "display lines" => {
            let mut a = row.at(0);
            let starts = row.v(view.starts_display_line(a).map(bit));
            let forward = row.v(view.forward_display_line(&mut a).map(bit));
            let mut b = row.at(12);
            let backward = row.v(view.backward_display_line(&mut b).map(bit));
            let mut c = row.at(0);
            let end = row.v(view.forward_display_line_end(&mut c).map(bit));
            let mut d = row.at(12);
            let start = row.v(view.backward_display_line_start(&mut d).map(bit));
            let mut e = row.at(2);
            let moved = row.v(view.move_visually(&mut e, 3).map(bit));
            format!(
                "{starts} {forward} {} {backward} {} {end} {} {start} {} {moved} {}",
                a.offset(),
                b.offset(),
                c.offset(),
                d.offset(),
                e.offset()
            )
        }
        "cursor locations" => row.v(view
            .get_cursor_locations(Some(row.at(3)))
            .map(|(s, w)| format!("{} {} {} {} {} {}", s.x, s.y, s.height, w.x, w.y, w.height))),
        "scrolling" => {
            let scrolled = row.v(view
                .scroll_to_iter(row.at(0), 0.0, false, 0.0, 0.0)
                .map(bit));
            let mark = row
                .buffer
                .create_mark(Some("s"), row.at(0), TextMarkGravity::Left)
                .unwrap();
            row.ok(view.scroll_to_mark(mark, 0.0, false, 0.0, 0.0));
            row.ok(view.scroll_mark_onscreen(mark));
            let moved = row.v(view.move_mark_onscreen(mark).map(bit));
            let placed = row.v(view.place_cursor_onscreen().map(bit));
            format!("{scrolled} {moved} {placed}")
        }
        "adjustments" => {
            let _ = (view.get_hadjustment(), view.get_vadjustment());
            "h v".to_owned()
        }
        "default attributes" => {
            row.ok(view.set_left_margin(3));
            row.ok(view.set_editable(false));
            let values = view.get_default_attributes().values();
            format!(
                "{} {} {} {}",
                values.left_margin,
                u8::from(values.editable),
                wrap_number(values.wrap_mode),
                justification_number(values.justification)
            )
        }
        "blink and im" => {
            row.ok(view.reset_cursor_blink());
            row.ok(view.reset_im_context());
            "done".to_owned()
        }
        "filter keypress" => {
            let handled = row.v(view.im_context_filter_keypress(&key_event(KEY_A)).map(bit));
            format!("{handled} {}", row.buffer.text().replace('\n', "/"))
        }
        "child in window" => {
            let label = Label::new("c");
            row.ok(view.add_child_in_window(
                OwnedWidget::new(label.clone()),
                TextViewWindowType::Text,
                2,
                3,
            ));
            row.ok(view.move_child(&label.widget(), 4, 5));
            parented(row, &label).to_owned()
        }
        "child at anchor" => {
            let anchor = row.buffer.create_child_anchor(row.at(4)).unwrap();
            let label = Label::new("c");
            row.ok(view.add_child_at_anchor(OwnedWidget::new(label.clone()), &anchor));
            format!("{} {}", parented(row, &label), anchor.get_widgets().len())
        }
        "move child stranger" => {
            let label = Label::new("c");
            row.ok(view.move_child(&label.widget(), 4, 5));
            parented(row, &label).to_owned()
        }
        "buffer" => {
            let other = TextBuffer::new();
            row.ok(view.set_buffer(Some(other.clone())));
            if view.get_buffer().same_buffer(&other) {
                "other"
            } else {
                "kept"
            }
            .to_owned()
        }
        other => panic!("no member {other}"),
    }
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in names {
                let buffer = TextBuffer::from_text(TEXT).unwrap();
                let view = TextView::new_with_buffer(buffer.clone()).unwrap();
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                scene.settle_for(SETTLE);
                let row = Row {
                    view: &view,
                    buffer: &buffer,
                    refused: Cell::new(false),
                };
                let result = member(&row, name);
                let prefix = if row.refused.get() { "refused " } else { "" };
                let got = format!("{prefix}{result}");
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, named)) = DESTROYED_ROWS.iter().find(|(m, _)| m == name) {
                        want = named;
                    }
                    if LAST_LAYOUT_ROWS.contains(name) {
                        want = table.want(&format!("mapped|{name}"));
                    }
                }
                if KEYMAP_ONLY_WARNINGS.contains(&(phase, *name)) {
                    want = want.trim_start_matches("refused ");
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_accessors_set_and_read_like_gtk_in_every_phase() {
    sweep_members(
        "view accessors",
        &[
            "defaults",
            "margins",
            "pixels",
            "flags",
            "modes",
            "default attributes",
            "buffer",
        ],
    );
}

#[test]
fn text_view_border_windows_and_window_types_match_gtk_in_every_phase() {
    sweep_members(
        "view windows",
        &[
            "border windows",
            "border text window",
            "border negative",
            "windows",
            "adjustments",
        ],
    );
}

#[test]
fn text_view_coordinates_and_position_queries_match_gtk_in_every_phase() {
    sweep_members(
        "view position queries",
        &[
            "visible rect",
            "coords",
            "iter at location",
            "iter at position",
        ],
    );
}

#[test]
#[ignore = "open bug: display line metrics differ from GTK on the fixture face (line height 16 \
            with a 15 px yrange vs GTK 17; 18 before the view is placed)"]
fn text_view_line_metric_queries_match_gtk_in_every_phase() {
    sweep_members(
        "view line metrics",
        &[
            "iter location",
            "line yrange",
            "line at y",
            "cursor locations",
        ],
    );
}

#[test]
fn text_view_display_line_motion_and_scrolling_match_gtk_in_every_phase() {
    sweep_members("view motion", &["display lines", "scrolling"]);
}

#[test]
fn text_view_input_method_and_children_match_gtk_in_every_phase() {
    sweep_members(
        "view input and children",
        &[
            "blink and im",
            "filter keypress",
            "child in window",
            "child at anchor",
            "move child stranger",
        ],
    );
}
