//! Module: hex_toolkit.tests.verify_hex.fb.scheduling
//! Purpose: Verify contained Dialog response-future scheduling panics (waker wake, waker drop,
//! panicking panic payloads) and that committed outcomes and response callbacks survive them.
//! Created: 2026-12-02
//! Architecture: Response futures are polled by hand with Wake implementations that panic on
//! wake or drop, or panic with a payload whose own drop panics.

use hex_toolkit::dialog::{Dialog, DialogOutcome, DialogSchedulingDiagnostics, ResponseId};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("waker wake panics");
    }
}

struct DropPanic;

impl Wake for DropPanic {
    fn wake(self: Arc<Self>) {}
}

impl Drop for DropPanic {
    fn drop(&mut self) {
        panic!("waker drop panics");
    }
}

struct BadPayload;

impl Drop for BadPayload {
    fn drop(&mut self) {
        panic!("payload drop panics");
    }
}

struct PayloadWake;

impl Wake for PayloadWake {
    fn wake(self: Arc<Self>) {
        std::panic::panic_any(BadPayload);
    }
}

struct Quiet;

impl Wake for Quiet {
    fn wake(self: Arc<Self>) {}
}

fn poll_with(
    future: &mut hex_toolkit::dialog::ResponseFuture,
    waker: Waker,
) -> Poll<DialogOutcome> {
    let mut context = Context::from_waker(&waker);
    Pin::new(future).poll(&mut context)
}

#[test]
fn panicking_wakes_are_counted_and_the_committed_response_still_completes() {
    let dialog = Dialog::new();
    assert_eq!(
        dialog.scheduling_diagnostics(),
        DialogSchedulingDiagnostics::default()
    );
    let heard = Rc::new(Cell::new(0));
    let sink = heard.clone();
    dialog.connect_response(move |_| sink.set(sink.get() + 1));
    let mut future = dialog.response_async(true).unwrap();
    assert!(poll_with(&mut future, Waker::from(Arc::new(PanickingWake))).is_pending());
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(
        heard.get(),
        1,
        "response callbacks ran after the contained wake panic"
    );
    assert_eq!(dialog.scheduling_diagnostics().wake_panics, 1);
    assert_eq!(
        poll_with(&mut future, Waker::from(Arc::new(Quiet))),
        Poll::Ready(DialogOutcome::Response(ResponseId::OK)),
        "the committed outcome is kept"
    );
    assert!(!dialog.is_modal());
}

#[test]
fn panicking_waker_drops_and_payload_cleanup_are_counted_separately() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(false).unwrap();
    assert!(poll_with(&mut future, Waker::from(Arc::new(DropPanic))).is_pending());
    assert!(
        poll_with(&mut future, Waker::from(Arc::new(Quiet))).is_pending(),
        "replacing the stored waker drops it"
    );
    assert_eq!(dialog.scheduling_diagnostics().waker_drop_panics, 1);
    assert!(poll_with(&mut future, Waker::from(Arc::new(PayloadWake))).is_pending());
    dialog.cancel();
    let counts = dialog.scheduling_diagnostics();
    assert_eq!(
        (counts.wake_panics, counts.payload_cleanup_panics),
        (1, 1),
        "the payload whose drop panicked is retained, not unwound twice"
    );
    assert_eq!(
        poll_with(&mut future, Waker::from(Arc::new(Quiet))),
        Poll::Ready(DialogOutcome::Cancelled)
    );
    let mut second = dialog.response_async(false).unwrap();
    assert!(poll_with(&mut second, Waker::from(Arc::new(DropPanic))).is_pending());
    drop(second);
    assert!(
        dialog.scheduling_diagnostics().waker_drop_panics >= 1,
        "dropping a pending future with a panicking waker is contained"
    );
    let mut third = dialog.response_async(false).unwrap();
    assert!(poll_with(&mut third, Waker::from(Arc::new(PanickingWake))).is_pending());
    dialog.destroy();
    assert_eq!(dialog.scheduling_diagnostics().wake_panics, 2);
    assert_eq!(
        poll_with(&mut third, Waker::from(Arc::new(Quiet))),
        Poll::Ready(DialogOutcome::Destroyed)
    );
}
