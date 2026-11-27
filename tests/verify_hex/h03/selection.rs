//! Module: hex_toolkit.tests.verify_hex.h03.selection
//! Purpose: Prove the X11 selection session and worker as owner, requestor, INCR sender,
//! MULTIPLE server and clipboard-manager client against real Xvfb peers.
//! Created: 2026-11-18
//! Architecture: The session runs on its own worker thread and connection, exactly as the
//! toolkit uses it. The other side of every transfer is a raw X11Connection driven by the test
//! with bounded event waits, so each ICCCM step (notify, property, deletion) is observed.
//! Claims use the server's own time, read through the ServerTime job.

use crate::hex_h03_support::{
    NATIVE_WAIT, atom, atom_name, connect, next_event, peer, wait, window,
};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::x11::{
    X11Atom, X11Connection, X11EventKind, X11EventMask, X11PropertyData, X11PropertyState,
    X11SelectionNotifyEvent, X11SelectionRequestEvent, X11Window,
};
use hex_toolkit::x11_selection::{
    X11SelectionError, X11SelectionLargeTarget, X11SelectionNotice, X11SelectionOffer,
    X11SelectionOperation, X11SelectionPayload, X11SelectionReply, X11SelectionSession,
    X11SelectionStoreOutcome, X11SelectionStoreTargets, X11SelectionWorker,
};
use std::sync::Arc;
use std::time::Duration;

const SELECTION: &str = "HEX_H03_SELECTION";
const TEXT_TARGET: &str = "UTF8_STRING";
const OTHER_TARGET: &str = "HEX_H03_OTHER_TARGET";
const UNOFFERED: &str = "HEX_H03_UNOFFERED";
const REPLY: &str = "HEX_H03_REPLY";
const PAYLOAD: &[u8] = b"hello selection";
const CHUNK: usize = 16_384;
const LARGE_BYTES: usize = 40_000;
const SHORT_TIMEOUT: Duration = Duration::from_millis(300);
const ATOM_TYPE: u32 = 4;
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

fn text_offer(worker: &X11SelectionWorker, bytes: &[u8]) -> X11SelectionOffer {
    let target = worker_atom(worker, TEXT_TARGET);
    X11SelectionOffer::new_large(vec![X11SelectionLargeTarget {
        target,
        property_type: target,
        data: X11SelectionPayload::new(SelectionFormat::Bits8, bytes).unwrap(),
    }])
    .unwrap()
}

fn claim(worker: &X11SelectionWorker, selection: &str, offer: X11SelectionOffer) -> bool {
    let selection = worker_atom(worker, selection);
    let time_ms = server_time(worker);
    match run(
        worker,
        X11SelectionOperation::Claim {
            selection,
            offer: Arc::new(offer),
            time_ms,
        },
    ) {
        X11SelectionReply::Claimed(report) => report.confirmed,
        other => panic!("unexpected {other:?}"),
    }
}

/// A raw client playing the other side of a transfer.
struct Peer {
    connection: X11Connection,
    window: X11Window,
}

impl Peer {
    fn open() -> Self {
        let mut connection = connect();
        let window = window(&mut connection, X11EventMask::PROPERTY_CHANGED);
        Self { connection, window }
    }

    fn atom(&mut self, name: &str) -> X11Atom {
        atom(&mut self.connection, name)
    }

    fn convert(
        &mut self,
        selection: &str,
        target: &str,
        property: &str,
    ) -> X11SelectionNotifyEvent {
        let selection = self.atom(selection);
        let target = self.atom(target);
        let property = self.atom(property);
        self.connection
            .convert_selection(self.window, selection, target, Some(property), 0)
            .unwrap();
        let mut errors = Vec::new();
        let event = next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::SelectionNotified(_))
        })
        .expect("SelectionNotify");
        assert!(errors.is_empty(), "{errors:?}");
        match event.kind {
            X11EventKind::SelectionNotified(notify) => notify,
            _ => unreachable!(),
        }
    }

    /// Reads and deletes this window's property: (type, format, bytes).
    fn take(&mut self, property: u32) -> Option<(u32, u8, Vec<u8>)> {
        let own = peer(&self.connection, self.window);
        let property = self.connection.observed_atom(property).unwrap();
        let reply = self
            .connection
            .get_property(own, property, None, 0, 4096, true)
            .unwrap();
        let kind = reply.property_type?;
        Some((
            kind.id(),
            reply.format,
            reply.data.unwrap().encoded().to_vec(),
        ))
    }

    fn words(bytes: &[u8]) -> Vec<u32> {
        bytes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
            .collect()
    }

    fn next_request(&mut self) -> X11SelectionRequestEvent {
        let mut errors = Vec::new();
        let event = next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::SelectionRequested(_))
        })
        .expect("SelectionRequest");
        match event.kind {
            X11EventKind::SelectionRequested(request) => request,
            _ => unreachable!(),
        }
    }

    fn reply(&mut self, request: X11SelectionRequestEvent, property: Option<u32>) {
        let requestor = self
            .connection
            .peer_window(request.requestor_window)
            .unwrap();
        self.connection
            .send_selection_notify(
                requestor,
                X11SelectionNotifyEvent {
                    time_ms: request.time_ms,
                    requestor_window: request.requestor_window,
                    selection: request.selection,
                    target: request.target,
                    property,
                },
            )
            .unwrap();
        self.connection.synchronize().unwrap();
    }

    fn write_reply(
        &mut self,
        request: X11SelectionRequestEvent,
        type_id: u32,
        data: &X11PropertyData,
    ) {
        let requestor = self
            .connection
            .peer_window(request.requestor_window)
            .unwrap();
        let property = self
            .connection
            .observed_atom(request.property.unwrap())
            .unwrap();
        let kind = self.connection.observed_atom(type_id).unwrap();
        self.connection
            .change_peer_property(requestor, property, kind, data)
            .unwrap();
    }

    fn wait_deleted(&mut self, window: u32, property: u32) {
        let mut errors = Vec::new();
        next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::PropertyChanged { window: changed, atom, state: X11PropertyState::Deleted, .. }
                if changed == window && atom == property)
        })
        .expect("requestor deleted the property");
    }

    fn wait_new_value(&mut self, property: u32) {
        let own = self.window.id();
        let mut errors = Vec::new();
        next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::PropertyChanged { window, atom, state: X11PropertyState::NewValue, .. }
                if window == own && atom == property)
        })
        .expect("owner wrote the next chunk");
    }
}

fn read_value(
    worker: &X11SelectionWorker,
    selection: &str,
    target: &str,
    timeout: Duration,
) -> hex_toolkit::x11_selection::X11SelectionFuture {
    let selection = worker_atom(worker, selection);
    let target = worker_atom(worker, target);
    worker
        .submit(X11SelectionOperation::Read {
            selection,
            target,
            time_ms: 0,
            timeout,
        })
        .unwrap()
}

#[test]
fn owner_service_answers_targets_timestamp_direct_data_and_refusals() {
    let worker = session_worker();
    let target = worker_atom(&worker, TEXT_TARGET);
    assert!(matches!(
        X11SelectionPayload::new(SelectionFormat::Bits32, &[1, 2, 3]),
        Err(X11SelectionError::Invalid(_))
    ));
    let words = X11SelectionPayload::new(SelectionFormat::Bits16, &[1, 0, 2, 0]).unwrap();
    assert_eq!(
        (words.format(), words.bytes()),
        (SelectionFormat::Bits16, &[1, 0, 2, 0][..])
    );
    let duplicate = X11SelectionOffer::new_large(vec![
        X11SelectionLargeTarget {
            target,
            property_type: target,
            data: X11SelectionPayload::new(SelectionFormat::Bits8, b"a").unwrap(),
        },
        X11SelectionLargeTarget {
            target,
            property_type: target,
            data: X11SelectionPayload::new(SelectionFormat::Bits8, b"b").unwrap(),
        },
    ]);
    assert!(matches!(duplicate, Err(X11SelectionError::Invalid(_))));
    let other = worker_atom(&worker, OTHER_TARGET);
    assert!(matches!(
        text_offer(&worker, PAYLOAD)
            .with_store_targets(X11SelectionStoreTargets::Selected(vec![other])),
        Err(X11SelectionError::Invalid(_))
    ));
    assert!(matches!(
        text_offer(&worker, PAYLOAD)
            .with_store_targets(X11SelectionStoreTargets::Selected(vec![target, target])),
        Err(X11SelectionError::Invalid(_))
    ));

    let selection = worker_atom(&worker, SELECTION);
    let mut zero = worker
        .submit(X11SelectionOperation::Claim {
            selection,
            offer: Arc::new(text_offer(&worker, PAYLOAD)),
            time_ms: 0,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut zero),
        Err(X11SelectionError::Invalid(_))
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::Owns(selection)),
        X11SelectionReply::Owns(false)
    ));
    let time_ms = server_time(&worker);
    assert!(time_ms > 0);
    let offer = Arc::new(text_offer(&worker, PAYLOAD));
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Claim {
                selection,
                offer: Arc::clone(&offer),
                time_ms
            }
        ),
        X11SelectionReply::Claimed(report) if report.confirmed
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::Owns(selection)),
        X11SelectionReply::Owns(true)
    ));
    let mut stale = worker
        .submit(X11SelectionOperation::Claim {
            selection,
            offer: Arc::clone(&offer),
            time_ms: time_ms - 1,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut stale),
        Err(X11SelectionError::Invalid(_))
    ));

    let mut requestor = Peer::open();
    let reply_atom = requestor.atom(REPLY);
    let notify = requestor.convert(SELECTION, "TARGETS", REPLY);
    assert_eq!(notify.property, Some(reply_atom.id()));
    let (kind, format, bytes) = requestor.take(reply_atom.id()).unwrap();
    assert_eq!((kind, format), (ATOM_TYPE, 32));
    let expected: Vec<u32> = ["TARGETS", "TIMESTAMP", "MULTIPLE", TEXT_TARGET]
        .iter()
        .map(|name| requestor.atom(name).id())
        .collect();
    assert_eq!(Peer::words(&bytes), expected);
    requestor.convert(SELECTION, "TIMESTAMP", REPLY);
    let (kind, _, bytes) = requestor.take(reply_atom.id()).unwrap();
    assert_eq!((kind, Peer::words(&bytes)), (INTEGER_TYPE, vec![time_ms]));
    requestor.convert(SELECTION, TEXT_TARGET, REPLY);
    let (kind, format, bytes) = requestor.take(reply_atom.id()).unwrap();
    assert_eq!(
        (kind, format, bytes.as_slice()),
        (requestor.atom(TEXT_TARGET).id(), 8, PAYLOAD)
    );
    assert_eq!(
        requestor.convert(SELECTION, UNOFFERED, REPLY).property,
        None
    );
    assert!(requestor.take(reply_atom.id()).is_none());

    let requestor_selection = requestor.atom(SELECTION);
    requestor
        .connection
        .set_selection_owner(requestor_selection, Some(requestor.window), 0)
        .unwrap();
    requestor.connection.synchronize().unwrap();
    let notice = wait(&mut Box::pin(worker.notices().next()));
    match notice {
        Some(X11SelectionNotice::Cleared {
            selection: lost,
            offer: kept,
        }) => {
            assert_eq!(lost, selection);
            assert!(Arc::ptr_eq(&kept, &offer), "the original offer is returned");
        }
        other => panic!("unexpected notice {other:?}"),
    }
    assert!(matches!(
        run(&worker, X11SelectionOperation::Owns(selection)),
        X11SelectionReply::Owns(false)
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::ReleaseOwned(selection)),
        X11SelectionReply::ReleasedOwned(false)
    ));
}

#[test]
fn requestor_reads_direct_refused_incremental_and_timed_out_values() {
    let worker = session_worker();
    let mut owner = Peer::open();
    let selection = owner.atom(SELECTION);
    owner
        .connection
        .set_selection_owner(selection, Some(owner.window), 0)
        .unwrap();
    owner.connection.synchronize().unwrap();

    let mut direct = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    let request = owner.next_request();
    let text_type = owner.atom(TEXT_TARGET).id();
    assert_eq!(request.target, text_type);
    assert!(request.property.is_some());
    owner.write_reply(
        request,
        text_type,
        &X11PropertyData::from_bytes(PAYLOAD.to_vec()).unwrap(),
    );
    owner.reply(request, request.property);
    let value = match wait(&mut direct).unwrap() {
        X11SelectionReply::Value(value) => value,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!((value.format, value.bytes.as_slice()), (8, PAYLOAD));
    assert_eq!(value.property_type, worker_atom(&worker, TEXT_TARGET));

    let mut refused = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    let request = owner.next_request();
    owner.reply(request, None);
    assert!(matches!(
        wait(&mut refused),
        Err(X11SelectionError::Refused)
    ));

    let large: Vec<u8> = (0..LARGE_BYTES).map(|index| (index % 251) as u8).collect();
    let mut incremental = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    let request = owner.next_request();
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    owner
        .connection
        .set_peer_event_mask(requestor, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    let incr = owner.atom("INCR").id();
    owner.write_reply(
        request,
        incr,
        &X11PropertyData::from_words(vec![LARGE_BYTES as u32]).unwrap(),
    );
    owner.reply(request, request.property);
    let property = request.property.unwrap();
    for chunk in large.chunks(CHUNK).chain(std::iter::once(&[][..])) {
        owner.wait_deleted(request.requestor_window, property);
        owner.write_reply(
            request,
            text_type,
            &X11PropertyData::from_bytes(chunk.to_vec()).unwrap(),
        );
        owner.connection.synchronize().unwrap();
    }
    let value = match wait(&mut incremental).unwrap() {
        X11SelectionReply::Value(value) => value,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(value.bytes, large);

    let mut changed = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    let request = owner.next_request();
    owner.write_reply(
        request,
        incr,
        &X11PropertyData::from_words(vec![10]).unwrap(),
    );
    owner.reply(request, request.property);
    owner.wait_deleted(request.requestor_window, property);
    owner.write_reply(
        request,
        text_type,
        &X11PropertyData::from_bytes(vec![1; 8]).unwrap(),
    );
    owner.connection.synchronize().unwrap();
    owner.wait_deleted(request.requestor_window, property);
    owner.write_reply(
        request,
        ATOM_TYPE,
        &X11PropertyData::from_words(vec![1]).unwrap(),
    );
    owner.connection.synchronize().unwrap();
    match wait(&mut changed) {
        Err(X11SelectionError::TransferFailed {
            request: failed,
            cause,
        }) => {
            assert_eq!(failed.opcode, 24);
            assert!(matches!(*cause, X11SelectionError::Invalid(_)));
        }
        other => panic!("type change accepted: {other:?}"),
    }

    let mut silent = read_value(&worker, SELECTION, TEXT_TARGET, SHORT_TIMEOUT);
    owner.next_request();
    assert!(matches!(
        wait(&mut silent),
        Err(X11SelectionError::TimedOut)
    ));
    let mut after = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    let request = owner.next_request();
    owner.write_reply(
        request,
        text_type,
        &X11PropertyData::from_bytes(b"next".to_vec()).unwrap(),
    );
    owner.reply(request, request.property);
    assert!(matches!(
        wait(&mut after),
        Ok(X11SelectionReply::Value(value)) if value.bytes == b"next"
    ));

    owner
        .connection
        .set_selection_owner(selection, None, 0)
        .unwrap();
    owner.connection.synchronize().unwrap();
    let mut unowned = read_value(&worker, SELECTION, TEXT_TARGET, Duration::from_secs(5));
    assert!(matches!(
        wait(&mut unowned),
        Err(X11SelectionError::Refused)
    ));
}

#[test]
fn outgoing_incremental_sends_chunks_after_genuine_deletions_and_restore_requestor_interest() {
    let worker = session_worker();
    let large: Vec<u8> = (0..LARGE_BYTES).map(|index| (index % 239) as u8).collect();
    assert!(claim(&worker, SELECTION, text_offer(&worker, &large)));
    let mut requestor = Peer::open();
    let reply_atom = requestor.atom(REPLY).id();
    let own = peer(&requestor.connection, requestor.window);
    let before = requestor
        .connection
        .query_window_attributes(own)
        .unwrap()
        .all_event_masks;
    let notify = requestor.convert(SELECTION, TEXT_TARGET, REPLY);
    assert_eq!(notify.property, Some(reply_atom));
    let during = requestor
        .connection
        .query_window_attributes(own)
        .unwrap()
        .all_event_masks;
    assert_eq!(
        during & (X11EventMask::PROPERTY_CHANGED.bits() | X11EventMask::STRUCTURE.bits()),
        X11EventMask::PROPERTY_CHANGED.bits() | X11EventMask::STRUCTURE.bits(),
        "the owner selected property and structure interest on the requestor"
    );
    let (kind, format, marker) = requestor.take(reply_atom).unwrap();
    assert_eq!((kind, format), (requestor.atom("INCR").id(), 32));
    assert_eq!(Peer::words(&marker), vec![LARGE_BYTES as u32]);
    let mut received = Vec::new();
    let mut chunks = 0;
    loop {
        requestor.wait_new_value(reply_atom);
        let (kind, format, bytes) = requestor.take(reply_atom).unwrap();
        assert_eq!((kind, format), (requestor.atom(TEXT_TARGET).id(), 8));
        if bytes.is_empty() {
            break;
        }
        assert!(bytes.len() <= CHUNK);
        received.extend(bytes);
        chunks += 1;
    }
    assert_eq!(received, large);
    assert_eq!(chunks, LARGE_BYTES.div_ceil(CHUNK));
    let deadline = std::time::Instant::now() + NATIVE_WAIT;
    while requestor
        .connection
        .query_window_attributes(own)
        .unwrap()
        .all_event_masks
        != before
    {
        assert!(
            std::time::Instant::now() < deadline,
            "requestor interest was not restored"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let multiple_target = requestor.atom("MULTIPLE").id();
    let pairs = vec![
        requestor.atom("TARGETS").id(),
        requestor.atom("HEX_H03_P1").id(),
        requestor.atom(UNOFFERED).id(),
        requestor.atom("HEX_H03_P2").id(),
        multiple_target,
        requestor.atom("HEX_H03_P3").id(),
        requestor.atom("TIMESTAMP").id(),
        requestor.atom("HEX_H03_P4").id(),
    ];
    let control = requestor.atom("HEX_H03_CONTROL");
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
    let notify = requestor.convert(SELECTION, "MULTIPLE", "HEX_H03_CONTROL");
    assert_eq!(notify.property, Some(control.id()));
    let (kind, _, written) = requestor.take(control.id()).unwrap();
    assert_eq!(kind, pair_type.id());
    let mut expected = pairs.clone();
    expected[3] = 0;
    expected[5] = 0;
    assert_eq!(
        Peer::words(&written),
        expected,
        "failed pairs are replaced with None in order"
    );
    assert!(requestor.take(pairs[1]).is_some());
    assert!(requestor.take(pairs[3]).is_none());
    assert_eq!(requestor.take(pairs[7]).unwrap().0, INTEGER_TYPE);

    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            pair_type,
            &X11PropertyData::from_bytes(vec![1, 2, 3]).unwrap(),
        )
        .unwrap();
    assert_eq!(
        requestor
            .convert(SELECTION, "MULTIPLE", "HEX_H03_CONTROL")
            .property,
        None
    );
}

#[test]
fn clipboard_store_policy_advertises_save_targets_and_reports_manager_outcomes() {
    let worker = session_worker();
    let selection_name = "CLIPBOARD";
    let target = worker_atom(&worker, TEXT_TARGET);
    let plain = text_offer(&worker, PAYLOAD)
        .with_store_targets(X11SelectionStoreTargets::All)
        .unwrap();
    let custom = worker_atom(&worker, SELECTION);
    let mut wrong = worker
        .submit(X11SelectionOperation::Claim {
            selection: custom,
            offer: Arc::new(
                text_offer(&worker, PAYLOAD)
                    .with_store_targets(X11SelectionStoreTargets::All)
                    .unwrap(),
            ),
            time_ms: server_time(&worker),
        })
        .unwrap();
    assert!(matches!(
        wait(&mut wrong),
        Err(X11SelectionError::Invalid(_))
    ));
    let mut unowned = worker
        .submit(X11SelectionOperation::Store {
            time_ms: 1,
            timeout: SHORT_TIMEOUT,
            targets: X11SelectionStoreTargets::All,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut unowned),
        Err(X11SelectionError::Invalid(_))
    ));
    assert!(claim(&worker, selection_name, plain));

    let mut requestor = Peer::open();
    let reply_atom = requestor.atom(REPLY).id();
    requestor.convert(selection_name, "TARGETS", REPLY);
    let (_, _, bytes) = requestor.take(reply_atom).unwrap();
    let names = [
        "TARGETS",
        "TIMESTAMP",
        "MULTIPLE",
        "SAVE_TARGETS",
        "TARGET_SIZES",
        TEXT_TARGET,
    ];
    let ids: Vec<u32> = names.iter().map(|name| requestor.atom(name).id()).collect();
    assert_eq!(Peer::words(&bytes), ids);
    requestor.convert(selection_name, "TARGET_SIZES", REPLY);
    let (kind, _, sizes) = requestor.take(reply_atom).unwrap();
    assert_eq!(kind, ATOM_TYPE);
    let sizes = Peer::words(&sizes);
    assert_eq!(sizes.len(), ids.len() * 2);
    assert_eq!(&sizes[sizes.len() - 2..], &[ids[5], PAYLOAD.len() as u32]);
    assert_eq!(&sizes[6..8], &[ids[3], u32::MAX]);
    requestor.convert(selection_name, "SAVE_TARGETS", REPLY);
    let (kind, format, empty) = requestor.take(reply_atom).unwrap();
    assert_eq!(
        (kind, format, empty.len()),
        (requestor.atom("NULL").id(), 32, 0)
    );
    let clipboard = worker_atom(&worker, selection_name);
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::SetStoreTargets {
                selection: clipboard,
                targets: None
            }
        ),
        X11SelectionReply::StoreTargetsSet(true)
    ));
    requestor.convert(selection_name, "TARGETS", REPLY);
    let (_, _, bytes) = requestor.take(reply_atom).unwrap();
    assert_eq!(
        Peer::words(&bytes).len(),
        4,
        "withdrawn store targets are no longer advertised"
    );
    run(
        &worker,
        X11SelectionOperation::SetStoreTargets {
            selection: clipboard,
            targets: Some(X11SelectionStoreTargets::Selected(vec![target])),
        },
    );

    let store = |timeout| {
        worker
            .submit(X11SelectionOperation::Store {
                time_ms: 77,
                timeout,
                targets: X11SelectionStoreTargets::Selected(vec![target]),
            })
            .unwrap()
    };
    assert!(matches!(
        wait(&mut store(SHORT_TIMEOUT)),
        Ok(X11SelectionReply::Stored(report)) if report.outcome == X11SelectionStoreOutcome::ManagerAbsent
    ));
    let mut manager = Peer::open();
    let manager_selection = manager.atom("CLIPBOARD_MANAGER");
    manager
        .connection
        .set_selection_owner(manager_selection, Some(manager.window), 0)
        .unwrap();
    manager.connection.synchronize().unwrap();
    let save_targets = manager.atom("SAVE_TARGETS").id();
    for (answer, outcome) in [
        (Some(true), X11SelectionStoreOutcome::Acknowledged),
        (None, X11SelectionStoreOutcome::Refused),
        (Some(false), X11SelectionStoreOutcome::Failed),
    ] {
        let mut pending = store(Duration::from_secs(5));
        let request = manager.next_request();
        assert_eq!((request.target, request.time_ms), (save_targets, 77));
        let requestor_peer = manager
            .connection
            .peer_window(request.requestor_window)
            .unwrap();
        let parameter = manager
            .connection
            .observed_atom(request.property.unwrap())
            .unwrap();
        let listed = manager
            .connection
            .get_property(requestor_peer, parameter, None, 0, 16, false)
            .unwrap();
        assert_eq!(listed.property_type.unwrap().id(), ATOM_TYPE);
        assert_eq!(
            Peer::words(listed.data.unwrap().encoded()),
            vec![manager.atom(TEXT_TARGET).id()]
        );
        let property = match answer {
            Some(true) => request.property,
            Some(false) => Some(manager.atom(UNOFFERED).id()),
            None => None,
        };
        manager.reply(request, property);
        assert!(matches!(
            wait(&mut pending),
            Ok(X11SelectionReply::Stored(report)) if report.outcome == outcome
        ));
    }
    let mut silent = store(SHORT_TIMEOUT);
    manager.next_request();
    assert!(matches!(
        wait(&mut silent),
        Ok(X11SelectionReply::Stored(report)) if report.outcome == X11SelectionStoreOutcome::TimedOut
    ));
    assert!(matches!(
        run(&worker, X11SelectionOperation::ReleaseOwned(clipboard)),
        X11SelectionReply::ReleasedOwned(true)
    ));
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::SetStoreTargets {
                selection: clipboard,
                targets: None
            }
        ),
        X11SelectionReply::StoreTargetsSet(false)
    ));
}

#[test]
fn deferred_offers_publish_requests_answers_and_refuse_unanswered_targets() {
    let worker = session_worker();
    let notices = worker.notices();
    let target = worker_atom(&worker, OTHER_TARGET);
    let offer = X11SelectionOffer::new_deferred(vec![target]).unwrap();
    assert_eq!(offer.deferred_targets(), &[target]);
    // A clipboard table may repeat a target; GTK lists every entry (gtk-k13 clipboard probe).
    let repeated = X11SelectionOffer::new_deferred(vec![target, target]).unwrap();
    assert_eq!(repeated.deferred_targets(), &[target, target]);
    assert!(claim(&worker, SELECTION, offer));
    let converting = std::thread::spawn(|| {
        let mut requestor = Peer::open();
        let notify = requestor.convert(SELECTION, OTHER_TARGET, REPLY);
        let value = notify
            .property
            .and_then(|property| requestor.take(property));
        let refused = requestor.convert(SELECTION, OTHER_TARGET, REPLY).property;
        (value, refused)
    });
    let request = match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => request,
        other => panic!("unexpected notice {other:?}"),
    };
    assert_eq!(request.targets, vec![target]);
    let type_atom = worker_atom(&worker, TEXT_TARGET);
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Answer {
                serial: request.serial,
                values: vec![X11SelectionLargeTarget {
                    target,
                    property_type: type_atom,
                    data: X11SelectionPayload::new(SelectionFormat::Bits8, b"deferred").unwrap(),
                }],
            }
        ),
        X11SelectionReply::Answered(true)
    ));
    let second = match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => request,
        other => panic!("unexpected notice {other:?}"),
    };
    assert_ne!(second.serial, request.serial);
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Answer {
                serial: second.serial,
                values: Vec::new()
            }
        ),
        X11SelectionReply::Answered(true)
    ));
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Answer {
                serial: request.serial,
                values: Vec::new()
            }
        ),
        X11SelectionReply::Answered(false)
    ));
    let (value, refused) = converting.join().unwrap();
    let (_, format, bytes) = value.expect("answered deferred value");
    assert_eq!((format, bytes.as_slice()), (8, &b"deferred"[..]));
    assert_eq!(refused, None);

    match run(&worker, X11SelectionOperation::AtomName(type_atom)) {
        X11SelectionReply::AtomName(name) => assert_eq!(name.as_bytes(), TEXT_TARGET.as_bytes()),
        other => panic!("unexpected {other:?}"),
    }
    match run(&worker, X11SelectionOperation::AtomNameId(type_atom.id())) {
        X11SelectionReply::AtomName(name) => assert_eq!(name.as_bytes(), TEXT_TARGET.as_bytes()),
        other => panic!("unexpected {other:?}"),
    }
    let mut missing = worker.submit(X11SelectionOperation::AtomNameId(0)).unwrap();
    assert!(matches!(
        wait(&mut missing),
        Err(X11SelectionError::Native(_))
    ));
    let first = server_time(&worker);
    let later = server_time(&worker);
    assert!(later >= first);
}

#[test]
fn selection_worker_futures_survive_drop_and_report_factory_failure_and_closure() {
    let failing =
        X11SelectionWorker::with_factory(|| Err(X11SelectionError::Invalid("factory refused")))
            .unwrap();
    let notices = failing.notices();
    let deadline = std::time::Instant::now() + NATIVE_WAIT;
    let rejection = loop {
        match failing.submit(X11SelectionOperation::ServerTime) {
            Err(rejection) => break rejection,
            Ok(mut future) => {
                if let Err(error) = wait(&mut future) {
                    assert!(matches!(
                        error,
                        X11SelectionError::Invalid("factory refused")
                    ));
                }
            }
        }
        assert!(std::time::Instant::now() < deadline);
    };
    assert!(matches!(
        rejection.error,
        X11SelectionError::Invalid("factory refused")
    ));
    assert!(wait(&mut Box::pin(notices.next())).is_none());

    let worker = session_worker();
    let dropped = worker
        .submit(X11SelectionOperation::InternAtom(atom_name(
            "HEX_H03_DROPPED_JOB",
        )))
        .unwrap();
    drop(dropped);
    let mut observer = connect();
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Owns(worker_atom(&worker, SELECTION))
        ),
        X11SelectionReply::Owns(false)
    ));
    assert!(
        observer
            .intern_atom(&atom_name("HEX_H03_DROPPED_JOB"), true)
            .unwrap()
            .is_some(),
        "dropping a future does not cancel its job"
    );
    let notices = worker.notices();
    drop(worker);
    assert!(
        wait(&mut Box::pin(notices.next())).is_none(),
        "the stream ends with the worker"
    );
    let connection = connect();
    let mut other = connect();
    let foreign = crate::hex_h03_support::window(&mut other, X11EventMask::DEFAULT);
    assert!(matches!(
        X11SelectionSession::new(connection, foreign),
        Err(X11SelectionError::Native(_))
    ));
}
