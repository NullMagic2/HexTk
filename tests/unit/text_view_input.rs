use super::*;

#[test]
fn hover_crosses_each_text_or_border_bin_once() {
    use crate::event_controller::EventControllerMotion;
    use crate::gdk_event::{GdkEventPayload, GdkEventType::{EnterNotify, LeaveNotify, MotionNotify}, GdkNotifyType::*};

    let view = TextView::new().unwrap();
    let widget = view.widget();
    widget.show().unwrap();
    let motion = EventControllerMotion::new(&widget).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    motion.connect_enter(move |_| events.borrow_mut().push(EnterNotify));
    let events = seen.clone();
    motion.connect_leave(move |_| events.borrow_mut().push(LeaveNotify));
    let events = seen.clone();
    motion.connect_motion(move |_| events.borrow_mut().push(MotionNotify));
    let cross = |kind, detail| {
        let mut event = GdkEvent::new(kind);
        event.set_payload(GdkEventPayload::Crossing {
            pointer: Default::default(), subwindow: None, mode: 0, detail: detail as u32, focus: false,
        }).unwrap();
        widget.emit_event(&event, true);
    };
    // Enter through the widget and clip, move over text, then cross to a border.
    for detail in [Virtual, Virtual, Ancestor] { cross(EnterNotify, detail); }
    widget.emit_event(&GdkEvent::new(MotionNotify), true);
    for detail in [Nonlinear, NonlinearVirtual] { cross(LeaveNotify, detail); }
    for detail in [NonlinearVirtual, Nonlinear] { cross(EnterNotify, detail); }
    for detail in [Ancestor, Virtual, Virtual] { cross(LeaveNotify, detail); }
    assert_eq!(*seen.borrow(), [EnterNotify, MotionNotify, LeaveNotify, EnterNotify, LeaveNotify]);
}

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
