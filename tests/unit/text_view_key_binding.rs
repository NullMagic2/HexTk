use super::*;
use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_SHIFT};

#[test]
fn alt_arrows_move_and_extend_by_word() {
    let view = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("one  café").unwrap();
    buffer.place_cursor(buffer.start_iter()).unwrap();
    let key = |symbol, mods| view.key_pressed(symbol, mods).unwrap().unwrap();
    key(0xff53, ACCEL_ALT);
    assert_eq!(buffer.cursor_position(), 3);
    key(0xff53, ACCEL_ALT | ACCEL_SHIFT);
    let selection = buffer.selection_bounds();
    assert_eq!((selection.start, selection.end), (3, 9));
    buffer.place_cursor(buffer.end_iter()).unwrap();
    key(0xff51, ACCEL_ALT);
    assert_eq!(buffer.cursor_position(), 5);
    key(0xff51, ACCEL_CONTROL);
    assert_eq!(buffer.cursor_position(), 0);
    view.set_editable(false).unwrap();
    view.set_cursor_visible(false).unwrap();
    assert!(view.key_pressed(0xff52, ACCEL_ALT).is_none());
    assert!(!view.get_cursor_visible());
    key(0xff53, ACCEL_ALT | ACCEL_SHIFT);
    assert!(view.get_cursor_visible());
    assert!(!view.get_editable());
    assert_eq!(buffer.selection_bounds().end, 3);
    assert!(view.key_pressed(0xff53, ACCEL_ALT | ACCEL_CONTROL).is_none());
}

#[test]
fn held_alt_arrows_land_on_near_word_edges_across_lines() {
    let view = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("one café!  \r\n\n  \n  next word").unwrap();
    let start = buffer.iter_at_line(3).offset() + 2;
    buffer.place_cursor(buffer.iter_at_offset(start as i64).unwrap()).unwrap();
    for expected in [8, 4, 0, 0] {
        view.key_pressed(0xff51, ACCEL_ALT).unwrap().unwrap();
        assert_eq!(buffer.cursor_position(), expected);
    }
    for expected in [3, 8, start, start + 4, start + 9, start + 9] {
        view.key_pressed(0xff53, ACCEL_ALT | ACCEL_SHIFT).unwrap().unwrap();
        assert_eq!(buffer.cursor_position(), expected);
        assert_eq!(buffer.selection_bounds().start, 0);
    }
}

#[test]
fn zoom_is_local_even_for_read_only_views_of_a_shared_buffer() {
    let view = TextView::new().unwrap();
    let other = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("hello").unwrap();
    other.set_buffer(Some(buffer.clone())).unwrap();
    view.set_editable(false).unwrap();
    let key = |symbol, mods| view.key_pressed(symbol, mods).unwrap().unwrap();
    key(0x2b, ACCEL_CONTROL | ACCEL_SHIFT);
    key(0x3d, ACCEL_CONTROL);
    key(0xffab, ACCEL_CONTROL);
    assert_eq!(view.get_zoom(), 130);
    assert_eq!(view.base_attributes().font_scale, 1.3);
    assert_eq!(other.get_zoom(), 100);
    key(0x2d, ACCEL_CONTROL);
    key(0xffad, ACCEL_CONTROL);
    assert_eq!(view.get_zoom(), 110);
    key(0x30, ACCEL_CONTROL);
    assert_eq!(view.get_zoom(), 100);
    assert!(view.key_pressed(0x2b, 0).is_none());
    assert!(view.key_pressed(0x2d, ACCEL_CONTROL | ACCEL_ALT).is_none());
    view.set_zoom(400);
    key(0x2b, ACCEL_CONTROL);
    assert_eq!(view.get_zoom(), 400);
    view.set_zoom(0);
    assert_eq!(view.get_zoom(), 25);
    assert_eq!(buffer.text(), "hello");
}
