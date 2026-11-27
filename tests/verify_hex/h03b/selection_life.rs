//! Module: hex_toolkit.tests.verify_hex.h03b.selection_life
//! Purpose: Prove X11 selection session lifecycles: stale and interrupted reads, worker drop,
//! ownership loss during INCR sends, typed large offers, mixed MULTIPLE and store outcomes.
//! Created: 2026-11-25
//! Architecture: The selection worker owns its own Xvfb connection and window, as the toolkit
//! uses it. Raw peer connections created by each test play owners, requestors and the
//! clipboard manager; every wait is bounded and only test-created selections are touched.

use crate::hex_h03b_support::{
    NATIVE_WAIT, SelectionPeer, atom_name, connect, eventually, peer, wait, wait_within, window,
    words,
};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::x11::{
    X11Atom, X11EventKind, X11EventMask, X11PropertyData, X11PropertyState, X11SelectionNotifyEvent,
};
use hex_toolkit::x11_selection::{
    X11SelectionError, X11SelectionFuture, X11SelectionLargeTarget, X11SelectionNotice,
    X11SelectionOffer, X11SelectionOperation, X11SelectionPayload, X11SelectionReply,
    X11SelectionSession, X11SelectionStoreOutcome, X11SelectionStoreTargets, X11SelectionWorker,
};
use std::sync::Arc;
use std::time::Duration;

const SELECTION: &str = "HEX_H03B_SELECTION";
const OTHER_SELECTION: &str = "HEX_H03B_OTHER_SELECTION";
const TEXT: &str = "UTF8_STRING";
const WORDS_TARGET: &str = "HEX_H03B_WORDS";
const SHORTS_TARGET: &str = "HEX_H03B_SHORTS";
const SMALL_TARGET: &str = "HEX_H03B_SMALL";
const UNOFFERED: &str = "HEX_H03B_UNOFFERED";
const REPLY: &str = "HEX_H03B_REPLY";
const LARGE_BYTES: usize = 40_000;
const SHORT: Duration = Duration::from_millis(300);
const PENDING_CHECK: Duration = Duration::from_millis(250);
const INTEGER_TYPE: u32 = 19;

fn session_worker() -> X11SelectionWorker {
    X11SelectionWorker::with_factory(|| {
        let mut connection = connect();
        let window = window(&mut connection, X11EventMask::DEFAULT);
        X11SelectionSession::new(connection, window)
    })
    .unwrap()
}

fn run(worker: &X11SelectionWorker, operation: X11SelectionOperation) -> X11SelectionReply {
    let mut future = worker.submit(operation).unwrap();
    wait(&mut future).expect("selection job succeeds")
}

fn worker_atom(worker: &X11SelectionWorker, name: &str) -> X11Atom {
    match run(worker, X11SelectionOperation::InternAtom(atom_name(name))) {
        X11SelectionReply::Atom(atom) => atom,
        other => panic!("unexpected {other:?}"),
    }
}

fn server_time(worker: &X11SelectionWorker) -> u32 {
    match run(worker, X11SelectionOperation::ServerTime) {
        X11SelectionReply::ServerTime(time) => time,
        other => panic!("unexpected {other:?}"),
    }
}

fn payload_target(
    worker: &X11SelectionWorker,
    name: &str,
    format: SelectionFormat,
    bytes: &[u8],
) -> X11SelectionLargeTarget {
    let target = worker_atom(worker, name);
    X11SelectionLargeTarget {
        target,
        property_type: target,
        data: X11SelectionPayload::new(format, bytes).unwrap(),
    }
}

fn claim(worker: &X11SelectionWorker, selection: &str, offer: Arc<X11SelectionOffer>) -> bool {
    let selection = worker_atom(worker, selection);
    let time_ms = server_time(worker);
    match run(
        worker,
        X11SelectionOperation::Claim {
            selection,
            offer,
            time_ms,
        },
    ) {
        X11SelectionReply::Claimed(report) => report.confirmed,
        other => panic!("unexpected {other:?}"),
    }
}

fn read(
    worker: &X11SelectionWorker,
    target: &str,
    time_ms: u32,
    timeout: Duration,
) -> X11SelectionFuture {
    let selection = worker_atom(worker, SELECTION);
    let target = worker_atom(worker, target);
    worker
        .submit(X11SelectionOperation::Read {
            selection,
            target,
            time_ms,
            timeout,
        })
        .unwrap()
}

fn value(result: Result<X11SelectionReply, X11SelectionError>) -> Vec<u8> {
    match result {
        Ok(X11SelectionReply::Value(value)) => value.bytes,
        other => panic!("not a value: {other:?}"),
    }
}

fn pattern(length: usize, modulus: usize) -> Vec<u8> {
    (0..length).map(|index| (index % modulus) as u8).collect()
}

/// Receives one INCR transfer at the peer: (marker words, chunks with type/format).
fn receive_incremental(
    requestor: &mut SelectionPeer,
    property: u32,
) -> (Vec<u32>, Vec<(u32, u8, Vec<u8>)>) {
    let (_, format, marker) = requestor.take(property).expect("INCR marker");
    assert_eq!(format, 32);
    let mut chunks = Vec::new();
    loop {
        let own = requestor.window.id();
        let mut errors = Vec::new();
        crate::hex_h03b_support::next_event(&mut requestor.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::PropertyChanged { window, atom, state: X11PropertyState::NewValue, .. }
                if window == own && atom == property)
        })
        .expect("next chunk");
        let chunk = requestor.take(property).expect("chunk");
        let done = chunk.2.is_empty();
        chunks.push(chunk);
        if done {
            return (words(&marker), chunks);
        }
    }
}

#[test]
fn stale_notifications_and_interrupted_transfers_never_complete_newer_reads() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let text_type = owner.atom(TEXT).id();
    let first_time = server_time(&worker);

    let mut stale = read(&worker, TEXT, first_time, SHORT);
    let stale_request = owner.next_request().expect("first request");
    assert_eq!(stale_request.time_ms, first_time);
    assert!(matches!(wait(&mut stale), Err(X11SelectionError::TimedOut)));

    let second_time = first_time + 1;
    let mut fresh = read(&worker, TEXT, second_time, NATIVE_WAIT);
    let request = owner.next_request().expect("second request");
    assert_eq!(request.time_ms, second_time);
    owner.answer(stale_request, text_type, b"stale");
    let wrong_target = X11SelectionNotifyEvent {
        target: owner.atom(UNOFFERED).id(),
        ..X11SelectionNotifyEvent {
            time_ms: request.time_ms,
            requestor_window: request.requestor_window,
            selection: request.selection,
            target: request.target,
            property: request.property,
        }
    };
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    owner
        .connection
        .send_selection_notify(requestor, wrong_target)
        .unwrap();
    owner.connection.synchronize().unwrap();
    assert!(
        wait_within(&mut fresh, PENDING_CHECK).is_none(),
        "a notification for another time or target is not this read's ticket"
    );
    owner.answer(request, text_type, b"fresh");
    assert_eq!(value(wait(&mut fresh)), b"fresh");

    let mut interrupted = read(&worker, TEXT, 0, SHORT);
    let request = owner.next_request().expect("incremental request");
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    owner
        .connection
        .set_peer_event_mask(requestor, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    let incr = owner.atom("INCR").id();
    let property = owner
        .connection
        .observed_atom(request.property.unwrap())
        .unwrap();
    let incr_atom = owner.connection.observed_atom(incr).unwrap();
    owner
        .connection
        .change_peer_property(
            requestor,
            property,
            incr_atom,
            &X11PropertyData::from_words(vec![64]).unwrap(),
        )
        .unwrap();
    owner.notify(request, request.property);
    assert!(matches!(
        wait(&mut interrupted),
        Err(X11SelectionError::TimedOut)
    ));
    let mut after = read(&worker, TEXT, 0, NATIVE_WAIT);
    let request = owner.next_request().expect("request after interruption");
    owner.answer(request, text_type, b"after");
    assert_eq!(
        value(wait(&mut after)),
        b"after",
        "an abandoned INCR read leaves no partial state behind"
    );
}

#[test]
fn dropping_the_worker_mid_read_closes_futures_notices_and_native_ownership() {
    let worker = session_worker();
    let notices = worker.notices();
    let selection = worker_atom(&worker, OTHER_SELECTION);
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![payload_target(
            &worker,
            TEXT,
            SelectionFormat::Bits8,
            b"held",
        )])
        .unwrap(),
    );
    assert!(claim(&worker, OTHER_SELECTION, Arc::clone(&offer)));
    let mut observer = connect();
    let observed = crate::hex_h03b_support::atom(&mut observer, OTHER_SELECTION);
    assert!(
        observer
            .get_selection_owner(observed)
            .unwrap()
            .window
            .is_some()
    );
    match wait(&mut worker.submit(X11SelectionOperation::AtomNameId(0)).unwrap()) {
        Err(X11SelectionError::Native(_)) => {}
        other => panic!("atom zero resolved: {other:?}"),
    }
    match run(&worker, X11SelectionOperation::AtomName(selection)) {
        X11SelectionReply::AtomName(name) => {
            assert_eq!(name.as_bytes(), OTHER_SELECTION.as_bytes())
        }
        other => panic!("unexpected {other:?}"),
    }

    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let clone = worker.clone();
    let mut pending = read(&worker, TEXT, 0, NATIVE_WAIT);
    owner.next_request().expect("read reached the owner");
    let mut queued = read(&worker, TEXT, 0, NATIVE_WAIT);
    drop(worker);
    assert!(
        wait_within(&mut pending, PENDING_CHECK).is_none(),
        "a remaining handle keeps the worker running"
    );
    drop(clone);
    assert!(matches!(wait(&mut pending), Err(X11SelectionError::Closed)));
    assert!(matches!(wait(&mut queued), Err(X11SelectionError::Closed)));
    assert!(
        wait(&mut Box::pin(notices.next())).is_none(),
        "the notice stream ends"
    );
    assert!(
        eventually(|| observer
            .get_selection_owner(observed)
            .unwrap()
            .window
            .is_none()),
        "closing the session connection releases its selections"
    );
    assert_eq!(
        Arc::strong_count(&offer),
        1,
        "the worker released its offer reference"
    );
}

#[test]
fn ownership_loss_keeps_running_sends_and_requestor_destruction_retires_them() {
    let worker = session_worker();
    let notices = worker.notices();
    let large = pattern(LARGE_BYTES, 241);
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![payload_target(
            &worker,
            TEXT,
            SelectionFormat::Bits8,
            &large,
        )])
        .unwrap(),
    );
    assert!(claim(&worker, SELECTION, Arc::clone(&offer)));
    let mut requestor = SelectionPeer::open();
    let reply = requestor.atom(REPLY).id();
    let notify = requestor.convert(SELECTION, TEXT, REPLY).expect("notify");
    assert_eq!(notify.property, Some(reply));
    assert_eq!(
        requestor
            .convert(SELECTION, TEXT, REPLY)
            .expect("second notify")
            .property,
        None,
        "a second conversion into a property with an active send is refused"
    );

    let mut thief = SelectionPeer::open();
    thief.own(SELECTION);
    match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Cleared { offer: kept, .. }) => {
            assert!(Arc::ptr_eq(&kept, &offer));
        }
        other => panic!("unexpected notice {other:?}"),
    }
    let (marker, chunks) = receive_incremental(&mut requestor, reply);
    assert_eq!(marker, vec![LARGE_BYTES as u32]);
    let text_type = requestor.atom(TEXT).id();
    assert!(
        chunks
            .iter()
            .all(|(kind, format, _)| (*kind, *format) == (text_type, 8))
    );
    let received: Vec<u8> = chunks.into_iter().flat_map(|(_, _, bytes)| bytes).collect();
    assert_eq!(
        received, large,
        "ownership loss does not cancel an accepted send"
    );

    assert!(claim(&worker, SELECTION, Arc::clone(&offer)));
    let mut doomed = SelectionPeer::open();
    let doomed_reply = doomed.atom(REPLY).id();
    doomed.convert(SELECTION, TEXT, REPLY).expect("notify");
    let (_, _, marker) = doomed.take(doomed_reply).expect("marker");
    assert_eq!(words(&marker), vec![LARGE_BYTES as u32]);
    doomed.connection.destroy_window(doomed.window).unwrap();
    doomed.connection.synchronize().unwrap();
    drop(doomed);
    let mut next = SelectionPeer::open();
    let next_reply = next.atom(REPLY).id();
    next.convert(SELECTION, "TARGETS", REPLY)
        .expect("TARGETS after a retired send");
    let (_, _, targets) = next.take(next_reply).expect("targets");
    assert_eq!(
        words(&targets).len(),
        4,
        "the session keeps serving after the requestor died"
    );
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Owns(worker_atom(&worker, SELECTION))
        ),
        X11SelectionReply::Owns(true)
    ));
}

#[test]
fn typed_large_offers_send_aligned_chunks_and_typed_terminators() {
    let worker = session_worker();
    assert!(matches!(
        X11SelectionPayload::new(SelectionFormat::Bits16, &[1, 2, 3]),
        Err(X11SelectionError::Invalid(_))
    ));
    assert!(matches!(
        X11SelectionPayload::new(SelectionFormat::Bits32, &[1, 2, 3, 4, 5, 6]),
        Err(X11SelectionError::Invalid(_))
    ));
    assert_eq!(
        X11SelectionPayload::new(SelectionFormat::Bits32, &[])
            .unwrap()
            .bytes(),
        &[] as &[u8]
    );
    let words32: Vec<u8> = (0..LARGE_BYTES as u32 / 4)
        .flat_map(|value| (value * 7).to_le_bytes())
        .collect();
    let shorts: Vec<u8> = (0..LARGE_BYTES as u16 / 2)
        .flat_map(|value| (value ^ 0x5a5a).to_le_bytes())
        .collect();
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![
            payload_target(&worker, WORDS_TARGET, SelectionFormat::Bits32, &words32),
            payload_target(&worker, SHORTS_TARGET, SelectionFormat::Bits16, &shorts),
            payload_target(&worker, SMALL_TARGET, SelectionFormat::Bits32, &[]),
        ])
        .unwrap(),
    );
    assert!(claim(&worker, SELECTION, Arc::clone(&offer)));
    assert!(
        claim(&worker, OTHER_SELECTION, Arc::clone(&offer)),
        "one offer serves two selections"
    );
    let mut requestor = SelectionPeer::open();
    let reply = requestor.atom(REPLY).id();
    for (selection, target, format, expected) in [
        (SELECTION, WORDS_TARGET, 32u8, &words32),
        (OTHER_SELECTION, SHORTS_TARGET, 16u8, &shorts),
    ] {
        let target_type = requestor.atom(target).id();
        requestor.convert(selection, target, REPLY).expect("notify");
        let (marker, chunks) = receive_incremental(&mut requestor, reply);
        assert_eq!(
            marker,
            vec![LARGE_BYTES as u32],
            "{target} marker counts bytes"
        );
        let (terminator, data) = chunks.split_last().unwrap();
        assert_eq!(
            (terminator.0, terminator.1, terminator.2.len()),
            (target_type, format, 0),
            "{target} terminator keeps the actual type"
        );
        assert!(data.len() >= 2, "{target} needed several chunks");
        for (kind, chunk_format, bytes) in data {
            assert_eq!((*kind, *chunk_format), (target_type, format));
            assert_eq!(
                bytes.len() % usize::from(format / 8),
                0,
                "{target} chunk alignment"
            );
        }
        let received: Vec<u8> = data
            .iter()
            .flat_map(|(_, _, bytes)| bytes.clone())
            .collect();
        assert_eq!(&received, expected);
    }
    requestor
        .convert(SELECTION, SMALL_TARGET, REPLY)
        .expect("notify");
    let (kind, format, bytes) = requestor.take(reply).expect("empty direct value");
    assert_eq!(
        (kind, format, bytes.len()),
        (requestor.atom(SMALL_TARGET).id(), 32, 0)
    );
    let other = worker_atom(&worker, OTHER_SELECTION);
    assert!(matches!(
        run(&worker, X11SelectionOperation::ReleaseOwned(other)),
        X11SelectionReply::ReleasedOwned(true)
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::ReleaseOwned(other)),
        X11SelectionReply::ReleasedOwned(false)
    ));
    assert_eq!(
        requestor
            .convert(OTHER_SELECTION, SMALL_TARGET, REPLY)
            .expect("notify")
            .property,
        None,
        "a released selection has no owner to answer"
    );
    assert!(
        requestor
            .convert(SELECTION, SMALL_TARGET, REPLY)
            .expect("notify")
            .property
            .is_some()
    );
    assert!(
        claim(&worker, OTHER_SELECTION, offer),
        "a released offer can be claimed again"
    );
}

#[test]
fn multiple_mixes_direct_incremental_and_refused_children_until_release() {
    let worker = session_worker();
    let large = pattern(LARGE_BYTES, 251);
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![
            payload_target(&worker, SMALL_TARGET, SelectionFormat::Bits8, b"small"),
            payload_target(&worker, TEXT, SelectionFormat::Bits8, &large),
        ])
        .unwrap(),
    );
    assert!(claim(&worker, SELECTION, offer));
    let mut requestor = SelectionPeer::open();
    let control = requestor.atom("HEX_H03B_CONTROL");
    let names = [
        "HEX_H03B_P1",
        "HEX_H03B_P2",
        "HEX_H03B_P3",
        "HEX_H03B_P4",
        "HEX_H03B_P5",
    ];
    let properties: Vec<u32> = names.iter().map(|name| requestor.atom(name).id()).collect();
    let small = requestor.atom(SMALL_TARGET).id();
    let text = requestor.atom(TEXT).id();
    let unoffered = requestor.atom(UNOFFERED).id();
    let pairs = vec![
        small,
        properties[0],
        text,
        properties[1],
        unoffered,
        properties[2],
        text,
        properties[1],
        small,
        control.id(),
        requestor.atom("TIMESTAMP").id(),
        properties[4],
    ];
    let pair_type = requestor.atom("ATOM_PAIR");
    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            pair_type,
            &X11PropertyData::from_words(pairs.clone()).unwrap(),
        )
        .unwrap();
    let notify = requestor
        .convert(SELECTION, "MULTIPLE", "HEX_H03B_CONTROL")
        .expect("notify");
    assert_eq!(notify.property, Some(control.id()));
    let (_, _, written) = requestor.take(control.id()).expect("control list");
    let mut expected = pairs.clone();
    expected[5] = 0;
    expected[7] = 0;
    expected[9] = 0;
    assert_eq!(
        words(&written),
        expected,
        "unoffered, duplicate active-send and control-alias pairs are refused in place"
    );
    assert_eq!(requestor.take(properties[0]).unwrap().2, b"small");
    assert_eq!(requestor.take(properties[4]).unwrap().0, INTEGER_TYPE);
    assert!(requestor.take(properties[2]).is_none());
    let (marker, chunks) = receive_incremental(&mut requestor, properties[1]);
    assert_eq!(marker, vec![LARGE_BYTES as u32]);
    let received: Vec<u8> = chunks.into_iter().flat_map(|(_, _, bytes)| bytes).collect();
    assert_eq!(
        received, large,
        "an incremental child completes after the MULTIPLE notify"
    );

    let legacy = requestor.atom("ATOM");
    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            legacy,
            &X11PropertyData::from_words(vec![small, properties[3]]).unwrap(),
        )
        .unwrap();
    assert_eq!(
        requestor
            .convert(SELECTION, "MULTIPLE", "HEX_H03B_CONTROL")
            .expect("notify")
            .property,
        Some(control.id()),
        "a legacy ATOM control list is accepted"
    );
    assert_eq!(requestor.take(properties[3]).unwrap().2, b"small");
    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            pair_type,
            &X11PropertyData::from_words(vec![small, properties[3], small]).unwrap(),
        )
        .unwrap();
    assert_eq!(
        requestor
            .convert(SELECTION, "MULTIPLE", "HEX_H03B_CONTROL")
            .expect("notify")
            .property,
        None,
        "an odd word count is not a pair list"
    );
    let selection = worker_atom(&worker, SELECTION);
    run(&worker, X11SelectionOperation::ReleaseOwned(selection));
    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            pair_type,
            &X11PropertyData::from_words(vec![small, properties[3]]).unwrap(),
        )
        .unwrap();
    assert_eq!(
        requestor
            .convert(SELECTION, "MULTIPLE", "HEX_H03B_CONTROL")
            .expect("notify")
            .property,
        None
    );
    let own = peer(&requestor.connection, requestor.window);
    let untouched = requestor
        .connection
        .get_property(own, control, None, 0, 16, false)
        .unwrap();
    assert_eq!(
        words(untouched.data.unwrap().encoded()),
        vec![small, properties[3]],
        "a refused MULTIPLE leaves the control list unchanged"
    );
}

#[test]
fn clipboard_store_outcomes_follow_owner_and_manager_changes() {
    let worker = session_worker();
    let notices = worker.notices();
    let target = worker_atom(&worker, TEXT);
    let clipboard = worker_atom(&worker, "CLIPBOARD");
    let storable = || {
        Arc::new(
            X11SelectionOffer::new_large(vec![payload_target(
                &worker,
                TEXT,
                SelectionFormat::Bits8,
                b"keep me",
            )])
            .unwrap()
            .with_store_targets(X11SelectionStoreTargets::Selected(vec![target]))
            .unwrap(),
        )
    };
    let store = |time_ms, timeout| {
        worker
            .submit(X11SelectionOperation::Store {
                time_ms,
                timeout,
                targets: X11SelectionStoreTargets::All,
            })
            .unwrap()
    };
    let outcome = |result: Result<X11SelectionReply, X11SelectionError>| match result {
        Ok(X11SelectionReply::Stored(report)) => report.outcome,
        other => panic!("not a store report: {other:?}"),
    };
    assert!(claim(&worker, "CLIPBOARD", storable()));
    let mut manager = SelectionPeer::open();
    manager.own("CLIPBOARD_MANAGER");

    let mut first = store(11, NATIVE_WAIT);
    let request = manager.next_request().expect("first SAVE_TARGETS");
    assert_eq!(request.time_ms, 11);
    let parameter = request.property.unwrap();
    let requestor = manager
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    let parameter_atom = manager.connection.observed_atom(parameter).unwrap();
    let absent = manager
        .connection
        .get_property(requestor, parameter_atom, None, 0, 16, false)
        .unwrap();
    assert!(
        absent.property_type.is_none(),
        "All leaves the parameter property absent"
    );
    let mut queued = store(12, NATIVE_WAIT);
    assert!(
        wait_within(&mut queued, PENDING_CHECK).is_none(),
        "a second store waits for the first"
    );
    let mut late = request;
    late.time_ms = 99;
    manager.notify(late, Some(parameter));
    assert!(
        wait_within(&mut first, PENDING_CHECK).is_none(),
        "another time is not this store"
    );
    manager.notify(request, Some(parameter));
    assert_eq!(
        outcome(wait(&mut first)),
        X11SelectionStoreOutcome::Acknowledged
    );

    let second = manager.next_request().expect("queued SAVE_TARGETS");
    assert_eq!(second.time_ms, 12);
    let mut successor = SelectionPeer::open();
    successor.own("CLIPBOARD_MANAGER");
    assert_eq!(
        outcome(wait(&mut queued)),
        X11SelectionStoreOutcome::ManagerChanged,
        "a manager change during a pending store is reported"
    );

    let mut pending = store(13, NATIVE_WAIT);
    successor.next_request().expect("third SAVE_TARGETS");
    let mut released = worker
        .submit(X11SelectionOperation::ReleaseOwned(clipboard))
        .unwrap();
    assert_eq!(
        outcome(wait(&mut pending)),
        X11SelectionStoreOutcome::OwnerChanged,
        "releasing CLIPBOARD settles the pending store"
    );
    assert!(matches!(
        wait(&mut released),
        Ok(X11SelectionReply::ReleasedOwned(true))
    ));
    assert!(matches!(
        wait(&mut store(14, SHORT)),
        Err(X11SelectionError::Invalid(_))
    ));

    assert!(claim(&worker, "CLIPBOARD", storable()));
    let mut thief = SelectionPeer::open();
    thief.own("CLIPBOARD");
    assert!(matches!(
        wait(&mut Box::pin(notices.next())),
        Some(X11SelectionNotice::Cleared { selection, .. }) if selection == clipboard
    ));
    assert!(
        matches!(
            wait(&mut store(15, SHORT)),
            Err(X11SelectionError::Invalid(_))
        ),
        "a lost CLIPBOARD cannot be handed over"
    );
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::SetStoreTargets {
                selection: clipboard,
                targets: Some(X11SelectionStoreTargets::All),
            }
        ),
        X11SelectionReply::StoreTargetsSet(false)
    ));
    drop(worker);
}

#[test]
fn deferred_requests_survive_requestor_loss_and_release_without_stopping_service() {
    let worker = session_worker();
    let notices = worker.notices();
    let target = worker_atom(&worker, WORDS_TARGET);
    let offer = Arc::new(X11SelectionOffer::new_deferred(vec![target]).unwrap());
    assert!(claim(&worker, SELECTION, Arc::clone(&offer)));
    let mut doomed = SelectionPeer::open();
    let selection = doomed.atom(SELECTION);
    let wanted = doomed.atom(WORDS_TARGET);
    let property = doomed.atom(REPLY);
    doomed
        .connection
        .convert_selection(doomed.window, selection, wanted, Some(property), 0)
        .unwrap();
    doomed.connection.synchronize().unwrap();
    let request = match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => request,
        other => panic!("unexpected notice {other:?}"),
    };
    assert!(Arc::ptr_eq(&request.offer, &offer));
    drop(doomed);
    let answer = |serial| {
        run(
            &worker,
            X11SelectionOperation::Answer {
                serial,
                values: vec![X11SelectionLargeTarget {
                    target,
                    property_type: target,
                    data: X11SelectionPayload::new(SelectionFormat::Bits32, &[1, 0, 0, 0]).unwrap(),
                }],
            },
        )
    };
    assert!(
        matches!(answer(request.serial), X11SelectionReply::Answered(true)),
        "an answer for a vanished requestor only fails its own reply"
    );
    assert!(matches!(
        answer(request.serial),
        X11SelectionReply::Answered(false)
    ));

    let converting = std::thread::spawn(|| {
        let mut requestor = SelectionPeer::open();
        let reply = requestor.atom(REPLY).id();
        let notify = requestor
            .convert(SELECTION, WORDS_TARGET, REPLY)
            .expect("notify");
        (notify.property, requestor.take(reply))
    });
    let second = match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => request,
        other => panic!("unexpected notice {other:?}"),
    };
    assert!(second.serial > request.serial, "serials are never reused");
    let selection_atom = worker_atom(&worker, SELECTION);
    assert!(matches!(
        run(&worker, X11SelectionOperation::ReleaseOwned(selection_atom)),
        X11SelectionReply::ReleasedOwned(true)
    ));
    assert!(
        matches!(answer(second.serial), X11SelectionReply::Answered(true)),
        "a request received while owned is still answered after release"
    );
    let (property, value) = converting.join().unwrap();
    assert!(property.is_some());
    let (kind, format, bytes) = value.expect("answered value");
    assert_eq!((format, words(&bytes)), (32, vec![1]));
    assert_eq!(kind, target.id());
    assert!(matches!(
        run(&worker, X11SelectionOperation::Owns(selection_atom)),
        X11SelectionReply::Owns(false)
    ));
}

#[test]
fn published_notices_outlive_the_worker_and_then_end() {
    let worker = session_worker();
    let notices = worker.notices();
    let second_consumer = notices.clone();
    let offer = Arc::new(
        X11SelectionOffer::new_large(vec![payload_target(
            &worker,
            TEXT,
            SelectionFormat::Bits8,
            b"x",
        )])
        .unwrap(),
    );
    assert!(claim(&worker, SELECTION, Arc::clone(&offer)));
    assert!(claim(&worker, OTHER_SELECTION, Arc::clone(&offer)));
    let mut thief = SelectionPeer::open();
    thief.own(SELECTION);
    thief.own(OTHER_SELECTION);
    let first = wait(&mut Box::pin(notices.next()));
    assert!(matches!(first, Some(X11SelectionNotice::Cleared { .. })));
    // ServerTime waits for a PropertyNotify that the server sends after both SelectionClear
    // events (the thief synchronized first), so the worker has handled both losses here.
    server_time(&worker);
    assert_eq!(
        Arc::strong_count(&offer),
        3,
        "the worker holds no owned reference once both selections were lost"
    );
    drop(worker);
    let second = wait(&mut Box::pin(second_consumer.next()));
    assert!(
        matches!(second, Some(X11SelectionNotice::Cleared { offer: ref kept, .. }) if Arc::ptr_eq(kept, &offer)),
        "a notice published before shutdown is still delivered: {second:?}"
    );
    drop(second);
    drop(first);
    assert!(
        wait(&mut Box::pin(notices.next())).is_none(),
        "then the stream ends"
    );
    assert!(wait(&mut Box::pin(second_consumer.next())).is_none());
    assert_eq!(Arc::strong_count(&offer), 1);
}
