//! Module: hex_toolkit.tests.verify_hex.h06b.dialogs
//! Purpose: Prove the lifecycle of dialog response requests, action snapshots and wakers, and
//! of the DialogButtons row: weak dialog ownership, input after destroy and paint captures
//! that outlive their dialog.
//! Created: 2026-11-24
//! Architecture: Response futures are polled with counting wakers on the test thread; the
//! button row is synchronized against fixed action metrics and driven through its explicit
//! key and pointer entry points before and after its owners die.

use crate::hex_h01_support::{counting_waker, poll_once};
use crate::hex_h06b_support::{BLUE, RED, WHITE, dejavu, pixel, raster, rect, uniform_style};
use hex_toolkit::dialog::{Dialog, DialogError, DialogOutcome, ResponseId};
use hex_toolkit::dialog_actions::{
    DialogAction, DialogActionMetrics, DialogActionRole, DialogActions,
};
use hex_toolkit::dialog_buttons::{DialogButtons, DialogButtonsError, DialogButtonsKey};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::task::Poll;

fn action(role: DialogActionRole, response: ResponseId, label: &str) -> DialogAction {
    DialogAction::new(role, response, label, 50, 20).unwrap()
}

fn actions() -> DialogActions {
    DialogActions::new(vec![
        action(DialogActionRole::Cancel, ResponseId::CANCEL, ""),
        action(DialogActionRole::Positive, ResponseId::OK, ""),
    ])
    .unwrap()
}

fn metrics() -> DialogActionMetrics {
    DialogActionMetrics {
        left_padding: 8,
        right_padding: 8,
        top_padding: 8,
        bottom_padding: 8,
        gap: 4,
    }
}

#[test]
fn response_requests_and_wakers_retire_with_futures_and_destroyed_dialogs() {
    let dialog = Dialog::new();
    dialog.set_actions(actions()).unwrap();
    let snapshot = dialog.actions();
    let (wakes, waker) = counting_waker();
    let mut first = dialog.response_async(false).unwrap();
    assert!(poll_once(&mut first, &waker).is_pending());
    drop(first);
    assert!(
        !dialog.has_pending_response(),
        "dropping a future retires its request"
    );
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(wakes.count(), 0, "a dropped request's waker never runs");
    let mut second = dialog.response_async(false).unwrap();
    let revision = dialog.response_revision();
    assert!(poll_once(&mut second, &waker).is_pending());
    let (cloned_wakes, cloned) = counting_waker();
    assert!(
        poll_once(&mut second, &cloned).is_pending(),
        "a later poll replaces the waker"
    );
    dialog
        .respond_if_revision(ResponseId::CANCEL, revision)
        .unwrap();
    assert_eq!(
        (wakes.count(), cloned_wakes.count()),
        (0, 1),
        "only the latest waker wakes"
    );
    assert!(matches!(
        poll_once(&mut second, &cloned),
        Poll::Ready(DialogOutcome::Response(ResponseId::CANCEL))
    ));
    assert!(matches!(
        dialog.respond_if_revision(ResponseId::OK, revision),
        Err(DialogError::StaleRequest)
    ));
    let mut pending = dialog.response_async(false).unwrap();
    assert!(poll_once(&mut pending, &waker).is_pending());
    dialog.destroy();
    let finished = poll_once(&mut pending, &waker);
    assert!(
        matches!(finished, Poll::Ready(ref outcome) if *outcome != DialogOutcome::Response(ResponseId::OK)),
        "destroy completes the pending request without a response: {finished:?}"
    );
    assert!(
        dialog.response_async(false).is_err(),
        "destroyed dialogs refuse new requests"
    );
    assert!(dialog.set_actions(actions()).is_err());
    assert!(dialog.respond(ResponseId::OK).is_err());
    assert_eq!(
        dialog.actions(),
        snapshot,
        "the last action snapshot is kept"
    );
    assert_eq!(
        snapshot.actions().len(),
        2,
        "owned snapshots outlive the dialog"
    );
}

#[test]
fn dialog_button_rows_hold_their_dialog_weakly_and_captures_outlive_it() {
    let dialog = Dialog::new();
    dialog.set_actions(actions()).unwrap();
    let buttons = DialogButtons::new(&dialog);
    buttons.widget().set_visible(true).unwrap();
    buttons.synchronize(rect(0, 0, 200, 60), metrics()).unwrap();
    let children = OwnedWidget::new(buttons.clone()).children().unwrap();
    assert_eq!(children.len(), 2, "one owned Button body per action");
    assert!(
        children
            .iter()
            .all(|child| child.downcast_ref::<Button>().is_some())
    );
    assert!(
        children
            .iter()
            .all(|child| child.widget_state().container_parent().is_some()),
        "each body is claimed by the row"
    );
    let captures = buttons.capture_paint().unwrap();
    let style = uniform_style(RED, BLUE, BLUE, 1);
    let first = captures[0].clone();
    let bounds = first.logical_bounds();
    let weak = dialog.downgrade();
    drop(dialog);
    assert!(
        weak.upgrade().is_none(),
        "the row does not keep its dialog alive"
    );
    assert!(matches!(
        buttons.synchronize(rect(0, 0, 200, 60), metrics()),
        Err(DialogButtonsError::DialogUnavailable)
    ));
    assert!(matches!(
        buttons.key(DialogButtonsKey::Enter),
        Err(DialogButtonsError::DialogUnavailable)
    ));
    let paint = first
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let surface = raster(&paint, 200, 60);
    let inside = (bounds.x() as u32 + 5, bounds.y() as u32 + 5);
    assert_eq!(
        pixel(&surface, inside.0, inside.1),
        RED,
        "captures paint after the dialog died"
    );
    assert_eq!(
        pixel(&surface, bounds.x() as u32, bounds.y() as u32),
        BLUE,
        "border ring"
    );
    assert_eq!(pixel(&surface, 0, 0), WHITE);

    let live = Dialog::new();
    live.set_actions(actions()).unwrap();
    let row = DialogButtons::new(&live);
    row.widget().set_visible(true).unwrap();
    row.synchronize(rect(0, 0, 200, 60), metrics()).unwrap();
    row.widget().destroy();
    assert!(
        row.key(DialogButtonsKey::Escape).is_err(),
        "a destroyed row refuses input"
    );
    assert!(row.pointer_press(20, 40).is_err());
    assert!(row.synchronize(rect(0, 0, 200, 60), metrics()).is_err());
    assert!(row.capture_paint().is_err());
    assert!(!live.has_pending_response());
    assert!(
        live.actions().actions().len() == 2,
        "the dialog is unaffected"
    );
}
