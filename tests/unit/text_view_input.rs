use super::*;

#[test]
fn blank_clicks_collapse_a_read_only_selection() {
    let view = TextView::new().unwrap();
    view.set_editable(false).unwrap();
    view.set_cursor_visible(false).unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("Agent ready.").unwrap();
    let layout = view.styled_layout(320.0).unwrap();
    let below = layout.iter_after_position(30., 200.).unwrap();
    assert_eq!(below, (buffer.end_iter(), false));
    for count in 1..=3 {
        buffer.select_range(buffer.end_iter(), buffer.start_iter()).unwrap();
        view.select_from_click(below, count, false).unwrap();
        assert!(!buffer.has_selection());
    }
    view.select_from_click((buffer.start_iter(), true), 1, true).unwrap();
    assert!(buffer.has_selection());
}

#[test]
fn clicking_another_text_field_preserves_the_insertion_point() {
    let window = crate::window::Window::new();
    let fields = crate::widget_box::WidgetBox::new(crate::box_layout::BoxOrientation::Vertical, 0);
    let view = TextView::new().unwrap();
    let entry = crate::entry::Entry::new("find").unwrap();
    let first = OwnedWidget::new(view.clone());
    let second = OwnedWidget::new(entry.clone());
    fields.add(first.clone()).unwrap();
    fields.add(second.clone()).unwrap();
    window.set_child(Some(&OwnedWidget::new(fields))).unwrap();

    let buffer = view.get_buffer();
    buffer.set_text("Agent ready.").unwrap();
    window.set_focus(Some(&first)).unwrap();
    let insert = buffer.iter_at_offset(6).unwrap();
    buffer.select_range(insert, buffer.end_iter()).unwrap();
    view.widget().deselect_previous_text();
    assert!(buffer.has_selection());
    entry.widget().deselect_previous_text();
    assert!(!buffer.has_selection());
    assert_eq!(buffer.iter_at_mark(buffer.insert_mark()).unwrap(), insert);

    window.set_focus(Some(&second)).unwrap();
    entry.editable().select_region(4, Some(1));
    view.widget().deselect_previous_text();
    assert!(entry.editable().selection_bounds().is_empty());
    assert_eq!(entry.editable().get_position(), 1);
}
