//! Module: hex_toolkit::tests::dialog_policy
//! Purpose: Verify the shared dialog's Windows-style action policy integration.
//! Created: 2026-10-05
//! Architecture: Public models, response futures and independent logical geometry
//! assertions prove state/layout contracts. Native dialogs remain unimplemented.

use hex_toolkit::{Dialog, DialogActionMetrics, DialogActions, DialogError,
    DialogOutcome, PixelRect, ResponseId};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

const DIALOG_WIDTH: u32 = 400;
const DIALOG_HEIGHT: u32 = 300;

struct NoopWake;

impl Wake for NoopWake { fn wake(self: Arc<Self>) {} }

#[test]
fn action_snapshots_and_model_replacement_do_not_complete_a_response_future() {
    {
        let dialog = Dialog::new();
        let actions = dialog.actions();
        let responses: Vec<_> = actions.actions().iter().map(|action| action.response()).collect();
        assert_eq!(responses, vec![ResponseId::OK, ResponseId::CANCEL]);
        let bounds = PixelRect::new(0, 0, DIALOG_WIDTH, DIALOG_HEIGHT).unwrap();
        let placements = actions.layout(bounds, DialogActionMetrics::default()).unwrap();
        assert_eq!(placements.len(), 2);
        assert!(placements[0].bounds.right() <= placements[1].bounds.x());
        assert!(placements[0].bounds.y() > i64::from(DIALOG_HEIGHT / 2));
        assert!(placements[1].bounds.right() <= bounds.right());
    }

    let dialog = Dialog::new();
    let shared = dialog.clone();
    let mut waiter = dialog.response_async(false).unwrap();
    let waker = Waker::from(Arc::new(NoopWake));
    let mut snapshot = dialog.actions();
    snapshot.set_default_response(Some(ResponseId::OK)).unwrap();
    assert_eq!(dialog.actions().default_response(), None);
    shared.set_actions(snapshot).unwrap();
    assert_eq!(dialog.actions().default_response(), Some(ResponseId::OK));
    assert!(Pin::new(&mut waiter).poll(&mut Context::from_waker(&waker)).is_pending());
    shared.respond(ResponseId::CANCEL).unwrap();
    assert_eq!(Pin::new(&mut waiter).poll(&mut Context::from_waker(&waker)),
        Poll::Ready(DialogOutcome::Response(ResponseId::CANCEL)));
}

#[test]
fn destroyed_dialog_rejects_action_changes_without_replacing_previous_state() {
    let dialog = Dialog::new();
    let mut actions = dialog.actions();
    actions.set_default_response(Some(ResponseId::CANCEL)).unwrap();
    dialog.set_actions(actions).unwrap();
    dialog.destroy();
    assert_eq!(dialog.set_actions(DialogActions::default()), Err(DialogError::Destroyed));
    assert_eq!(dialog.actions().default_response(), Some(ResponseId::CANCEL));
}
