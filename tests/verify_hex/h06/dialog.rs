//! Module: hex_toolkit.tests.verify_hex.h06.dialog
//! Purpose: Prove dialog response futures, revisions and the owning dialog button row.
//! Created: 2026-11-18
//! Architecture: Response futures are polled with counting and reentrant wakers on the test
//! thread; DialogButtons is driven through its explicit pointer and key entry points and its
//! paint captures are rendered on the CPU.

use crate::hex_h01_support::{counting_waker, poll_once};
use crate::hex_h06_support::{
    BLUE, GREEN, Log, RED, WHITE, YELLOW, dejavu, palette, pixel, raster, rect, state_style,
    uniform_style,
};
use hex_toolkit::dialog::{Dialog, DialogError, DialogOutcome, ResponseFuture, ResponseId};
use hex_toolkit::dialog_actions::{
    DialogAction, DialogActionError, DialogActionMetrics, DialogActionRole, DialogActions,
};
use hex_toolkit::dialog_buttons::{DialogButtons, DialogButtonsError, DialogButtonsKey};
use hex_toolkit::vector_path::FlattenOptions;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Poll, Wake, Waker};

const CUSTOM_RESPONSE: i32 = 42;
const NEGATIVE_CUSTOM: i32 = -100;
const ROW: (i64, i64, u32, u32) = (0, 0, 200, 60);
const BUTTON_WIDTH: u32 = 50;
const BUTTON_HEIGHT: u32 = 20;
const GAP: u32 = 4;
const PADDING: u32 = 8;

thread_local! {
    static ON_WAKE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// A waker that runs a thread-local callback on the polling thread when woken.
struct ReentrantWake;

impl Wake for ReentrantWake {
    fn wake(self: Arc<Self>) {
        let callback = ON_WAKE.with(|slot| slot.borrow_mut().take());
        if let Some(callback) = callback {
            callback();
        }
    }
}

fn pending(future: &mut ResponseFuture) -> bool {
    let (_, waker) = counting_waker();
    poll_once(future, &waker).is_pending()
}

fn outcome(future: &mut ResponseFuture) -> DialogOutcome {
    let (_, waker) = counting_waker();
    match poll_once(future, &waker) {
        Poll::Ready(outcome) => outcome,
        Poll::Pending => panic!("response future still pending"),
    }
}

fn action(role: DialogActionRole, response: ResponseId, label: &str) -> DialogAction {
    DialogAction::new(role, response, label, BUTTON_WIDTH, BUTTON_HEIGHT).unwrap()
}

fn metrics() -> DialogActionMetrics {
    DialogActionMetrics {
        left_padding: PADDING,
        right_padding: PADDING,
        top_padding: PADDING,
        bottom_padding: PADDING,
        gap: GAP,
    }
}

fn row() -> hex_toolkit::geometry::PixelRect {
    rect(ROW.0, ROW.1, ROW.2, ROW.3)
}

#[test]
fn responses_complete_once_and_keep_custom_and_builtin_ids() {
    assert_eq!(ResponseId::OK.value(), -5);
    assert_eq!(ResponseId::HELP.value(), -11);
    assert_eq!(ResponseId::new(NEGATIVE_CUSTOM).value(), NEGATIVE_CUSTOM);
    let dialog = Dialog::new();
    let seen = Log::default();
    let sink = seen.clone();
    dialog.connect_response(move |response| sink.push(response.value().to_string()));
    let mut future = dialog.response_async(true).unwrap();
    assert!(dialog.is_modal() && dialog.has_pending_response());
    let (wakes, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    dialog.respond(ResponseId::new(CUSTOM_RESPONSE)).unwrap();
    assert_eq!(wakes.count(), 1, "completion wakes once");
    assert!(!dialog.is_modal() && !dialog.has_pending_response());
    dialog.respond(ResponseId::CANCEL).unwrap();
    assert_eq!(
        outcome(&mut future),
        DialogOutcome::Response(ResponseId::new(CUSTOM_RESPONSE))
    );
    assert_eq!(
        outcome(&mut future),
        DialogOutcome::Response(ResponseId::new(CUSTOM_RESPONSE)),
        "repeated polls repeat the single outcome"
    );
    assert_eq!(wakes.count(), 1, "a later response does not wake again");
    assert_eq!(seen.entries(), ["42", "-6"], "observers see every response");
    let mut builtin = dialog.response_async(false).unwrap();
    dialog.respond(ResponseId::DELETE_EVENT).unwrap();
    drop(dialog);
    assert_eq!(
        outcome(&mut builtin),
        DialogOutcome::Response(ResponseId::DELETE_EVENT),
        "the identity survives the dialog owner"
    );
}

#[test]
fn competing_waiters_reject_and_cancellation_is_a_distinct_terminal_outcome() {
    let dialog = Dialog::new();
    assert!(!dialog.cancel(), "nothing to cancel");
    let mut first = dialog.response_async(false).unwrap();
    assert!(matches!(
        dialog.response_async(true),
        Err(DialogError::AlreadyPending)
    ));
    assert!(!dialog.is_modal(), "a refused waiter changes no policy");
    assert!(dialog.cancel());
    assert_eq!(outcome(&mut first), DialogOutcome::Cancelled);
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(
        outcome(&mut first),
        DialogOutcome::Cancelled,
        "later responses keep the outcome"
    );
    let mut second = dialog.response_async(true).unwrap();
    assert!(pending(&mut second));
    dialog.respond(ResponseId::YES).unwrap();
    assert_eq!(
        outcome(&mut second),
        DialogOutcome::Response(ResponseId::YES)
    );
    dialog.destroy();
    assert!(matches!(
        dialog.response_async(false),
        Err(DialogError::Destroyed)
    ));
    assert!(!dialog.cancel(), "cancel after destroy is a no-op");
}

#[test]
fn dropping_a_future_unregisters_only_its_own_request() {
    let dialog = Dialog::new();
    let stale = dialog.response_async(true).unwrap();
    drop(stale);
    assert!(!dialog.has_pending_response() && !dialog.is_modal());
    let mut finished = dialog.response_async(false).unwrap();
    dialog.respond(ResponseId::APPLY).unwrap();
    let mut newer = dialog.response_async(true).unwrap();
    assert_eq!(
        outcome(&mut finished),
        DialogOutcome::Response(ResponseId::APPLY)
    );
    drop(finished);
    assert!(
        dialog.has_pending_response(),
        "a completed future cannot cancel a newer one"
    );
    assert!(dialog.is_modal());
    dialog.respond(ResponseId::NO).unwrap();
    assert_eq!(outcome(&mut newer), DialogOutcome::Response(ResponseId::NO));
}

#[test]
fn destruction_and_last_owner_drop_complete_pending_futures() {
    let dialog = Dialog::new();
    let weak = dialog.downgrade();
    let mut destroyed = dialog.response_async(true).unwrap();
    dialog.destroy();
    dialog.destroy();
    assert!(dialog.is_destroyed());
    assert_eq!(outcome(&mut destroyed), DialogOutcome::Destroyed);
    assert!(matches!(
        dialog.respond(ResponseId::OK),
        Err(DialogError::Destroyed)
    ));
    assert!(matches!(
        dialog.set_actions(DialogActions::default()),
        Err(DialogError::Destroyed)
    ));
    let owner = Dialog::new();
    let clone = owner.clone();
    let mut orphan = owner.response_async(false).unwrap();
    drop(owner);
    assert!(pending(&mut orphan), "a remaining clone keeps the request");
    drop(clone);
    assert_eq!(outcome(&mut orphan), DialogOutcome::Destroyed);
    assert!(
        weak.upgrade().is_some(),
        "the first dialog still has an owner"
    );
    drop(dialog);
    assert!(weak.upgrade().is_none());
}

#[test]
fn wakers_run_outside_state_borrows_and_keep_the_committed_outcome() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(false).unwrap();
    let waker = Waker::from(Arc::new(ReentrantWake));
    assert!(poll_once(&mut future, &waker).is_pending());
    let reentered: Rc<RefCell<Option<ResponseFuture>>> = Rc::default();
    let slot = reentered.clone();
    let inner = dialog.clone();
    ON_WAKE.with(|wake| {
        *wake.borrow_mut() = Some(Box::new(move || {
            *slot.borrow_mut() = Some(inner.response_async(true).expect("reentrant request"));
            inner
                .respond(ResponseId::CLOSE)
                .expect("reentrant response");
        }))
    });
    dialog.respond(ResponseId::ACCEPT).unwrap();
    assert_eq!(
        outcome(&mut future),
        DialogOutcome::Response(ResponseId::ACCEPT),
        "nested responses never rewrite the first outcome"
    );
    let mut nested = reentered
        .borrow_mut()
        .take()
        .expect("wake ran on this thread");
    assert_eq!(
        outcome(&mut nested),
        DialogOutcome::Response(ResponseId::CLOSE)
    );
    assert!(!dialog.has_pending_response());
}

#[test]
fn revisions_refuse_responses_after_any_newer_request_or_completion() {
    let dialog = Dialog::new();
    let idle = dialog.response_revision();
    let mut first = dialog.response_async(false).unwrap();
    assert!(matches!(
        dialog.respond_if_revision(ResponseId::OK, idle),
        Err(DialogError::StaleRequest)
    ));
    assert!(pending(&mut first), "a stale response changes nothing");
    let current = dialog.response_revision();
    let restarted: Rc<RefCell<Option<ResponseFuture>>> = Rc::default();
    let slot = restarted.clone();
    let inner = dialog.clone();
    dialog.connect_response(move |_| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = Some(inner.response_async(false).unwrap());
        }
    });
    dialog.respond_if_revision(ResponseId::OK, current).unwrap();
    assert_eq!(outcome(&mut first), DialogOutcome::Response(ResponseId::OK));
    let mut newer = restarted.borrow_mut().take().unwrap();
    assert!(matches!(
        dialog.respond_if_revision(ResponseId::CANCEL, current),
        Err(DialogError::StaleRequest)
    ));
    assert!(
        pending(&mut newer),
        "the newer waiter survives the obsolete response"
    );
    let mut actions = DialogActions::new(vec![
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
        action(DialogActionRole::Positive, ResponseId::OK, "OK"),
    ])
    .unwrap();
    let snapshot = dialog.actions();
    dialog.set_actions(actions.clone()).unwrap();
    assert_eq!(
        snapshot,
        DialogActions::default(),
        "earlier snapshots stay owned"
    );
    assert_eq!(
        actions.actions()[0].response(),
        ResponseId::OK,
        "positive first"
    );
    assert!(matches!(
        actions.set_default_response(Some(ResponseId::HELP)),
        Err(DialogActionError::UnknownResponse)
    ));
    assert_eq!(actions.default_response(), None);
}

fn three_actions(default: Option<ResponseId>) -> DialogActions {
    let mut actions = DialogActions::new(vec![
        action(DialogActionRole::Help, ResponseId::HELP, "Help"),
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
        action(DialogActionRole::Positive, ResponseId::OK, "OK"),
    ])
    .unwrap();
    actions.set_default_response(default).unwrap();
    actions
}

#[test]
fn button_rows_publish_complete_bottom_right_layouts_atomically() {
    assert!(matches!(
        DialogAction::new(DialogActionRole::Custom, ResponseId::new(1), "x", 0, 1),
        Err(DialogActionError::EmptyActionSize)
    ));
    assert!(matches!(
        DialogActions::new(vec![
            action(DialogActionRole::Custom, ResponseId::OK, "a"),
            action(DialogActionRole::Positive, ResponseId::OK, "b"),
        ]),
        Err(DialogActionError::DuplicateResponse)
    ));
    let dialog = Dialog::new();
    dialog.set_actions(three_actions(None)).unwrap();
    let buttons = DialogButtons::new(&dialog);
    assert!(matches!(
        buttons.focused_response(),
        Err(DialogButtonsError::StaleLayout | DialogButtonsError::Widget(_))
    ));
    buttons.synchronize(row(), metrics()).unwrap();
    let placements = dialog.actions().layout(row(), metrics()).unwrap();
    let labels: Vec<_> = placements
        .iter()
        .map(|p| p.action.label().to_owned())
        .collect();
    assert_eq!(labels, ["OK", "Cancel", "Help"]);
    let right = ROW.2 as i64 - PADDING as i64;
    let top = ROW.3 as i64 - PADDING as i64 - BUTTON_HEIGHT as i64;
    let width = BUTTON_WIDTH as i64;
    let step = width + GAP as i64;
    assert_eq!(
        placements.iter().map(|p| p.bounds).collect::<Vec<_>>(),
        vec![
            rect(
                right - 3 * width - 2 * GAP as i64,
                top,
                BUTTON_WIDTH,
                BUTTON_HEIGHT
            ),
            rect(
                right - 3 * width - 2 * GAP as i64 + step,
                top,
                BUTTON_WIDTH,
                BUTTON_HEIGHT
            ),
            rect(right - width, top, BUTTON_WIDTH, BUTTON_HEIGHT),
        ]
    );
    let snapshots = buttons.capture_paint().unwrap();
    let captured: Vec<_> = snapshots
        .iter()
        .map(|s| s.display_text().to_owned())
        .collect();
    assert_eq!(captured, labels, "captures follow action order");
    assert_eq!(snapshots[0].logical_bounds(), placements[0].bounds);
    let narrow = rect(0, 0, 100, 60);
    assert!(matches!(
        buttons.synchronize(narrow, metrics()),
        Err(DialogButtonsError::Layout(
            DialogActionError::InsufficientSpace
        ))
    ));
    let kept = buttons.capture_paint().unwrap();
    assert_eq!(
        kept.len(),
        3,
        "a failed synchronization keeps the previous row"
    );
    assert_eq!(kept[0].logical_bounds(), placements[0].bounds);
    dialog
        .set_actions(
            DialogActions::new(vec![action(
                DialogActionRole::Close,
                ResponseId::CLOSE,
                "Close",
            )])
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        buttons.capture_paint(),
        Err(DialogButtonsError::StaleActions)
    ));
    buttons.synchronize(row(), metrics()).unwrap();
    assert_eq!(buttons.capture_paint().unwrap().len(), 1);
    dialog.destroy();
    assert!(matches!(
        buttons.synchronize(row(), metrics()),
        Err(DialogButtonsError::DialogUnavailable)
    ));
    let owner_less = DialogButtons::new(&Dialog::new());
    assert!(matches!(
        owner_less.synchronize(row(), metrics()),
        Err(DialogButtonsError::DialogUnavailable)
    ));
}

#[test]
fn pointer_and_key_input_route_clicks_to_responses() {
    let dialog = Dialog::new();
    dialog
        .set_actions(three_actions(Some(ResponseId::OK)))
        .unwrap();
    let buttons = DialogButtons::new(&dialog);
    buttons.widget().set_visible(true).unwrap();
    buttons.synchronize(row(), metrics()).unwrap();
    let placements = dialog.actions().layout(row(), metrics()).unwrap();
    let center = |index: usize| {
        let bounds = placements[index].bounds;
        (
            bounds.x() + bounds.width() as i64 / 2,
            bounds.y() + bounds.height() as i64 / 2,
        )
    };
    let responses = Log::default();
    let sink = responses.clone();
    dialog.connect_response(move |response| sink.push(response.value().to_string()));
    let clicks = Log::default();
    let sink = clicks.clone();
    buttons
        .connect_clicked(ResponseId::CANCEL, move |_| sink.push("cancel clicked"))
        .unwrap();
    let (x, y) = center(1);
    assert!(buttons.pointer_press(x, y).unwrap());
    assert_eq!(
        buttons.focused_response().unwrap(),
        Some(ResponseId::CANCEL)
    );
    assert!(responses.entries().is_empty(), "press alone never responds");
    assert!(buttons.pointer_release(x, y).unwrap());
    assert_eq!(clicks.take(), ["cancel clicked"]);
    assert_eq!(responses.take(), ["-6"]);
    let (x, y) = center(2);
    assert!(buttons.pointer_press(x, y).unwrap());
    buttons.pointer_move(0, 0).unwrap();
    buttons.pointer_release(x, y).unwrap();
    assert!(
        responses.take().is_empty(),
        "leaving the button cancels the press"
    );
    assert!(
        !buttons.pointer_press(1, 1).unwrap(),
        "presses outside buttons are ignored"
    );
    buttons.set_focus(None).unwrap();
    assert!(buttons.key(DialogButtonsKey::Enter).unwrap());
    assert_eq!(
        responses.take(),
        ["-5"],
        "Enter without focus uses the explicit default"
    );
    assert!(buttons.key(DialogButtonsKey::Escape).unwrap());
    assert_eq!(
        responses.take(),
        ["-6"],
        "Escape clicks the unique Cancel action"
    );
    assert!(buttons.key(DialogButtonsKey::Tab).unwrap());
    let first = buttons.focused_response().unwrap();
    assert!(buttons.key(DialogButtonsKey::Tab).unwrap());
    let second = buttons.focused_response().unwrap();
    assert_ne!(first, second, "Tab moves focus");
    assert!(buttons.key(DialogButtonsKey::BackTab).unwrap());
    assert_eq!(buttons.focused_response().unwrap(), first);
    buttons.set_focus(Some(ResponseId::HELP)).unwrap();
    assert!(buttons.key(DialogButtonsKey::Space).unwrap());
    assert_eq!(
        responses.take(),
        ["-11"],
        "Space activates the focused button"
    );
    buttons
        .set_response_sensitive(ResponseId::HELP, false)
        .unwrap();
    buttons.key(DialogButtonsKey::Space).unwrap();
    assert!(
        responses.take().is_empty(),
        "insensitive buttons stay silent"
    );
    assert!(matches!(
        buttons.set_response_sensitive(ResponseId::APPLY, false),
        Err(DialogButtonsError::UnknownResponse)
    ));
    let mut waiter = dialog.response_async(true).unwrap();
    let replacement = dialog.clone();
    let row_clone = buttons.clone();
    buttons
        .connect_clicked(ResponseId::OK, move |_| {
            replacement.set_actions(three_actions(None)).unwrap();
            row_clone.synchronize(row(), metrics()).unwrap();
        })
        .unwrap();
    assert!(buttons.activate(ResponseId::OK).unwrap());
    assert!(
        responses.take().is_empty(),
        "a click that replaced the layout responds no more"
    );
    assert!(
        pending(&mut waiter),
        "the obsolete click never reaches the newer waiter"
    );
    dialog.destroy();
    assert!(matches!(
        buttons.key(DialogButtonsKey::Enter),
        Err(DialogButtonsError::DialogUnavailable)
    ));
}

#[test]
fn captured_dialog_buttons_paint_their_boxes_in_action_order() {
    let dialog = Dialog::new();
    dialog
        .set_actions(
            DialogActions::new(vec![
                action(DialogActionRole::Cancel, ResponseId::CANCEL, ""),
                action(DialogActionRole::Positive, ResponseId::OK, ""),
            ])
            .unwrap(),
        )
        .unwrap();
    let buttons = DialogButtons::new(&dialog);
    buttons.synchronize(row(), metrics()).unwrap();
    let hidden = buttons.capture_paint().unwrap();
    assert!(!hidden[0].is_visible(), "a hidden row conceals its buttons");
    assert!(
        hidden[0]
            .clone()
            .paint(
                dejavu(),
                uniform_style(WHITE, WHITE, WHITE, 1),
                FlattenOptions::default()
            )
            .unwrap()
            .fills()
            .is_empty()
    );
    buttons.widget().set_visible(true).unwrap();
    buttons
        .set_response_sensitive(ResponseId::CANCEL, false)
        .unwrap();
    let style = state_style(
        [
            palette(BLUE, RED, WHITE),
            palette(YELLOW, GREEN, WHITE),
            palette(BLUE, RED, WHITE),
            palette(YELLOW, GREEN, WHITE),
        ],
        1,
    );
    let snapshots = buttons.capture_paint().unwrap();
    assert!(snapshots.iter().all(|snapshot| snapshot.is_visible()));
    assert!(snapshots[0].is_sensitive() && !snapshots[1].is_sensitive());
    let placements = dialog.actions().layout(row(), metrics()).unwrap();
    for (snapshot, placement) in snapshots.into_iter().zip(&placements) {
        let sensitive = snapshot.is_sensitive();
        let paint = snapshot
            .paint(dejavu(), style, FlattenOptions::default())
            .unwrap();
        assert!(paint.fills().len() >= 2, "background and border ring");
        let surface = raster(&paint, ROW.2, ROW.3);
        let bounds = placement.bounds;
        let (left, top) = (bounds.x() as u32, bounds.y() as u32);
        let (fill, edge) = if sensitive {
            (BLUE, RED)
        } else {
            (YELLOW, GREEN)
        };
        assert_eq!(pixel(&surface, left, top), edge, "border corner");
        assert_eq!(pixel(&surface, left + bounds.width() - 1, top + 5), edge);
        assert_eq!(
            pixel(&surface, left + 2, top + 2),
            fill,
            "background inside the ring"
        );
        assert_eq!(
            pixel(&surface, left - 1, top),
            WHITE,
            "nothing outside the bounds"
        );
    }
}
