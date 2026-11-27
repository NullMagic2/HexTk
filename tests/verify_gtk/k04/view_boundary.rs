//! Module: hex_toolkit.tests.verify_gtk.k04.view_boundary
//! Purpose: Sweep the GtkTextView guarded inputs (foreign iterators and marks, private and
//! widget windows, out-of-range scroll margins and alignments, a child added twice, negative
//! margins through the setter functions, far motions and coordinates) against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a mapped view of "line one\nline two" with a second buffer
//! "other" (probes/view_boundary.out from V/probes/gtk-k04/view_boundary.c, one GTK process per
//! row). A refused HexTk call prints "refused" with the defaults GTK leaves.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::text_view::{TextView, TextViewWindowType};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextMarkGravity};
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_boundary.out");
const SETTLE: Duration = Duration::from_millis(50);
/// Rows where GTK does not check that an iterator, mark or anchor belongs to the view's
/// buffer and answers from the foreign buffer; HexTk refuses them (swept by the ignored test).
const FOREIGN_UNCHECKED: [&str; 5] = [
    "starts_display_line foreign",
    "forward_display_line foreign",
    "move_visually foreign",
    "move_mark_onscreen foreign",
    "add_child_at_anchor foreign",
];

/// GTK warns that a private window takes no children, then parents the child anyway; HexTk
/// refuses it with no change.
const REFUSED_ROWS: [(&str, &str); 1] = [("add_child_in_window private", "refused orphan")];

fn bit(value: bool) -> u8 {
    u8::from(value)
}

fn member(view: &TextView, buffer: &TextBuffer, other: &TextBuffer, name: &str) -> String {
    let foreign = other.iter_at_offset(2).unwrap();
    let mark = other
        .create_mark(None, foreign, TextMarkGravity::Left)
        .unwrap();
    let start = buffer.iter_at_offset(0).unwrap();
    let at3 = buffer.iter_at_offset(3).unwrap();
    let r = |refused: bool, value: String| {
        if refused {
            format!("refused {value}")
        } else {
            value
        }
    };
    match name {
        "get_iter_location foreign" => match view.get_iter_location(foreign) {
            Ok(rect) => format!("{} {}", rect.width, rect.height),
            Err(_) => r(true, "0 0".into()),
        },
        "get_line_yrange foreign" => match view.get_line_yrange(foreign) {
            Ok((y, h)) => format!("{y} {h}"),
            Err(_) => r(true, "-7 -7".into()),
        },
        "get_cursor_locations foreign" => match view.get_cursor_locations(Some(foreign)) {
            Ok((strong, _)) => strong.height.to_string(),
            Err(_) => r(true, "0".into()),
        },
        "starts_display_line foreign" => match view.starts_display_line(foreign) {
            Ok(v) => bit(v).to_string(),
            Err(_) => r(true, "0".into()),
        },
        "forward_display_line foreign" => {
            let mut i = foreign;
            match view.forward_display_line(&mut i) {
                Ok(v) => format!("{} {}", bit(v), i.offset()),
                Err(_) => r(true, format!("0 {}", i.offset())),
            }
        }
        "move_visually foreign" => {
            let mut i = foreign;
            match view.move_visually(&mut i, 1) {
                Ok(v) => format!("{} {}", bit(v), i.offset()),
                Err(_) => r(true, format!("0 {}", i.offset())),
            }
        }
        "scroll_to_iter foreign" | "scroll_to_iter bad margin" | "scroll_to_iter bad align" => {
            let (iter, margin, align, x) = match name {
                "scroll_to_iter foreign" => (foreign, 0.0, false, 0.0),
                "scroll_to_iter bad margin" => (start, 0.6, false, 0.0),
                _ => (start, 0.0, true, 1.5),
            };
            match view.scroll_to_iter(iter, margin, align, x, 0.0) {
                Ok(v) => bit(v).to_string(),
                Err(_) => r(true, "0".into()),
            }
        }
        "scroll_to_mark foreign" => r(
            view.scroll_to_mark(mark, 0.0, false, 0.0, 0.0).is_err(),
            String::new(),
        ),
        "scroll_mark_onscreen foreign" => {
            r(view.scroll_mark_onscreen(mark).is_err(), String::new())
        }
        "move_mark_onscreen foreign" => match view.move_mark_onscreen(mark) {
            Ok(v) => bit(v).to_string(),
            Err(_) => r(true, "0".into()),
        },
        "add_child_at_anchor foreign" => {
            let anchor = other.create_child_anchor(foreign).unwrap();
            let label = Label::new("c");
            let refused = view
                .add_child_at_anchor(OwnedWidget::new(label.clone()), &anchor)
                .is_err();
            let parented = label.widget().container_parent().is_some();
            r(refused, if parented { "parented" } else { "orphan" }.into())
        }
        "add_child_in_window parented" => {
            let label = Label::new("c");
            let child = OwnedWidget::new(label.clone());
            let first = view.add_child_in_window(child.clone(), TextViewWindowType::Text, 1, 1);
            let second = view.add_child_in_window(child, TextViewWindowType::Text, 2, 2);
            let detail = if second.is_err() {
                "second refused"
            } else {
                "second ok"
            };
            r(first.is_err() || second.is_err(), detail.into())
        }
        "add_child_in_window private" => {
            let label = Label::new("c");
            let child = OwnedWidget::new(label.clone());
            let refused = view
                .add_child_in_window(child, TextViewWindowType::Private, 1, 1)
                .is_err();
            let parented = label.widget().container_parent().is_some();
            r(refused, if parented { "parented" } else { "orphan" }.into())
        }
        "get_window private" => {
            let window = view.get_window(TextViewWindowType::Private);
            r(
                window.is_none(),
                if window.is_some() { "window" } else { "null" }.into(),
            )
        }
        "buffer_to_window_coords private" => {
            match view.buffer_to_window_coords(TextViewWindowType::Private, 3, 4) {
                Ok((x, y)) => format!("{x} {y}"),
                Err(_) => r(true, "-7 -7".into()),
            }
        }
        "window_to_buffer_coords private" => {
            match view.window_to_buffer_coords(TextViewWindowType::Private, 3, 4) {
                Ok((x, y)) => format!("{x} {y}"),
                Err(_) => r(true, "-7 -7".into()),
            }
        }
        "set_border_window_size widget" => {
            let refused = view
                .set_border_window_size(TextViewWindowType::Widget, 4)
                .is_err();
            r(
                refused,
                view.get_border_window_size(TextViewWindowType::Left)
                    .to_string(),
            )
        }
        "set_left_margin negative" => r(
            view.set_left_margin(-2).is_err(),
            view.get_left_margin().to_string(),
        ),
        "set_indent negative" => r(view.set_indent(-2).is_err(), view.get_indent().to_string()),
        "set_pixels_above_lines negative" => r(
            view.set_pixels_above_lines(-2).is_err(),
            view.get_pixels_above_lines().to_string(),
        ),
        "set_top_margin negative" => r(
            view.set_top_margin(-2).is_err(),
            view.get_top_margin().to_string(),
        ),
        "move_visually zero" | "move_visually far" | "move_visually back far" => {
            let count = match name {
                "move_visually zero" => 0,
                "move_visually far" => 100,
                _ => -100,
            };
            let mut i = at3;
            match view.move_visually(&mut i, count) {
                Ok(v) => format!("{} {}", bit(v), i.offset()),
                Err(_) => r(true, i.offset().to_string()),
            }
        }
        "get_iter_at_location negative" => match view.get_iter_at_location(-5, -5) {
            Ok((i, inside)) => format!("{} {}", bit(inside), i.offset()),
            Err(_) => r(true, String::new()),
        },
        "get_line_at_y negative" => match view.get_line_at_y(-50) {
            Ok((i, top)) => format!("{} {top}", i.offset()),
            Err(_) => r(true, String::new()),
        },
        "get_line_at_y beyond" => match view.get_line_at_y(5000) {
            Ok((i, _)) => i.offset().to_string(),
            Err(_) => r(true, String::new()),
        },
        other => panic!("no row {other}"),
    }
}

fn sweep_rows(title: &'static str, foreign_unchecked: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 1);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, want) in table.rows() {
            if FOREIGN_UNCHECKED.contains(&name) != foreign_unchecked {
                continue;
            }
            let buffer = TextBuffer::from_text("line one\nline two").unwrap();
            let other = TextBuffer::from_text("other").unwrap();
            let view = TextView::new_with_buffer(buffer.clone()).unwrap();
            let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            let got = member(&view, &buffer, &other, name);
            let want = REFUSED_ROWS
                .iter()
                .find(|(n, _)| *n == name)
                .map_or(want, |(_, w)| *w);
            sweep.check(name, "mapped", got.trim_end(), want.trim_end());
        }
        sweep.finish();
    });
}

#[test]
fn text_view_guarded_inputs_are_refused_or_clamped_like_gtk() {
    sweep_rows("view boundary", false);
}

#[test]
#[ignore = "question: GTK does not check that these iterators, marks and anchors belong to the \\
            view's buffer (it answers from the foreign buffer); HexTk refuses them"]
fn text_view_foreign_objects_gtk_leaves_unchecked_behave_like_gtk() {
    sweep_rows("view foreign unchecked", true);
}
