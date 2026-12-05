//! Module: hex_toolkit.tests.verify_hex.clip.multiple
//! Purpose: Prove requestor-side ICCCM MULTIPLE: preflight, dispatch, reply correlation,
//! direct and INCR children under limits, retirement with quarantine, and the shared slot.
//! Created: 2026-11-30
//! Architecture: The selection worker requests from a raw Xvfb peer that owns a test selection
//! and plays the owner by hand: it reads the pair list, writes children, rewrites the list and
//! notifies. Barriers are server-ordered (an owner-observed request or a ServerTime job).

use crate::hex_clip_support::{
    Data, NATIVE_WAIT, SelectionPeer, answer_multiple, answer_text, claim, hold_receive,
    next_multiple, pattern, put, run, send_incremental, server_time, session_worker, wait,
    wait_deleted, watch, worker_atom,
};
use crate::hex_h01_support::{counting_waker, poll_once};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::x11::{X11Atom, X11SelectionNotifyEvent};
use hex_toolkit::x11_selection::{
    X11_MULTIPLE_CHILD_MAX_CHUNKS, X11_MULTIPLE_MAX_CHUNKS, X11_MULTIPLE_MAX_PAIRS,
    X11_MULTIPLE_QUARANTINE_LIMIT, X11MultipleChildOutcome, X11MultiplePair, X11MultiplePreflight,
    X11MultipleReport, X11MultipleRequest, X11MultipleStatus, X11SelectionCancel,
    X11SelectionCollectError, X11SelectionError, X11SelectionLargeTarget, X11SelectionOffer,
    X11SelectionOperation, X11SelectionPayload, X11SelectionReply, X11SelectionStoreOutcome,
    X11SelectionStoreTargets, X11SelectionWorker,
};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

const SELECTION: &str = "HEX_CLIP_MULTIPLE_SELECTION";
const TEXT: &str = "UTF8_STRING";
const LARGE: &str = "HEX_CLIP_LARGE";
const UNOFFERED: &str = "HEX_CLIP_UNOFFERED";
const CONTROL: &str = "_HEX_TOOLKIT_MULTIPLE";
const SHORT_TIMEOUT: Duration = Duration::from_millis(300);
/// Chunks each child sends below the per-child cap, so only the aggregate budget can trip.
const AGGREGATE_CHUNKS_PER_CHILD: usize = 60;

fn atoms(worker: &X11SelectionWorker, prefix: &str, count: usize) -> Vec<X11Atom> {
    (0..count)
        .map(|index| worker_atom(worker, &format!("{prefix}{index}")))
        .collect()
}

fn request(selection: X11Atom, pairs: Vec<X11MultiplePair>, time_ms: u32) -> X11MultipleRequest {
    X11MultipleRequest {
        selection,
        pairs,
        time_ms,
        timeout: NATIVE_WAIT,
    }
}

fn pairs(targets: &[X11Atom], properties: &[X11Atom]) -> Vec<X11MultiplePair> {
    targets
        .iter()
        .zip(properties)
        .map(|(target, property)| X11MultiplePair {
            target: *target,
            property: *property,
        })
        .collect()
}

fn refusal(worker: &X11SelectionWorker, request: X11MultipleRequest) -> X11MultiplePreflight {
    let mut future = worker
        .submit(X11SelectionOperation::ReadMultiple(request))
        .unwrap();
    match wait(&mut future) {
        Err(X11SelectionError::Preflight(preflight)) => preflight,
        other => panic!("not a preflight refusal: {other:?}"),
    }
}

fn multiple_report(result: Result<X11SelectionReply, X11SelectionError>) -> X11MultipleReport {
    match result {
        Ok(X11SelectionReply::Multiple(report)) => report,
        other => panic!("not a MULTIPLE report: {other:?}"),
    }
}

fn value_bytes(outcome: &X11MultipleChildOutcome) -> &[u8] {
    match outcome {
        X11MultipleChildOutcome::Value(value) => &value.bytes,
        other => panic!("not a value: {other:?}"),
    }
}

/// Whether the requestor window still holds property (read by another client).
fn has_property(owner: &mut SelectionPeer, window: u32, property: &str) -> bool {
    let window = owner.connection.peer_window(window).unwrap();
    let property = owner.atom(property);
    let reply = owner
        .connection
        .get_property(window, property, None, 0, 16, false)
        .unwrap();
    reply.property_type.is_some()
}

#[test]
fn multiple_preflight_refuses_bad_pairs_before_any_native_effect() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let properties = atoms(&worker, "HEX_CLIP_PRE_P", X11_MULTIPLE_MAX_PAIRS + 1);

    let mut first = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target: text,
            time_ms: 0,
            timeout: NATIVE_WAIT,
        })
        .unwrap();
    let learned = owner.next_request().expect("first read");
    answer_text(&mut owner, learned, b"first");
    wait(&mut first).unwrap();
    let requestor = learned.requestor_window;
    let window = owner.connection.peer_window(requestor).unwrap();
    let stale = properties[0].id();
    put(
        &mut owner,
        window,
        stale,
        TEXT,
        Data::Bytes(b"stale".to_vec()),
    );
    owner.connection.synchronize().unwrap();

    let targets = vec![text; X11_MULTIPLE_MAX_PAIRS + 1];
    assert_eq!(
        refusal(&worker, request(selection, Vec::new(), 0)),
        X11MultiplePreflight::Empty
    );
    assert_eq!(
        refusal(&worker, request(selection, pairs(&targets, &properties), 0)),
        X11MultiplePreflight::TooManyPairs {
            pairs: X11_MULTIPLE_MAX_PAIRS + 1
        }
    );
    let foreign_selection = owner.atom(SELECTION);
    assert_eq!(
        refusal(
            &worker,
            request(foreign_selection, pairs(&[text], &properties), 0)
        ),
        X11MultiplePreflight::ForeignSelection,
        "an atom of another connection is refused even with the same number"
    );
    let foreign = owner.atom("HEX_CLIP_PRE_FOREIGN");
    assert_eq!(
        refusal(
            &worker,
            request(
                selection,
                pairs(&[text, text], &[properties[0], foreign]),
                0
            )
        ),
        X11MultiplePreflight::Foreign { index: 1 }
    );
    let multiple = worker_atom(&worker, "MULTIPLE");
    assert_eq!(
        refusal(
            &worker,
            request(selection, pairs(&[text, multiple], &properties[..2]), 0)
        ),
        X11MultiplePreflight::Nested { index: 1 }
    );
    for reserved in [CONTROL, "_HEX_TOOLKIT_SELECTION", "_HEX_TOOLKIT_TIMESTAMP"] {
        let reserved = worker_atom(&worker, reserved);
        assert_eq!(
            refusal(&worker, request(selection, pairs(&[text], &[reserved]), 0)),
            X11MultiplePreflight::Reserved { index: 0 }
        );
    }
    let string = worker_atom(&worker, "STRING");
    assert_eq!(
        refusal(
            &worker,
            request(
                selection,
                pairs(&[text, string], &[properties[0], properties[0]]),
                0
            )
        ),
        X11MultiplePreflight::Aliased { index: 1 }
    );
    let mut unbounded = request(selection, pairs(&[text], &properties), 0);
    unbounded.timeout = Duration::MAX;
    assert_eq!(refusal(&worker, unbounded), X11MultiplePreflight::Timeout);

    let mut after = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target: text,
            time_ms: 0,
            timeout: NATIVE_WAIT,
        })
        .unwrap();
    let next = owner.next_request().expect("plain read after refusals");
    assert_eq!(
        next.target,
        owner.atom(TEXT).id(),
        "no refused MULTIPLE reached the owner before this server-ordered read"
    );
    assert!(
        has_property(&mut owner, requestor, "HEX_CLIP_PRE_P0"),
        "refusals deleted no child property"
    );
    assert!(
        !has_property(&mut owner, requestor, CONTROL),
        "refusals wrote no pair list"
    );
    answer_text(&mut owner, next, b"after");
    match wait(&mut after) {
        Ok(X11SelectionReply::Value(value)) => assert_eq!(value.bytes, b"after"),
        other => panic!("read after refusals: {other:?}"),
    }
}

#[test]
fn multiple_dispatch_correlates_direct_incremental_and_refused_children() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let targets = [
        worker_atom(&worker, TEXT),
        worker_atom(&worker, LARGE),
        worker_atom(&worker, UNOFFERED),
    ];
    let properties = atoms(&worker, "HEX_CLIP_DISPATCH_P", 3);
    let time_ms = server_time(&worker);

    let mut first = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target: targets[0],
            time_ms,
            timeout: NATIVE_WAIT,
        })
        .unwrap();
    let learned = owner.next_request().expect("first read");
    owner.answer(learned, targets[0].id(), b"first");
    wait(&mut first).unwrap();
    let window = owner
        .connection
        .peer_window(learned.requestor_window)
        .unwrap();
    put(
        &mut owner,
        window,
        properties[0].id(),
        TEXT,
        Data::Bytes(b"stale".to_vec()),
    );
    owner.connection.synchronize().unwrap();

    let sent = request(selection, pairs(&targets, &properties), time_ms);
    let mut future = worker
        .submit(X11SelectionOperation::ReadMultiple(sent))
        .unwrap();
    let call = next_multiple(&mut owner);
    assert_eq!(call.control, owner.atom(CONTROL), "session-owned control");
    assert_eq!(call.list_type, owner.atom("ATOM_PAIR").id());
    let expected: Vec<u32> = targets
        .iter()
        .zip(&properties)
        .flat_map(|(target, property)| [target.id(), property.id()])
        .collect();
    assert_eq!(call.words, expected, "ordered pairs reach the owner");
    assert_eq!(call.request.time_ms, time_ms);
    assert!(
        !has_property(&mut owner, call.requestor.id(), "HEX_CLIP_DISPATCH_P0"),
        "child preparation deleted the stale value before the conversion"
    );

    watch(&mut owner, call.requestor);
    let large = pattern(40_000, 251);
    put(
        &mut owner,
        call.requestor,
        properties[0].id(),
        TEXT,
        Data::Bytes(b"direct\0value".to_vec()),
    );
    put(
        &mut owner,
        call.requestor,
        properties[1].id(),
        "INCR",
        Data::Words(vec![large.len() as u32]),
    );
    let mut reply = expected.clone();
    reply[5] = 0;
    answer_multiple(&mut owner, &call, "ATOM_PAIR", reply);
    assert!(wait_deleted(
        &mut owner,
        call.requestor.id(),
        properties[1].id()
    ));
    let chunks: Vec<&[u8]> = large.chunks(16_384).collect();
    send_incremental(
        &mut owner,
        call.requestor,
        properties[1].id(),
        LARGE,
        &chunks,
        true,
    );

    let report = multiple_report(wait(&mut future));
    assert!(matches!(report.status, X11MultipleStatus::Completed));
    assert_eq!(report.request.pairs.len(), 3, "the request is retained");
    assert_eq!(value_bytes(&report.children[0].outcome), b"direct\0value");
    match &report.children[1].outcome {
        X11MultipleChildOutcome::Value(value) => {
            assert_eq!(value.bytes, large);
            assert_eq!((value.property_type, value.format), (targets[1], 8));
        }
        other => panic!("incremental child: {other:?}"),
    }
    assert_eq!(report.children[1].chunks, chunks.len());
    assert!(matches!(
        report.children[2].outcome,
        X11MultipleChildOutcome::Refused
    ));
    assert!(report.control_acknowledged && report.quarantined.is_empty());
    assert!(
        !has_property(&mut owner, call.requestor.id(), CONTROL),
        "the pair list is deleted once every child ended"
    );

    let unowned = worker_atom(&worker, "HEX_CLIP_UNOWNED_SELECTION");
    let mut refused = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            unowned,
            pairs(&targets[..1], &properties[..1]),
            0,
        )))
        .unwrap();
    let report = multiple_report(wait(&mut refused));
    assert!(matches!(report.status, X11MultipleStatus::OwnerRefused));
    assert!(matches!(
        report.children[0].outcome,
        X11MultipleChildOutcome::Refused
    ));
    assert!(report.control_acknowledged && report.quarantined.is_empty());
}

#[test]
fn multiple_correlation_refuses_changed_lists_and_quarantines_unread_children() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let string = worker_atom(&worker, "STRING");
    let properties = atoms(&worker, "HEX_CLIP_CORR_P", 6);
    let time_ms = server_time(&worker);

    let mut legacy = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties[..1]),
            time_ms,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    put(
        &mut owner,
        call.requestor,
        properties[0].id(),
        TEXT,
        Data::Bytes(b"legacy".to_vec()),
    );
    let stale = X11SelectionNotifyEvent {
        time_ms: time_ms.wrapping_add(1),
        requestor_window: call.request.requestor_window,
        selection: call.request.selection,
        target: call.request.target,
        property: call.request.property,
    };
    owner
        .connection
        .send_selection_notify(call.requestor, stale)
        .unwrap();
    owner.connection.synchronize().unwrap();
    server_time(&worker);
    let (_, waker) = counting_waker();
    assert!(
        poll_once(&mut legacy, &waker).is_pending(),
        "a notification with another time is not this MULTIPLE's answer"
    );
    answer_multiple(&mut owner, &call, "ATOM", call.words.clone());
    let report = multiple_report(wait(&mut legacy));
    assert!(matches!(report.status, X11MultipleStatus::Completed));
    assert_eq!(
        value_bytes(&report.children[0].outcome),
        b"legacy",
        "a legacy ATOM pair list is admitted"
    );

    let mut changed = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text, text], &properties[1..3]),
            time_ms,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    let mut list = call.words.clone();
    list[2] = string.id();
    answer_multiple(&mut owner, &call, "ATOM_PAIR", list);
    let report = multiple_report(wait(&mut changed));
    assert!(matches!(
        report.status,
        X11MultipleStatus::Failed(X11SelectionError::Invalid(
            "MULTIPLE reply changed a target"
        ))
    ));
    assert!(
        report
            .children
            .iter()
            .all(|child| matches!(child.outcome, X11MultipleChildOutcome::Unanswered))
    );
    assert_eq!(report.quarantined, properties[1..3].to_vec());
    assert!(!report.control_acknowledged, "an interrupted list stays");

    assert_eq!(
        refusal(
            &worker,
            request(selection, pairs(&[text], &properties[2..3]), 0)
        ),
        X11MultiplePreflight::Quarantined { index: 0 },
        "a property a late owner may still write is not reused"
    );

    let mut short = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text, text], &properties[3..5]),
            time_ms,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    answer_multiple(&mut owner, &call, "ATOM_PAIR", call.words[..2].to_vec());
    let report = multiple_report(wait(&mut short));
    assert!(matches!(
        report.status,
        X11MultipleStatus::Failed(X11SelectionError::Invalid("MULTIPLE reply pair list"))
    ));

    let mut other_property = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties[5..6]),
            time_ms,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    owner.notify(call.request, Some(properties[5].id()));
    let report = multiple_report(wait(&mut other_property));
    assert!(matches!(
        report.status,
        X11MultipleStatus::Failed(X11SelectionError::Invalid(
            "unexpected MULTIPLE reply property"
        ))
    ));
}

#[test]
fn multiple_children_fail_alone_under_limits_while_others_complete() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let large = worker_atom(&worker, LARGE);
    let properties = atoms(&worker, "HEX_CLIP_LIMIT_P", 5);
    let targets = [text, large, large, large, large];
    let mut future = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&targets, &properties),
            0,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    watch(&mut owner, call.requestor);
    let window = call.requestor;
    let id = |index: usize| properties[index].id();
    put(
        &mut owner,
        window,
        id(0),
        TEXT,
        Data::Bytes(b"direct".to_vec()),
    );
    let markers = [
        X11_MULTIPLE_CHILD_MAX_CHUNKS as u32 + 1,
        1024 * 1024 + 1,
        10,
        2,
    ];
    for (offset, marker) in markers.iter().enumerate() {
        put(
            &mut owner,
            window,
            id(offset + 1),
            "INCR",
            Data::Words(vec![*marker]),
        );
    }
    answer_multiple(&mut owner, &call, "ATOM_PAIR", call.words.clone());
    for index in [1, 3, 4] {
        assert!(
            wait_deleted(&mut owner, window.id(), id(index)),
            "marker read"
        );
    }
    let chunks = vec![&b"x"[..]; X11_MULTIPLE_CHILD_MAX_CHUNKS + 1];
    send_incremental(&mut owner, window, id(1), LARGE, &chunks, false);
    send_incremental(&mut owner, window, id(3), LARGE, &[b"abc"], true);
    send_incremental(&mut owner, window, id(4), LARGE, &[b"a"], false);
    send_incremental(&mut owner, window, id(4), TEXT, &[b"b"], false);

    let report = multiple_report(wait(&mut future));
    assert!(matches!(report.status, X11MultipleStatus::Completed));
    assert_eq!(value_bytes(&report.children[0].outcome), b"direct");
    let failure = |index: usize| match &report.children[index].outcome {
        X11MultipleChildOutcome::Failed { error, prefix } => (error.clone(), prefix.clone()),
        other => panic!("child {index} did not fail: {other:?}"),
    };
    let (error, prefix) = failure(1);
    assert!(matches!(
        error,
        X11SelectionError::Limit("MULTIPLE INCR chunks")
    ));
    assert_eq!(
        prefix.len(),
        X11_MULTIPLE_CHILD_MAX_CHUNKS,
        "the prefix received before the limit is kept"
    );
    assert_eq!(report.children[1].chunks, X11_MULTIPLE_CHILD_MAX_CHUNKS + 1);
    assert!(matches!(
        failure(2).0,
        X11SelectionError::Limit("INCR lower bound")
    ));
    let (error, prefix) = failure(3);
    assert!(matches!(
        error,
        X11SelectionError::Invalid("INCR shorter than lower bound")
    ));
    assert_eq!(prefix, b"abc");
    let (error, prefix) = failure(4);
    assert!(matches!(
        error,
        X11SelectionError::Invalid("INCR type/format changed")
    ));
    assert_eq!(prefix, b"a");
    assert_eq!(
        report.quarantined,
        properties[1..].to_vec(),
        "failed children are quarantined, the finished value is not"
    );
    assert!(report.control_acknowledged, "every child ended");
    assert!(report.children[0].reads >= 1 && report.children[1].reads > report.children[1].chunks);
}

#[test]
fn multiple_retirement_keeps_values_and_prefixes_and_bounds_its_quarantine() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let large = worker_atom(&worker, LARGE);
    let properties = atoms(&worker, "HEX_CLIP_RETIRE_P", 2);
    let mut future = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text, large], &properties),
            0,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    watch(&mut owner, call.requestor);
    put(
        &mut owner,
        call.requestor,
        properties[0].id(),
        TEXT,
        Data::Bytes(b"kept".to_vec()),
    );
    put(
        &mut owner,
        call.requestor,
        properties[1].id(),
        "INCR",
        Data::Words(vec![64]),
    );
    answer_multiple(&mut owner, &call, "ATOM_PAIR", call.words.clone());
    assert!(wait_deleted(
        &mut owner,
        call.requestor.id(),
        properties[1].id()
    ));
    send_incremental(
        &mut owner,
        call.requestor,
        properties[1].id(),
        LARGE,
        &[b"part"],
        false,
    );
    assert!(matches!(
        run(&worker, X11SelectionOperation::CancelReceive),
        X11SelectionReply::ReceiveCancelled(true)
    ));
    let report = multiple_report(wait(&mut future));
    assert!(matches!(report.status, X11MultipleStatus::Cancelled));
    assert_eq!(value_bytes(&report.children[0].outcome), b"kept");
    match &report.children[1].outcome {
        X11MultipleChildOutcome::Interrupted {
            kind,
            lower_bound,
            prefix,
        } => {
            assert_eq!((*kind, *lower_bound), (Some((large, 8)), 64));
            assert_eq!(prefix, b"part");
        }
        other => panic!("interrupted child: {other:?}"),
    }
    assert_eq!(report.quarantined, vec![properties[1]]);
    assert!(
        !report.control_acknowledged,
        "acknowledgement waits for a finished read"
    );
    assert!(matches!(
        run(&worker, X11SelectionOperation::CancelReceive),
        X11SelectionReply::ReceiveCancelled(false)
    ));

    let mut timed = worker
        .submit(X11SelectionOperation::ReadMultiple(X11MultipleRequest {
            timeout: SHORT_TIMEOUT,
            ..request(selection, pairs(&[text], &properties[..1]), 0)
        }))
        .unwrap();
    next_multiple(&mut owner);
    let report = multiple_report(wait(&mut timed));
    assert!(matches!(report.status, X11MultipleStatus::TimedOut));
    assert!(matches!(
        report.children[0].outcome,
        X11MultipleChildOutcome::Unanswered
    ));
    assert_eq!(report.quarantined, vec![properties[0]]);

    let crowd = atoms(&worker, "HEX_CLIP_CROWD_P", X11_MULTIPLE_QUARANTINE_LIMIT);
    let mut crowded = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&vec![text; crowd.len()], &crowd),
            0,
        )))
        .unwrap();
    next_multiple(&mut owner);
    run(&worker, X11SelectionOperation::CancelReceive);
    assert_eq!(report_quarantine(wait(&mut crowded)), crowd);
    assert_eq!(
        refusal(&worker, request(selection, pairs(&[text], &crowd[..1]), 0)),
        X11MultiplePreflight::Quarantined { index: 0 }
    );
    let mut reused = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text, text], &properties),
            0,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    owner.notify(call.request, None);
    assert!(
        matches!(
            report_status(wait(&mut reused)),
            X11MultipleStatus::OwnerRefused
        ),
        "the oldest quarantined properties left once the bounded quarantine filled"
    );

    let mut closing = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &atoms(&worker, "HEX_CLIP_CLOSE_P", 1)),
            0,
        )))
        .unwrap();
    next_multiple(&mut owner);
    let closed = match run(&worker, X11SelectionOperation::Close) {
        X11SelectionReply::Closed(report) => report,
        other => panic!("close: {other:?}"),
    };
    assert!(matches!(
        closed.receive,
        Some(hex_toolkit::x11_selection::X11SelectionPendingReceive::Multiple(_))
    ));
    assert!(matches!(
        report_status(wait(&mut closing)),
        X11MultipleStatus::Closed
    ));
}

fn report_quarantine(result: Result<X11SelectionReply, X11SelectionError>) -> Vec<X11Atom> {
    multiple_report(result).quarantined
}

fn report_status(result: Result<X11SelectionReply, X11SelectionError>) -> X11MultipleStatus {
    multiple_report(result).status
}

#[test]
fn multiple_shares_the_receive_slot_while_owner_and_manager_services_continue() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let properties = atoms(&worker, "HEX_CLIP_SHARE_P", 2);
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![X11SelectionLargeTarget {
            target: text,
            property_type: text,
            data: X11SelectionPayload::new(SelectionFormat::Bits8, b"served").unwrap(),
        }])
        .unwrap()
        .with_store_targets(X11SelectionStoreTargets::All)
        .unwrap(),
    );
    assert!(claim(&worker, "CLIPBOARD", offer));

    let mut held = worker
        .try_submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties[..1]),
            0,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    let withdrawn = worker
        .try_submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties[1..]),
            0,
        )))
        .unwrap();
    assert_eq!(withdrawn.cancel(), X11SelectionCancel::Cancelled);
    assert_eq!(held.cancel(), X11SelectionCancel::Running);

    let mut requestor = SelectionPeer::open();
    let notify = requestor
        .convert("CLIPBOARD", TEXT, "HEX_CLIP_SHARE_REPLY")
        .expect("owner service answers while the MULTIPLE waits");
    let reply = notify.property.expect("served");
    assert_eq!(requestor.take(reply).unwrap().2, b"served");
    let time = server_time(&worker);
    match run(
        &worker,
        X11SelectionOperation::Store {
            time_ms: time,
            timeout: NATIVE_WAIT,
            targets: X11SelectionStoreTargets::All,
        },
    ) {
        X11SelectionReply::Stored(report) => {
            assert_eq!(report.outcome, X11SelectionStoreOutcome::ManagerAbsent)
        }
        other => panic!("store: {other:?}"),
    }
    let mut queued_read = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target: text,
            time_ms: 0,
            timeout: NATIVE_WAIT,
        })
        .unwrap();
    // Only the owner's later request order proves the shared slot; this poll is a smoke check.
    let (_, waker) = counting_waker();
    assert!(
        poll_once(&mut queued_read, &waker).is_pending(),
        "a Read waits while the MULTIPLE holds the receive slot"
    );

    owner.notify(call.request, None);
    let completion = wait(&mut held).unwrap();
    assert!(matches!(
        multiple_report(completion.outcome).status,
        X11MultipleStatus::OwnerRefused
    ));
    assert!(matches!(
        poll_once(&mut held, &waker),
        Poll::Ready(Err(X11SelectionCollectError::AlreadyCollected))
    ));
    let next = owner.next_request().expect("queued read follows");
    assert_eq!(
        next.target,
        owner.atom(TEXT).id(),
        "the withdrawn MULTIPLE never reached the owner"
    );
    answer_text(&mut owner, next, b"next");
    match wait(&mut queued_read) {
        Ok(X11SelectionReply::Value(value)) => assert_eq!(value.bytes, b"next"),
        other => panic!("queued read: {other:?}"),
    }
}

#[test]
fn multiple_futures_are_once_owned_and_released_by_drop_while_queued() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let text = worker_atom(&worker, TEXT);
    let properties = atoms(&worker, "HEX_CLIP_DROP_P", 1);
    let (mut held, request_event) = hold_receive(&worker, &mut owner, SELECTION);
    let dropped = worker
        .try_submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties),
            0,
        )))
        .unwrap();
    let dropped_id = dropped.id();
    drop(dropped);
    let mut later = worker
        .try_submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&[text], &properties),
            0,
        )))
        .unwrap();
    assert!(
        later.id() > dropped_id,
        "job identities grow in admission order"
    );
    answer_text(&mut owner, request_event, b"held");
    wait(&mut held).unwrap();
    let call = next_multiple(&mut owner);
    assert_eq!(
        call.words,
        vec![text.id(), properties[0].id()],
        "only the kept MULTIPLE was dispatched"
    );
    owner.notify(call.request, None);
    let completion = wait(&mut later).unwrap();
    assert_eq!(completion.id, later.id());
    assert!(completion.diagnosis.is_clean());
}

#[test]
fn multiple_aggregate_chunk_budget_fails_only_the_child_that_crosses_it() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let selection = worker_atom(&worker, SELECTION);
    let large = worker_atom(&worker, LARGE);
    let children = X11_MULTIPLE_MAX_CHUNKS / AGGREGATE_CHUNKS_PER_CHILD + 1;
    let properties = atoms(&worker, "HEX_CLIP_AGGREGATE_P", children);
    let mut future = worker
        .submit(X11SelectionOperation::ReadMultiple(request(
            selection,
            pairs(&vec![large; children], &properties),
            0,
        )))
        .unwrap();
    let call = next_multiple(&mut owner);
    watch(&mut owner, call.requestor);
    for property in &properties {
        put(
            &mut owner,
            call.requestor,
            property.id(),
            "INCR",
            Data::Words(vec![1]),
        );
    }
    answer_multiple(&mut owner, &call, "ATOM_PAIR", call.words.clone());
    for property in &properties {
        assert!(wait_deleted(&mut owner, call.requestor.id(), property.id()));
    }
    let chunk = vec![&b"c"[..]; AGGREGATE_CHUNKS_PER_CHILD];
    let last = children - 1;
    for property in &properties[..last] {
        send_incremental(
            &mut owner,
            call.requestor,
            property.id(),
            LARGE,
            &chunk,
            true,
        );
    }
    let left = X11_MULTIPLE_MAX_CHUNKS - last * AGGREGATE_CHUNKS_PER_CHILD;
    send_incremental(
        &mut owner,
        call.requestor,
        properties[last].id(),
        LARGE,
        &vec![&b"c"[..]; left + 1],
        false,
    );
    let report = multiple_report(wait(&mut future));
    assert!(matches!(report.status, X11MultipleStatus::Completed));
    for child in &report.children[..last] {
        assert_eq!(
            value_bytes(&child.outcome).len(),
            AGGREGATE_CHUNKS_PER_CHILD
        );
    }
    match &report.children[last].outcome {
        X11MultipleChildOutcome::Failed { error, prefix } => {
            assert!(matches!(
                error,
                X11SelectionError::Limit("MULTIPLE INCR chunks")
            ));
            assert_eq!(
                prefix.len(),
                left,
                "the aggregate budget, not the child cap, ended it"
            );
        }
        other => panic!("aggregate overflow: {other:?}"),
    }
    assert!(report.children[last].chunks <= X11_MULTIPLE_CHILD_MAX_CHUNKS);
    assert_eq!(report.quarantined, vec![properties[last]]);
}
