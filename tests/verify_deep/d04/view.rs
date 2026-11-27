//! Module: hex_toolkit.tests.verify_deep.d04.view
//! Purpose: Verify GTK 3.24 TextView editing through real Xvfb keys, commit_text grouping and
//! overwrite, buffer replacement while realized, scrolling to marks, display-line motion and
//! child anchors carrying widgets.
//! Created: 2026-11-17
//! Architecture: Key scenarios open the d01 Scene (gtk_init on Xvfb, XTEST through xdotool) and
//! wait, bounded, for the buffer to reach the expected text. Other scenarios map the view in
//! the smoke OffscreenHost, inside a ScrolledWindow where scrolling is involved.

use crate::deep_d01_harness::{Scene, xdotool};
use crate::deep_d04_harness::{at, record_buffer, take};
use crate::fixture::{NameLog, OffscreenHost, bind_text_services, on_scenario_stack};
use hex_toolkit::TextBuffer;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::text_attributes::TextAttributeWrap;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;

const VIEW_WIDTH: i32 = 300;
const VIEW_HEIGHT: i32 = 120;
/// A narrow wrapped view: a few short words per display line.
const NARROW_WIDTH: i32 = 60;
const SCROLL_HEIGHT: i32 = 80;
const MANY_LINES: usize = 60;
const TARGET_LINE: usize = 45;
/// xdotool's delay between typed characters, in milliseconds.
const TYPE_DELAY: &str = "15";

/// A shown offscreen toplevel with the fixture fonts holding the child, rendered once;
/// render it again so queued scrolls and allocations apply.
fn offscreen(child: &OwnedWidget) -> OffscreenWindow {
    let host = OffscreenWindow::new().unwrap();
    bind_text_services(&host.widget());
    host.set_child(Some(child)).unwrap();
    child.widget_state().show().unwrap();
    host.render().unwrap();
    host
}

fn buffer_text(view: &TextView) -> String {
    view.get_buffer().text()
}

/// A focused TextView in a shown Xvfb toplevel, with the pointer over it.
fn focused_view(text: &str) -> (Scene, TextView) {
    let view = TextView::new_with_buffer(TextBuffer::from_text(text).unwrap()).unwrap();
    view.widget()
        .set_size_request(VIEW_WIDTH, VIEW_HEIGHT)
        .unwrap();
    let scene = Scene::open(&OwnedWidget::new(view.clone()));
    scene.focus_native();
    assert!(view.widget().grab_focus().unwrap());
    assert!(scene.settle_until(|| view.widget().has_focus()));
    // With the pointer over the view's text window, X reports keys to that window rather
    // than to the focused toplevel; the Window must still hand them to its focus widget.
    scene.move_to(scene.center_of(&view.widget()));
    (scene, view)
}

/// Presses a chord and waits until the buffer satisfies the condition.
fn key_until(scene: &Scene, view: &TextView, chord: &str, mut done: impl FnMut(&TextView) -> bool) {
    scene.key(chord);
    assert!(
        scene.settle_until(|| done(view)),
        "{chord}: text {:?} cursor {}",
        buffer_text(view),
        view.get_buffer().cursor_position()
    );
}

#[test]
fn typed_keys_edit_through_interactive_user_actions() {
    on_scenario_stack(|| {
        let (scene, view) = focused_view("");
        let buffer = view.get_buffer();
        let log = NameLog::default();
        record_buffer(&buffer, &log);
        scene.key("a");
        assert!(scene.settle_until(|| buffer.text() == "a"));
        let names = take(&log);
        assert_eq!(names.first().map(String::as_str), Some("begin-user-action"));
        assert!(names.contains(&"insert-text:a@0".to_owned()), "{names:?}");
        assert_eq!(
            names
                .iter()
                .filter(|name| name.contains("user-action"))
                .count(),
            2
        );
        // The commit ends its user action, then scroll_mark_onscreen queues a scroll through
        // an anonymous mark (gtk_text_view_queue_scroll) that the flush deletes.
        let end = names
            .iter()
            .position(|name| name == "end-user-action")
            .unwrap();
        assert_eq!(
            names[end..],
            ["end-user-action", "mark-set:anon@1", "mark-deleted:anon"],
            "{names:?}"
        );

        xdotool(&["type", "--delay", TYPE_DELAY, "bc"]);
        assert!(scene.settle_until(|| buffer.text() == "abc"));
        key_until(&scene, &view, "Return", |view| buffer_text(view) == "abc\n");
        xdotool(&["type", "--delay", TYPE_DELAY, "de"]);
        assert!(scene.settle_until(|| buffer.text() == "abc\nde"));
        key_until(&scene, &view, "BackSpace", |view| {
            buffer_text(view) == "abc\nd"
        });
        key_until(&scene, &view, "Home", |view| {
            view.get_buffer().cursor_position() == 4
        });
        key_until(&scene, &view, "BackSpace", |view| {
            buffer_text(view) == "abcd"
        });
        assert_eq!(buffer.cursor_position(), 3);
        key_until(&scene, &view, "End", |view| {
            view.get_buffer().cursor_position() == 4
        });
    });
}

#[test]
fn shift_arrows_and_select_all_extend_the_selection_and_typing_replaces_it() {
    on_scenario_stack(|| {
        let (scene, view) = focused_view("one two");
        let buffer = view.get_buffer();
        buffer.place_cursor(at(&buffer, 7)).unwrap();
        key_until(&scene, &view, "shift+Left", |view| {
            view.get_buffer().has_selection()
        });
        key_until(&scene, &view, "shift+Left", |view| {
            let bounds = view.get_buffer().get_selection_bounds();
            (bounds.start.offset(), bounds.end.offset()) == (5, 7)
        });
        assert_eq!(
            buffer.cursor_position(),
            5,
            "the insert mark moves, the bound stays"
        );
        key_until(&scene, &view, "ctrl+a", |view| {
            let bounds = view.get_buffer().get_selection_bounds();
            (bounds.start.offset(), bounds.end.offset()) == (0, 7)
        });
        key_until(&scene, &view, "x", |view| buffer_text(view) == "x");
        assert!(!buffer.has_selection());
        key_until(&scene, &view, "ctrl+Home", |view| {
            view.get_buffer().cursor_position() == 0
        });
        key_until(&scene, &view, "ctrl+End", |view| {
            view.get_buffer().cursor_position() == 1
        });
    });
}

#[test]
fn commit_text_groups_one_action_and_overwrite_replaces_one_character() {
    let view = TextView::new_with_buffer(TextBuffer::from_text("abcd\nef").unwrap()).unwrap();
    let host = OffscreenHost::new();
    host.map(&OwnedWidget::new(view.clone()));
    let buffer = view.get_buffer();
    let log = NameLog::default();
    record_buffer(&buffer, &log);
    buffer.place_cursor(at(&buffer, 1)).unwrap();
    log.clear();
    let notified = NameLog::default();
    let sink = notified.clone();
    view.connect_property_notify(move |name| sink.push(name));

    view.set_overwrite(true).unwrap();
    assert_eq!(notified.count("overwrite"), 1);
    view.commit_text("XY").unwrap();
    // gtk_text_view_commit_text deletes one cursor position in overwrite mode, whatever the
    // committed length, inside one user action.
    assert_eq!(buffer.text(), "aXYcd\nef");
    let names = take(&log);
    assert_eq!(names.first().map(String::as_str), Some("begin-user-action"));
    assert_eq!(
        names
            .iter()
            .filter(|name| name.contains("user-action"))
            .count(),
        2,
        "one group for the deletion and the insertion: {names:?}"
    );
    let deleted = names
        .iter()
        .position(|name| name == "delete-range:1-2")
        .unwrap();
    let inserted = names
        .iter()
        .position(|name| name == "insert-text:XY@1")
        .unwrap();
    let ended = names
        .iter()
        .position(|name| name == "end-user-action")
        .unwrap();
    assert!(deleted < inserted && inserted < ended, "{names:?}");
    // At a line end nothing is overwritten.
    buffer.place_cursor(at(&buffer, 5)).unwrap();
    view.commit_text("!").unwrap();
    assert_eq!(buffer.text(), "aXYcd!\nef");

    // A read-only view refuses the commit; the buffer is untouched.
    view.set_overwrite(false).unwrap();
    view.set_editable(false).unwrap();
    assert_eq!(notified.count("editable"), 1);
    let _ = view.commit_text("no");
    assert_eq!(buffer.text(), "aXYcd!\nef");
    view.set_editable(false).unwrap();
    assert_eq!(
        notified.count("editable"),
        1,
        "an equal value does not notify"
    );

    // toggle-cursor-visible flips the property through its action signal.
    assert!(view.get_cursor_visible());
    view.toggle_cursor_visible().unwrap();
    assert!(!view.get_cursor_visible());
    assert_eq!(notified.count("cursor-visible"), 1);
}

#[test]
fn replacing_the_buffer_while_realized_detaches_the_old_one() {
    let first = TextBuffer::from_text("first").unwrap();
    let view = TextView::new_with_buffer(first.clone()).unwrap();
    let host = OffscreenHost::new();
    host.map(&OwnedWidget::new(view.clone()));
    let notified = NameLog::default();
    let sink = notified.clone();
    view.connect_property_notify(move |name| sink.push(name));
    let second = TextBuffer::from_text("second buffer").unwrap();
    view.set_buffer(Some(second.clone())).unwrap();
    assert_eq!(notified.count("buffer"), 1);
    assert!(view.get_buffer().same_buffer(&second));
    view.set_buffer(Some(second.clone())).unwrap();
    assert_eq!(notified.count("buffer"), 1, "the same buffer is ignored");

    // Edits of the old buffer no longer reach the view; the new one lays out.
    first.insert(first.end_iter(), " more").unwrap();
    second.insert(second.end_iter(), "\nline two").unwrap();
    let mut iter = second.iter_at_line(1);
    assert!(view.starts_display_line(iter).unwrap());
    assert!(view.backward_display_line(&mut iter).unwrap());
    // GTK lands at the end of the previous paragraph (gtk-k04 probe display_lines).
    assert_eq!(iter.offset(), 13);
    let location = view.get_iter_location(second.iter_at_line(1)).unwrap();
    assert!(
        location.y > 0,
        "the second paragraph sits below the first: {location:?}"
    );

    // Unsetting creates a fresh empty buffer on demand.
    view.set_buffer(None).unwrap();
    assert_eq!(notified.count("buffer"), 2);
    let fresh = view.get_buffer();
    assert!(!fresh.same_buffer(&second));
    assert_eq!(fresh.text(), "");
}

#[test]
fn wrapped_display_lines_move_within_one_paragraph() {
    let text = "alpha beta gamma delta epsilon zeta";
    let view = TextView::new_with_buffer(TextBuffer::from_text(text).unwrap()).unwrap();
    view.set_wrap_mode(TextAttributeWrap::Word).unwrap();
    view.widget().set_size_request(NARROW_WIDTH, -1).unwrap();
    let host = OffscreenHost::new();
    host.map(&OwnedWidget::new(view.clone()));
    let buffer = view.get_buffer();
    assert_eq!(buffer.line_count(), 1);
    let mut iter = buffer.start_iter();
    assert!(view.forward_display_line(&mut iter).unwrap());
    let second_line = iter.offset();
    assert!(second_line > 0 && second_line < text.len(), "{second_line}");
    assert!(view.starts_display_line(iter).unwrap());
    assert!(!view.starts_display_line(at(&buffer, 1)).unwrap());
    let mut end = buffer.start_iter();
    assert!(view.forward_display_line_end(&mut end).unwrap());
    assert!(
        end.offset() < second_line,
        "the first display line ends before the second"
    );
    let mut back = at(&buffer, second_line as i64 + 1);
    assert!(view.backward_display_line_start(&mut back).unwrap());
    assert_eq!(back.offset(), second_line);

    // Visual motion in left-to-right text follows cursor positions; the end reports FALSE.
    let mut visual = buffer.start_iter();
    assert!(view.move_visually(&mut visual, 3).unwrap());
    assert_eq!(visual.offset(), 3);
    assert!(!view.move_visually(&mut visual, 100).unwrap());
    assert_eq!(visual.offset(), text.len());
}

#[test]
fn scroll_to_mark_brings_a_far_line_into_the_visible_rect() {
    let lines: Vec<String> = (0..MANY_LINES).map(|line| format!("line {line}")).collect();
    let buffer = TextBuffer::from_text(&lines.join("\n")).unwrap();
    let view = TextView::new_with_buffer(buffer.clone()).unwrap();
    view.widget().show().unwrap();
    let window = ScrolledWindow::new().unwrap();
    window.set_min_content_height(SCROLL_HEIGHT).unwrap();
    window.add(OwnedWidget::new(view.clone())).unwrap();
    let host = offscreen(&OwnedWidget::new(window.clone()));
    let target = buffer
        .create_mark(
            Some("target"),
            buffer.iter_at_line(TARGET_LINE),
            hex_toolkit::TextMarkGravity::Left,
        )
        .unwrap();
    let location = view
        .get_iter_location(buffer.iter_at_line(TARGET_LINE))
        .unwrap();
    let before = view.get_visible_rect().unwrap();
    assert!(
        location.y > before.y + before.height,
        "{location:?} below {before:?}"
    );

    view.scroll_to_mark(target, 0.0, true, 0.0, 0.0).unwrap();
    host.render().unwrap();
    let after = view.get_visible_rect().unwrap();
    assert_eq!(after.y, location.y, "yalign 0 puts the line at the top");
    let vadjustment = view.get_vadjustment();
    assert_eq!(vadjustment.get_value() as i32, after.y);

    // place_cursor_onscreen pulls the cursor (still at the end) into the visible rect.
    buffer.place_cursor(buffer.start_iter()).unwrap();
    assert!(view.place_cursor_onscreen().unwrap());
    let cursor = view
        .get_iter_location(buffer.iter_at_mark(buffer.insert_mark()).unwrap())
        .unwrap();
    assert!(
        cursor.y >= after.y && cursor.y < after.y + after.height,
        "{cursor:?}"
    );
}

#[test]
fn child_anchors_carry_widgets_and_deleting_the_anchor_removes_them() {
    let buffer = TextBuffer::from_text("[] tail").unwrap();
    let view = TextView::new_with_buffer(buffer.clone()).unwrap();
    let host = offscreen(&OwnedWidget::new(view.clone()));
    let anchor = buffer.create_child_anchor(at(&buffer, 1)).unwrap();
    let button = Button::new("in text");
    button.widget().show().unwrap();
    view.add_child_at_anchor(OwnedWidget::new(button.clone()), &anchor)
        .unwrap();
    assert_eq!(anchor.get_widgets().len(), 1);
    assert!(
        button.widget().container_parent().is_some(),
        "the view is the parent"
    );
    host.render().unwrap();
    assert!(button.widget().get_mapped(), "the child maps with the view");

    buffer.delete(at(&buffer, 1), at(&buffer, 2)).unwrap();
    assert!(anchor.get_deleted());
    host.render().unwrap();
    assert!(
        button.widget().container_parent().is_none(),
        "deleting the anchor removes the child"
    );
    assert!(anchor.get_widgets().is_empty());
    assert_eq!(buffer.text(), "[] tail");
}
