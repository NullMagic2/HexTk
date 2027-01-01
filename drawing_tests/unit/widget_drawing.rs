use super::*;

#[test]
fn focus_events_preserve_the_widgets_partial_redraw() {
    struct Caret;
    impl WidgetClass for Caret {
        fn queue_focus_draw(&self, widget: &WidgetState) -> Result<(), WidgetError> {
            widget.queue_draw_area(0, 0, 1, 1)
        }
    }

    let widget = WidgetState::with_class(Rc::new(Caret));
    let context = widget.get_style_context().unwrap();
    for in_ in [true, false] {
        widget.inner.frame.request.borrow_mut().whole_damage = false;
        let mut event = GdkEvent::new(GdkEventType::FocusChange);
        event.set_payload(GdkEventPayload::Focus { in_ }).unwrap();
        widget.send_focus_change(&event, true);
        let flags = widget.get_state_flags();
        assert_eq!(flags.contains(WidgetStateFlags::FOCUSED), in_);
        assert_eq!(context.get_state().bits(), flags.bits());
        assert!(!widget.inner.frame.request.borrow().whole_damage);
    }
    widget.set_state_flags(WidgetStateFlags::ACTIVE, false).unwrap();
    assert!(widget.inner.frame.request.borrow().whole_damage);
}
