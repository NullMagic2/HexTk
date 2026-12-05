//! Module: hex_toolkit.tests.verify_hex.clip.outgoing
//! Purpose: Prove outgoing INCR observation: bounded send slots, terminal report collection,
//! cancellation, the chunk cap, and the terminal Close report with pending-receive diagnostics.
//! Created: 2026-11-30
//! Architecture: The worker owns a test selection with a 40 000-byte target; raw Xvfb
//! requestors start INCR transfers into distinct properties and consume them by deleting each
//! chunk. A second raw peer owns another selection and feeds the worker's own Read by INCR.

use crate::hex_clip_support::{
    Data, NATIVE_WAIT, SelectionPeer, claim, next_event, pattern, put, run, send_incremental,
    server_time, session_worker, wait, wait_deleted, watch, worker_atom,
};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::x11::{X11EventKind, X11PropertyState};
use hex_toolkit::x11_selection::{
    X11_SELECTION_SEND_MAX_CHUNKS, X11_SELECTION_SEND_SLOTS, X11SelectionError,
    X11SelectionLargeTarget, X11SelectionNotice, X11SelectionOffer, X11SelectionOperation,
    X11SelectionPayload, X11SelectionPendingReceive, X11SelectionReply, X11SelectionSendReport,
    X11SelectionSendState, X11SelectionWorker,
};
use std::sync::Arc;

const SELECTION: &str = "HEX_CLIP_OUT_SELECTION";
const SOURCE: &str = "HEX_CLIP_OUT_SOURCE";
const LARGE: &str = "HEX_CLIP_OUT_LARGE";
const HUGE: &str = "HEX_CLIP_OUT_HUGE";
const DEFERRED: &str = "HEX_CLIP_OUT_DEFERRED";
const TEXT: &str = "UTF8_STRING";
const LARGE_BYTES: usize = 40_000;
const CHUNK: usize = 16_384;

fn large_offer(
    worker: &X11SelectionWorker,
    extra: Vec<X11SelectionLargeTarget>,
) -> Arc<X11SelectionOffer> {
    let target = worker_atom(worker, LARGE);
    let mut targets = vec![X11SelectionLargeTarget {
        target,
        property_type: target,
        data: X11SelectionPayload::new(SelectionFormat::Bits8, &pattern(LARGE_BYTES, 253)).unwrap(),
    }];
    targets.extend(extra);
    Arc::new(X11SelectionOffer::new_large(targets).unwrap())
}

fn sends(worker: &X11SelectionWorker) -> Vec<X11SelectionSendReport> {
    match run(worker, X11SelectionOperation::Sends) {
        X11SelectionReply::Sends(reports) => reports,
        other => panic!("sends: {other:?}"),
    }
}

/// Consume one INCR transfer at the requestor: (marker, data, chunk count).
fn consume(requestor: &mut SelectionPeer, property: u32) -> (Vec<u8>, usize) {
    let (_, _, marker) = requestor.take(property).expect("INCR marker");
    assert_eq!(marker.len(), 4);
    let own = requestor.window.id();
    let mut data = Vec::new();
    let mut chunks = 0;
    loop {
        let mut errors = Vec::new();
        next_event(&mut requestor.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::PropertyChanged { window, atom, state: X11PropertyState::NewValue, .. }
                if window == own && atom == property)
        })
        .expect("next chunk");
        let (_, _, chunk) = requestor.take(property).expect("chunk");
        if chunk.is_empty() {
            return (data, chunks);
        }
        chunks += 1;
        data.extend(chunk);
    }
}

#[test]
fn outgoing_sends_are_observed_collected_and_cancelled_within_bounded_slots() {
    let worker = session_worker();
    let huge = worker_atom(&worker, HUGE);
    let oversized = X11SelectionLargeTarget {
        target: huge,
        property_type: huge,
        data: X11SelectionPayload::new(
            SelectionFormat::Bits8,
            &vec![7; X11_SELECTION_SEND_MAX_CHUNKS * CHUNK + 1],
        )
        .unwrap(),
    };
    assert!(claim(
        &worker,
        SELECTION,
        large_offer(&worker, vec![oversized])
    ));
    let mut requestor = SelectionPeer::open();
    let properties: Vec<String> = (0..=X11_SELECTION_SEND_SLOTS)
        .map(|index| format!("HEX_CLIP_OUT_P{index}"))
        .collect();
    for property in &properties[..X11_SELECTION_SEND_SLOTS] {
        let notify = requestor.convert(SELECTION, LARGE, property).unwrap();
        assert!(notify.property.is_some(), "slot for {property}");
    }
    assert_eq!(
        requestor
            .convert(SELECTION, LARGE, &properties[X11_SELECTION_SEND_SLOTS])
            .unwrap()
            .property,
        None,
        "a ninth concurrent transfer is refused"
    );
    let active = sends(&worker);
    assert_eq!(active.len(), X11_SELECTION_SEND_SLOTS);
    for report in &active {
        assert_eq!(report.state, X11SelectionSendState::Active);
        assert_eq!(
            (report.total_bytes, report.sent_bytes, report.chunks),
            (LARGE_BYTES, 0, 0)
        );
        assert_eq!(report.requestor, requestor.window.id());
    }

    let first = requestor.atom(&properties[0]).id();
    let (data, chunks) = consume(&mut requestor, first);
    assert_eq!(data, pattern(LARGE_BYTES, 253));
    server_time(&worker);
    let reports = sends(&worker);
    let completed: Vec<_> = reports
        .iter()
        .filter(|report| report.state == X11SelectionSendState::Completed)
        .collect();
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].property.id(), first);
    assert_eq!(
        (
            completed[0].sent_bytes,
            completed[0].chunks,
            completed[0].terminated
        ),
        (LARGE_BYTES, chunks, true)
    );
    assert_eq!(chunks, LARGE_BYTES.div_ceil(CHUNK));
    assert_eq!(
        sends(&worker).len(),
        X11_SELECTION_SEND_SLOTS - 1,
        "collected terminal reports leave and free their slot"
    );

    let victim = active[1].id;
    assert!(matches!(
        run(&worker, X11SelectionOperation::CancelSend(victim)),
        X11SelectionReply::SendCancelled(true)
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::CancelSend(victim)),
        X11SelectionReply::SendCancelled(false)
    ));
    let reports = sends(&worker);
    let cancelled = reports.iter().find(|report| report.id == victim).unwrap();
    assert_eq!(cancelled.state, X11SelectionSendState::Cancelled);
    assert_eq!(cancelled.sent_bytes, 0);

    assert_eq!(
        requestor
            .convert(SELECTION, HUGE, &properties[X11_SELECTION_SEND_SLOTS])
            .unwrap()
            .property,
        None,
        "a value needing more than the chunk cap is refused"
    );
    let reply = requestor
        .convert(SELECTION, LARGE, &properties[X11_SELECTION_SEND_SLOTS])
        .unwrap();
    assert!(
        reply.property.is_some(),
        "a freed slot takes a new transfer"
    );
}

#[test]
fn close_reports_interrupted_sends_pending_receive_and_refused_deferred_requests() {
    let worker = session_worker();
    let notices = worker.notices();
    let deferred = worker_atom(&worker, DEFERRED);
    let source = worker_atom(&worker, SOURCE);
    assert!(claim(&worker, SELECTION, large_offer(&worker, Vec::new())));
    let mut requestor = SelectionPeer::open();
    let notify = requestor
        .convert(SELECTION, LARGE, "HEX_CLIP_OUT_CLOSE")
        .unwrap();
    assert!(notify.property.is_some());

    let mut owner = SelectionPeer::open();
    owner.own(SOURCE);
    let mut reading = worker
        .submit(X11SelectionOperation::Read {
            selection: source,
            target: worker_atom(&worker, TEXT),
            time_ms: 0,
            timeout: NATIVE_WAIT,
        })
        .unwrap();
    let request = owner.next_request().expect("read request");
    let window = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    watch(&mut owner, window);
    let property = request.property.unwrap();
    put(&mut owner, window, property, "INCR", Data::Words(vec![100]));
    owner.notify(request, request.property);
    assert!(wait_deleted(&mut owner, window.id(), property));
    send_incremental(&mut owner, window, property, TEXT, &[b"part"], false);

    let mut deferring = SelectionPeer::open();
    let deferred_selection = deferring.atom("HEX_CLIP_OUT_DEFERRED_SELECTION");
    let deferred_owned = worker_atom(&worker, "HEX_CLIP_OUT_DEFERRED_SELECTION");
    let time_ms = server_time(&worker);
    run(
        &worker,
        X11SelectionOperation::Claim {
            selection: deferred_owned,
            offer: Arc::new(X11SelectionOffer::new_deferred(vec![deferred]).unwrap()),
            time_ms,
        },
    );
    let target = deferring.atom(DEFERRED);
    let reply = deferring.atom("HEX_CLIP_OUT_DEFERRED_REPLY");
    deferring
        .connection
        .convert_selection(deferring.window, deferred_selection, target, Some(reply), 0)
        .unwrap();
    deferring.connection.synchronize().unwrap();
    match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => assert_eq!(request.targets, vec![deferred]),
        other => panic!("deferred notice: {other:?}"),
    }
    let mut queued = worker
        .submit(X11SelectionOperation::Read {
            selection: source,
            target: deferred,
            time_ms: 0,
            timeout: NATIVE_WAIT,
        })
        .unwrap();

    let report = match run(&worker, X11SelectionOperation::Close) {
        X11SelectionReply::Closed(report) => report,
        other => panic!("close: {other:?}"),
    };
    assert_eq!(report.sends.len(), 1);
    assert_eq!(report.sends[0].state, X11SelectionSendState::Interrupted);
    assert_eq!(report.sends[0].total_bytes, LARGE_BYTES);
    match &report.receive {
        Some(X11SelectionPendingReceive::Read {
            lower_bound,
            received,
            ..
        }) => assert_eq!(
            (*lower_bound, received.as_slice()),
            (Some(100), &b"part"[..])
        ),
        other => panic!("pending receive: {other:?}"),
    }
    assert_eq!(report.refused_deferred, 1);
    assert_eq!(report.owned.len(), 2);
    assert!(report.served_multiple.is_empty());
    assert!(matches!(wait(&mut reading), Err(X11SelectionError::Closed)));
    assert!(matches!(wait(&mut queued), Err(X11SelectionError::Closed)));
    let mut errors = Vec::new();
    let refused = next_event(&mut deferring.connection, &mut errors, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("deferred requestor answered");
    assert!(matches!(
        refused.kind,
        X11EventKind::SelectionNotified(notify) if notify.property.is_none()
    ));
    let rejected = worker
        .try_submit(X11SelectionOperation::Sends)
        .err()
        .expect("closed");
    assert!(matches!(rejected.operation, X11SelectionOperation::Sends));
    assert!(matches!(rejected.error, X11SelectionError::Closed));
    assert!(worker.submit(X11SelectionOperation::Sends).is_err());
}
