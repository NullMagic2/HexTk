//! Module: hex_toolkit.tests.verify_hex.clip.decoded
//! Purpose: Prove typed decoded reads: request retention and checked admission, strict metadata
//! qualification before shared text/URI/ATOM decoding, report ownership and future lifecycle.
//! Created: 2026-11-30
//! Architecture: A raw Xvfb peer owns a test selection and answers each conversion with chosen
//! type, format and bytes; pure decode cases use hand-built native values. Queued states come
//! from a Read held in the receive slot, observed by the owner (a server-ordered barrier).

use crate::hex_clip_support::{
    NATIVE_WAIT, SelectionPeer, answer_text, hold_receive, run, session_worker, wait, worker_atom,
};
use crate::hex_h01_support::{counting_waker, poll_once};
use hex_toolkit::selection_data::SelectionDataError;
use hex_toolkit::x11::X11PropertyData;
use hex_toolkit::x11_selection::{
    X11_DECODED_MAX_ENTRIES, X11_SELECTION_QUEUE_LIMIT, X11DecodeError, X11DecodedReadRequest,
    X11DecodedValue, X11SelectionCancel, X11SelectionCollectError, X11SelectionEncoding,
    X11SelectionError, X11SelectionOperation, X11SelectionValue, X11SelectionWorker,
};
use std::task::Poll;
use std::time::Duration;

const SELECTION: &str = "HEX_CLIP_DECODED_SELECTION";
const SHORT_TIMEOUT: Duration = Duration::from_millis(300);

fn decoded_request(
    worker: &X11SelectionWorker,
    target: &str,
    property_type: &str,
    encoding: X11SelectionEncoding,
) -> X11DecodedReadRequest {
    X11DecodedReadRequest {
        selection: worker_atom(worker, SELECTION),
        target: worker_atom(worker, target),
        property_type: worker_atom(worker, property_type),
        time_ms: 0,
        timeout: NATIVE_WAIT,
        encoding,
    }
}

/// Answer the next conversion with an exact typed value of format 8 or 32.
fn answer(owner: &mut SelectionPeer, kind: &str, data: X11PropertyData) {
    let request = owner.next_request().expect("decoded read request");
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    let property = owner
        .connection
        .observed_atom(request.property.unwrap())
        .unwrap();
    let kind = owner.atom(kind);
    owner
        .connection
        .change_peer_property(requestor, property, kind, &data)
        .unwrap();
    owner.notify(request, request.property);
}

fn bytes(data: &[u8]) -> X11PropertyData {
    X11PropertyData::from_bytes(data.to_vec()).unwrap()
}

#[test]
fn decoded_reads_qualify_metadata_then_decode_text_uris_and_atoms() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let cases: [(
        &str,
        &str,
        X11SelectionEncoding,
        X11PropertyData,
        X11DecodedValue,
    ); 5] = [
        (
            "UTF8_STRING",
            "UTF8_STRING",
            X11SelectionEncoding::Utf8,
            bytes("h\u{e9}llo\0rest".as_bytes()),
            X11DecodedValue::Text("h\u{e9}llo".into()),
        ),
        (
            "STRING",
            "STRING",
            X11SelectionEncoding::Latin1,
            bytes(b"caf\xe9"),
            X11DecodedValue::Text("caf\u{e9}".into()),
        ),
        (
            "text/plain",
            "text/plain",
            X11SelectionEncoding::PlainText,
            bytes(b"one\r\ntwo"),
            X11DecodedValue::Text("one\ntwo".into()),
        ),
        (
            "text/uri-list",
            "text/uri-list",
            X11SelectionEncoding::UriList,
            bytes(b"# comment\r\nfile:///clip/a\r\nfile:///clip/b\r\n"),
            X11DecodedValue::Uris(vec!["file:///clip/a".into(), "file:///clip/b".into()]),
        ),
        (
            "TARGETS",
            "ATOM",
            X11SelectionEncoding::Atoms,
            X11PropertyData::from_words(vec![owner.atom("TARGETS").id(), 31]).unwrap(),
            X11DecodedValue::Targets(vec![owner.atom("TARGETS").id(), 31]),
        ),
    ];
    for (target, kind, encoding, data, expected) in cases {
        let request = decoded_request(&worker, target, kind, encoding);
        let operation = request.operation();
        assert!(matches!(
            operation,
            X11SelectionOperation::Read { selection, target: read, time_ms: 0, timeout }
                if selection == request.selection && read == request.target
                    && timeout == NATIVE_WAIT
        ));
        let raw = data.encoded().to_vec();
        let mut future = request.submit(&worker).unwrap();
        let id = future.id();
        answer(&mut owner, kind, data);
        let report = wait(&mut future).unwrap();
        assert_eq!(report.id, id);
        assert_eq!(report.request.encoding, encoding, "the request is retained");
        let native = report.native.as_ref().expect("native value");
        assert_eq!(
            native.bytes, raw,
            "raw native bytes stay beside the decoded value"
        );
        assert_eq!(native.format, encoding.format());
        assert_eq!(report.decoded, Some(Ok(expected)));
        assert!(report.diagnosis.is_clean());
    }
}

#[test]
fn decoded_reads_keep_native_values_beside_metadata_and_data_failures() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let utf8 = || {
        decoded_request(
            &worker,
            "UTF8_STRING",
            "UTF8_STRING",
            X11SelectionEncoding::Utf8,
        )
    };

    let mut wrong_type = utf8().submit(&worker).unwrap();
    answer(&mut owner, "STRING", bytes(b"latin"));
    let report = wait(&mut wrong_type).unwrap();
    assert_eq!(report.native.as_ref().unwrap().bytes, b"latin");
    assert_eq!(
        report.decoded,
        Some(Err(X11DecodeError::PropertyType {
            expected: owner.atom("UTF8_STRING").id(),
            actual: owner.atom("STRING").id(),
        }))
    );

    let mut wrong_format = utf8().submit(&worker).unwrap();
    answer(
        &mut owner,
        "UTF8_STRING",
        X11PropertyData::from_words(vec![1]).unwrap(),
    );
    assert_eq!(
        wait(&mut wrong_format).unwrap().decoded,
        Some(Err(X11DecodeError::Format {
            expected: 8,
            actual: 32
        }))
    );

    let mut invalid = utf8().submit(&worker).unwrap();
    answer(&mut owner, "UTF8_STRING", bytes(b"a\xffb"));
    let report = wait(&mut invalid).unwrap();
    assert_eq!(
        report.decoded,
        Some(Err(X11DecodeError::Data(SelectionDataError::InvalidUtf8)))
    );
    assert_eq!(report.native.unwrap().bytes, b"a\xffb");

    let mut empty = utf8().submit(&worker).unwrap();
    answer(&mut owner, "UTF8_STRING", bytes(b""));
    assert_eq!(
        wait(&mut empty).unwrap().decoded,
        Some(Ok(X11DecodedValue::Text(String::new()))),
        "an empty property is an empty success"
    );
    let mut empty_uris = decoded_request(
        &worker,
        "text/uri-list",
        "text/uri-list",
        X11SelectionEncoding::UriList,
    )
    .submit(&worker)
    .unwrap();
    answer(&mut owner, "text/uri-list", bytes(b""));
    assert_eq!(
        wait(&mut empty_uris).unwrap().decoded,
        Some(Ok(X11DecodedValue::Uris(Vec::new())))
    );

    let mut refused = utf8().submit(&worker).unwrap();
    let request = owner.next_request().unwrap();
    owner.notify(request, None);
    let report = wait(&mut refused).unwrap();
    assert!(matches!(report.native, Err(X11SelectionError::Refused)));
    assert_eq!(report.decoded, None, "a failed read has no decoded result");

    let atoms = decoded_request(&worker, "TARGETS", "ATOM", X11SelectionEncoding::Atoms);
    let value = |format: u8, bytes: Vec<u8>| X11SelectionValue {
        property_type: atoms.property_type,
        format,
        bytes,
    };
    assert_eq!(
        atoms.decode(&value(32, vec![0; 6])),
        Err(X11DecodeError::Alignment)
    );
    let too_many = (X11_DECODED_MAX_ENTRIES + 1) * 4;
    assert_eq!(
        atoms.decode(&value(32, vec![1; too_many])),
        Err(X11DecodeError::Limit {
            entries: X11_DECODED_MAX_ENTRIES + 1
        })
    );
    let most = X11_DECODED_MAX_ENTRIES * 4;
    match atoms.decode(&value(32, vec![1; most])) {
        Ok(X11DecodedValue::Targets(targets)) => {
            assert_eq!(targets.len(), X11_DECODED_MAX_ENTRIES)
        }
        other => panic!("bounded atoms: {other:?}"),
    }
}

#[test]
fn decoded_read_admission_returns_the_request_and_exact_operation() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let template = decoded_request(
        &worker,
        "UTF8_STRING",
        "UTF8_STRING",
        X11SelectionEncoding::Utf8,
    );
    let late = template.clone();
    let (mut held, request_event) = hold_receive(&worker, &mut owner, SELECTION);
    let mut queued = Vec::new();
    for _ in 0..X11_SELECTION_QUEUE_LIMIT {
        queued.push(template.clone().submit(&worker).unwrap());
    }
    let mut refused_request = template.clone();
    refused_request.timeout = SHORT_TIMEOUT;
    let rejected = refused_request.submit(&worker).unwrap_err();
    assert!(matches!(rejected.error, X11SelectionError::Backpressure));
    assert_eq!(rejected.request.timeout, SHORT_TIMEOUT);
    assert!(matches!(
        rejected.operation,
        X11SelectionOperation::Read { timeout, .. } if timeout == SHORT_TIMEOUT
    ));
    for future in &queued {
        assert_eq!(future.cancel(), X11SelectionCancel::Cancelled);
    }
    let resubmitted = rejected.request.submit(&worker);
    assert!(
        resubmitted.is_ok(),
        "the returned request is reusable as is"
    );
    drop(resubmitted);
    answer_text(&mut owner, request_event, b"held");
    wait(&mut held).unwrap();

    assert!(matches!(
        run(&worker, X11SelectionOperation::Close),
        hex_toolkit::x11_selection::X11SelectionReply::Closed(_)
    ));
    let closed = late
        .submit(&worker)
        .expect_err("a closed worker admits nothing");
    assert!(matches!(closed.error, X11SelectionError::Closed));
    assert!(matches!(
        closed.operation,
        X11SelectionOperation::Read { .. }
    ));
    assert_eq!(closed.request.encoding, X11SelectionEncoding::Utf8);
}

#[test]
fn decoded_read_futures_cancel_only_queued_reads_and_refuse_repolls() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let request = decoded_request(
        &worker,
        "UTF8_STRING",
        "UTF8_STRING",
        X11SelectionEncoding::Utf8,
    );
    let mut running = request.clone().submit(&worker).unwrap();
    let event = owner.next_request().expect("running read");
    let mut queued = request.clone().submit(&worker).unwrap();
    let dropped = request.clone().submit(&worker).unwrap();
    assert_eq!(running.cancel(), X11SelectionCancel::Running);
    assert_eq!(queued.cancel(), X11SelectionCancel::Cancelled);
    assert_eq!(queued.cancel(), X11SelectionCancel::Finished);
    drop(dropped);
    let mut timed = X11DecodedReadRequest {
        timeout: SHORT_TIMEOUT,
        ..decoded_request(
            &worker,
            "text/plain",
            "text/plain",
            X11SelectionEncoding::PlainText,
        )
    }
    .submit(&worker)
    .unwrap();

    let report = wait(&mut queued).unwrap();
    assert!(matches!(report.native, Err(X11SelectionError::Cancelled)));
    assert_eq!(report.decoded, None);
    let (_, waker) = counting_waker();
    assert!(matches!(
        poll_once(&mut queued, &waker),
        Poll::Ready(Err(X11SelectionCollectError::AlreadyCollected))
    ));

    answer_text(&mut owner, event, b"running");
    let report = wait(&mut running).unwrap();
    assert_eq!(
        report.decoded,
        Some(Ok(X11DecodedValue::Text("running".into())))
    );
    assert!(matches!(
        poll_once(&mut running, &waker),
        Poll::Ready(Err(X11SelectionCollectError::AlreadyCollected))
    ));
    assert_eq!(
        owner.next_request().expect("timed read").target,
        owner.atom("text/plain").id(),
        "the withdrawn reads never reached the owner"
    );
    let report = wait(&mut timed).unwrap();
    assert!(
        matches!(report.native, Err(X11SelectionError::TimedOut)),
        "the underlying failure is preserved, not retried"
    );
    assert_eq!(report.decoded, None);
}
