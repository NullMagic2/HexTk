//! Module: hex_toolkit.tests.verify_hex.clip.label
//! Purpose: Prove UTF8 offers, immutable Label selection offers and the typed Label copy claim:
//! preparation, checked admission with the exact refused Claim, and once-owned completion.
//! Created: 2026-11-30
//! Architecture: Offers are built from real Label widgets and hand-edited snapshots without a
//! worker; the copy future runs against the worker and a raw Xvfb requestor reads the claimed
//! test selection. Queued states come from a Read held by a silent owner.

use crate::hex_clip_support::{
    SelectionPeer, answer_text, connect, hold_receive, run, server_time, session_worker, wait,
    worker_atom,
};
use crate::hex_h01_support::{counting_waker, poll_once};
use crate::hex_h03b_support::{atom, words};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::widget::{Label, LabelPolicyError, LabelSelection};
use hex_toolkit::x11::MAX_X11_PROPERTY_BYTES;
use hex_toolkit::x11_selection::{
    MAX_X11_SELECTION_BYTES, X11_SELECTION_QUEUE_LIMIT, X11LabelCopyError, X11LabelCopyRequest,
    X11LabelOfferError, X11LabelSelectionOffer, X11SelectionCancel, X11SelectionCollectError,
    X11SelectionError, X11SelectionOffer, X11SelectionOperation, X11SelectionReply,
    X11SelectionStorage,
};
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;

const SELECTION: &str = "HEX_CLIP_LABEL_SELECTION";
const HELD: &str = "HEX_CLIP_LABEL_HELD";
const QUEUED_SELECTION: &str = "HEX_CLIP_LABEL_QUEUED";
const TEXT: &str = "UTF8_STRING";
const REPLY: &str = "HEX_CLIP_LABEL_REPLY";

fn selected_label(text: &str, start: i32, end: i32) -> Label {
    let label = Label::new(text);
    label.set_selectable(true).unwrap();
    label.select_region(start, end).unwrap();
    label
}

#[test]
fn utf8_offers_keep_exact_bytes_and_storage_class_without_native_work() {
    let mut connection = connect();
    let utf8 = atom(&mut connection, TEXT);
    for text in ["", "a\0b", "caf\u{e9}"] {
        let offer = X11SelectionOffer::utf8(utf8, text).unwrap();
        let [entry] = offer.ready_targets() else {
            panic!("one target");
        };
        assert_eq!((entry.target, entry.property_type), (utf8, utf8));
        assert_eq!(entry.data.format(), SelectionFormat::Bits8);
        assert_eq!(
            entry.data.bytes(),
            text.as_bytes(),
            "exact length-delimited bytes"
        );
        assert!(offer.deferred_targets().is_empty());
    }
    let direct = "d".repeat(MAX_X11_PROPERTY_BYTES);
    let large = "l".repeat(MAX_X11_PROPERTY_BYTES + 1);
    let most = "m".repeat(MAX_X11_SELECTION_BYTES);
    let storage = |text: &str| {
        X11SelectionOffer::utf8(utf8, text).unwrap().ready_targets()[0]
            .data
            .storage()
    };
    assert_eq!(storage(&direct), X11SelectionStorage::Direct);
    assert_eq!(storage(&large), X11SelectionStorage::Incremental);
    assert_eq!(storage(&most), X11SelectionStorage::Incremental);
    let over = "o".repeat(MAX_X11_SELECTION_BYTES + 1);
    assert!(matches!(
        X11SelectionOffer::utf8(utf8, &over),
        Err(X11SelectionError::Limit("UTF8 offer bytes"))
    ));

    let worker = session_worker();
    let utf8 = worker_atom(&worker, TEXT);
    let selection = worker_atom(&worker, SELECTION);
    let nul = Arc::new(X11SelectionOffer::utf8(utf8, "x\0y").unwrap());
    let time_ms = server_time(&worker);
    let claimed = run(
        &worker,
        X11SelectionOperation::Claim {
            selection,
            offer: nul,
            time_ms,
        },
    );
    assert!(matches!(claimed, X11SelectionReply::Claimed(report) if report.confirmed));
    let mut requestor = SelectionPeer::open();
    let reply = requestor
        .convert(SELECTION, TEXT, REPLY)
        .unwrap()
        .property
        .unwrap();
    let (kind, format, bytes) = requestor.take(reply).unwrap();
    assert_eq!((kind, format, bytes), (utf8.id(), 8, b"x\0y".to_vec()));
    let large = Arc::new(X11SelectionOffer::utf8(utf8, &large).unwrap());
    let time_ms = server_time(&worker);
    run(
        &worker,
        X11SelectionOperation::Claim {
            selection,
            offer: large,
            time_ms,
        },
    );
    let reply = requestor
        .convert(SELECTION, TEXT, REPLY)
        .unwrap()
        .property
        .unwrap();
    let (kind, _, marker) = requestor.take(reply).unwrap();
    assert_eq!(
        kind,
        requestor.atom("INCR").id(),
        "storage above 16 KiB uses INCR"
    );
    assert_eq!(words(&marker), vec![(MAX_X11_PROPERTY_BYTES + 1) as u32]);
}

#[test]
fn label_offers_snapshot_selected_text_and_keep_typed_extraction_failures() {
    let mut connection = connect();
    let utf8 = atom(&mut connection, TEXT);
    let primary = atom(&mut connection, "PRIMARY");
    let owner_before = connection.get_selection_owner(primary).unwrap().window;
    let label = selected_label("Hello w\u{f6}rld", 6, 11);
    let offer = X11LabelSelectionOffer::from_label(&label, utf8)
        .unwrap()
        .expect("selected text");
    assert_eq!(offer.text(), "w\u{f6}rld");
    assert_eq!(
        offer.offer().ready_targets()[0].data.bytes(),
        "w\u{f6}rld".as_bytes()
    );
    assert!(Rc::ptr_eq(offer.source(), &label.snapshot()));

    label.set_text("replaced").unwrap();
    label.select_region(0, 3).unwrap();
    assert_eq!(
        offer.text(),
        "w\u{f6}rld",
        "later Label changes never substitute"
    );
    assert_eq!(&*offer.source().text, "Hello w\u{f6}rld");
    assert_eq!(
        offer.offer().ready_targets()[0].data.bytes(),
        "w\u{f6}rld".as_bytes()
    );

    let collapsed = selected_label("collapsed", 2, 2);
    assert!(
        X11LabelSelectionOffer::from_label(&collapsed, utf8)
            .unwrap()
            .is_none()
    );
    let plain = Label::new("plain");
    plain.select_region(0, 3).unwrap();
    assert!(
        X11LabelSelectionOffer::from_label(&plain, utf8)
            .unwrap()
            .is_none(),
        "a nonselectable Label offers nothing"
    );
    let mut broken = (*label.snapshot()).clone();
    broken.selection = LabelSelection {
        anchor: 1,
        cursor: 99,
    };
    assert!(matches!(
        X11LabelSelectionOffer::from_snapshot(Rc::new(broken), utf8),
        Err(X11LabelOfferError::Extraction(
            LabelPolicyError::SelectionBoundsInvalid
        ))
    ));
    let mut huge = (*label.snapshot()).clone();
    huge.text = "h".repeat(MAX_X11_SELECTION_BYTES + 1).into();
    huge.selection = LabelSelection {
        anchor: 0,
        cursor: MAX_X11_SELECTION_BYTES + 1,
    };
    assert!(matches!(
        X11LabelSelectionOffer::from_snapshot(Rc::new(huge), utf8),
        Err(X11LabelOfferError::Offer(X11SelectionError::Limit(_)))
    ));
    assert_eq!(
        connection.get_selection_owner(primary).unwrap().window,
        owner_before,
        "building offers acquires no selection"
    );
}

#[test]
fn label_copy_prepares_claims_once_and_reports_the_native_outcome() {
    let worker = session_worker();
    let utf8 = worker_atom(&worker, TEXT);
    let selection = worker_atom(&worker, SELECTION);
    let label = selected_label("copy me", 0, 4);
    assert!(matches!(
        X11LabelCopyRequest::prepare(label.snapshot(), utf8, selection, 0),
        Err(X11LabelCopyError::MissingTimestamp)
    ));
    let unselected = selected_label("nothing", 3, 3);
    assert!(
        X11LabelCopyRequest::prepare(unselected.snapshot(), utf8, selection, 1)
            .unwrap()
            .is_none(),
        "an absent selection produces no operation"
    );
    let time_ms = server_time(&worker);
    let request = X11LabelCopyRequest::prepare(label.snapshot(), utf8, selection, time_ms)
        .unwrap()
        .unwrap();
    assert_eq!((request.selection, request.time_ms), (selection, time_ms));
    match request.operation() {
        X11SelectionOperation::Claim {
            selection: claimed,
            offer,
            time_ms: claimed_time,
        } => {
            assert!(Arc::ptr_eq(&offer, request.offer.offer()));
            assert_eq!((claimed, claimed_time), (selection, time_ms));
        }
        other => panic!("not a Claim: {other:?}"),
    }
    let mut future = request.clone().submit(&worker).unwrap();
    let id = future.id();
    let report = wait(&mut future).unwrap();
    assert_eq!(report.id, id);
    assert!(report.native.as_ref().unwrap().confirmed);
    assert_eq!(report.request.offer.text(), "copy");
    assert!(report.diagnosis.is_clean());
    let (_, waker) = counting_waker();
    assert!(matches!(
        poll_once(&mut future, &waker),
        Poll::Ready(Err(X11SelectionCollectError::AlreadyCollected))
    ));
    let mut requestor = SelectionPeer::open();
    let reply = requestor
        .convert(SELECTION, TEXT, REPLY)
        .unwrap()
        .property
        .unwrap();
    assert_eq!(requestor.take(reply).unwrap().2, b"copy");

    label.select_region(5, 7).unwrap();
    let older = X11LabelCopyRequest::prepare(label.snapshot(), utf8, selection, time_ms - 1)
        .unwrap()
        .unwrap();
    let report = wait(&mut older.submit(&worker).unwrap()).unwrap();
    assert!(
        matches!(
            report.native,
            Err(X11SelectionError::Invalid(
                "acquisition predates current ownership"
            ))
        ),
        "a refused claim keeps its native error and is not retried"
    );
    let reply = requestor
        .convert(SELECTION, TEXT, REPLY)
        .unwrap()
        .property
        .unwrap();
    assert_eq!(requestor.take(reply).unwrap().2, b"copy", "no replacement");
}

#[test]
fn label_copy_admission_returns_the_exact_claim_and_withdraws_only_queued_work() {
    let worker = session_worker();
    let utf8 = worker_atom(&worker, TEXT);
    let selection = worker_atom(&worker, QUEUED_SELECTION);
    let time_ms = server_time(&worker);
    let label = selected_label("queued text", 0, 6);
    let request = X11LabelCopyRequest::prepare(label.snapshot(), utf8, selection, time_ms)
        .unwrap()
        .unwrap();
    label.set_text("gone").unwrap();
    drop(label);
    assert_eq!(
        request.offer.text(),
        "queued",
        "the prepared snapshot outlives the widget"
    );
    let mut owner = SelectionPeer::open();
    owner.own(HELD);
    let (mut held, event) = hold_receive(&worker, &mut owner, HELD);
    let cancelled = request.clone().submit(&worker).unwrap();
    assert_eq!(cancelled.cancel(), X11SelectionCancel::Cancelled);
    let dropped = request.clone().submit(&worker).unwrap();
    drop(dropped);
    let mut fillers = Vec::new();
    for _ in 0..X11_SELECTION_QUEUE_LIMIT {
        fillers.push(request.clone().submit(&worker).unwrap());
    }
    let rejected = request.clone().submit(&worker).unwrap_err();
    assert!(matches!(rejected.error, X11SelectionError::Backpressure));
    match &rejected.operation {
        X11SelectionOperation::Claim { offer, .. } => {
            assert!(Arc::ptr_eq(offer, rejected.request.offer.offer()))
        }
        other => panic!("rejected operation: {other:?}"),
    }
    for filler in &fillers {
        assert_eq!(filler.cancel(), X11SelectionCancel::Cancelled);
    }
    let mut cancelled = cancelled;
    let report = wait(&mut cancelled).unwrap();
    assert!(matches!(report.native, Err(X11SelectionError::Cancelled)));
    assert_eq!(report.request.offer.text(), "queued");
    answer_text(&mut owner, event, b"held");
    wait(&mut held).unwrap();
    let mut observer = connect();
    let observed = atom(&mut observer, QUEUED_SELECTION);
    assert!(
        observer
            .get_selection_owner(observed)
            .unwrap()
            .window
            .is_none(),
        "no withdrawn claim ever ran"
    );

    let mut running = request.clone().submit(&worker).unwrap();
    let report = wait(&mut running).unwrap();
    assert!(report.native.unwrap().confirmed);
    assert_eq!(running.cancel(), X11SelectionCancel::Finished);
    run(&worker, X11SelectionOperation::Close);
    let closed = request.submit(&worker).unwrap_err();
    assert!(matches!(closed.error, X11SelectionError::Closed));
    assert!(matches!(
        closed.operation,
        X11SelectionOperation::Claim { .. }
    ));
}
