use super::*;

fn responses(dialog: &DialogWindow) -> Vec<ResponseId> {
    dialog
        .get_action_area()
        .snapshot()
        .children
        .iter()
        .map(|child| dialog.get_response_for_widget(&child.widget).unwrap())
        .collect()
}

#[test]
fn deletion_default_stays_cancel_with_an_icon_and_custom_alignment() {
    let message = MessageDialog::confirm_delete(None, "Delete this file?", "This cannot be undone.").unwrap();
    message.set_icon(Some(DialogIcon::Warning)).unwrap();
    message.set_button_alignment(DialogButtonAlignment::Right).unwrap();
    let dialog = message.dialog();
    dialog.window().widget().show_all().unwrap();
    let observed = Rc::new(Cell::new(ResponseId::NONE));
    let response = observed.clone();
    dialog.connect_response(move |(_, id)| response.set(*id));
    // No display server in this test. Realize both buttons and finish the
    // keyboard activation on release, as in a mapped dialog.
    for id in [ResponseId::OK, ResponseId::CANCEL] {
        dialog.get_widget_for_response(id).unwrap().widget_state().set_realized(true).unwrap();
    }
    let focus = dialog.window().get_focus().unwrap();
    assert!(dialog.window().activate_default());
    assert!(focus.downcast_ref::<Button>().unwrap().interaction().pressed);
    assert!(focus.widget_state().emit_event(&GdkEvent::new(GdkEventType::KeyRelease), true));
    assert_eq!(observed.get(), ResponseId::CANCEL);
}

#[test]
fn translated_cancel_stays_last_without_changing_actions() {
    let dialog = DialogWindow::new(None, false).unwrap();
    let buttons = dialog
        .add_buttons(&[
            ("Cancelar", ResponseId::CANCEL),
            ("Preview", ResponseId::APPLY),
            ("Print", ResponseId::OK),
        ])
        .unwrap();
    dialog.set_default_response(ResponseId::OK).unwrap();
    assert_eq!(
        responses(&dialog),
        [ResponseId::APPLY, ResponseId::OK, ResponseId::CANCEL]
    );
    assert!(
        dialog
            .window()
            .get_default_button()
            .unwrap()
            .widget()
            .shares_state_with(&buttons[2].widget())
    );
    let received = Rc::new(Cell::new(ResponseId::NONE));
    let result = received.clone();
    dialog.connect_response(move |(_, response)| result.set(*response));
    buttons[0].clicked().unwrap();
    assert_eq!(received.get(), ResponseId::CANCEL);
    buttons[2].clicked().unwrap();
    assert_eq!(received.get(), ResponseId::OK);
}

#[test]
fn header_places_cancel_at_outer_edge_even_when_added_last() {
    use crate::header_bar::HeaderBarPack;
    let dialog = DialogWindow::new_with_buttons(
        None,
        true,
        &[("Open", ResponseId::ACCEPT), ("Cancel", ResponseId::CANCEL)],
    )
    .unwrap();
    let snapshot = dialog.get_header_bar().unwrap().snapshot();
    let end: Vec<_> = snapshot
        .children
        .iter()
        .filter(|child| child.pack == HeaderBarPack::End)
        .filter_map(|child| dialog.get_response_for_widget(&child.body.widget))
        .collect();
    assert_eq!(end, [ResponseId::CANCEL, ResponseId::ACCEPT]);
}

#[test]
fn message_centers_actions_and_info_bar_keeps_end_layout() {
    let message = MessageDialog::new(
        None,
        MessageType::Question,
        MessageButtons::OkCancel,
        "Continue?",
    )
    .unwrap();
    let dialog = message.dialog();
    assert_eq!(responses(&dialog), [ResponseId::OK, ResponseId::CANCEL]);
    assert_eq!(
        dialog.get_action_button_box().get_layout(),
        crate::button_box::ButtonBoxStyle::Center
    );
    let bar = crate::info_bar::InfoBar::new().unwrap();
    let (_, cancel) = bar.add_button("Cancel", ResponseId::CANCEL).unwrap();
    bar.add_button("Retry", ResponseId::OK).unwrap();
    let row = bar.get_action_area().snapshot();
    assert_eq!(
        row.orientation,
        crate::box_layout::BoxOrientation::Horizontal
    );
    assert!(
        row.children
            .last()
            .unwrap()
            .widget
            .shares_state_with(&cancel.widget())
    );
}
