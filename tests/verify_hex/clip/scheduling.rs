//! Module: hex_toolkit.tests.verify_hex.clip.scheduling
//! Purpose: Prove scheduling-fault containment: ready-first polls, clone panics that keep the
//! outcome, guarded wakes and waker drops with sticky diagnosis bits, and typed reports that
//! sample the diagnosis apart from decoding and UI application.
//! Created: 2026-11-30
//! Architecture: Jobs are held running by a silent raw Xvfb owner while polls hand the library
//! wakers whose clone, wake or drop panics (static raw vtables in the clip support kit). The
//! worker's own ServerTime job is the server-ordered barrier that proves earlier completions.

use crate::hex_clip_support::{
    Fault, NATIVE_WAIT, SelectionPeer, answer_text, faulty_waker, hold_receive, run, server_time,
    session_worker, wait, worker_atom,
};
use crate::hex_h01_support::{counting_waker, poll_once};
use hex_toolkit::entry::Entry;
use hex_toolkit::widget::Label;
use hex_toolkit::x11_selection::{
    X11DecodedReadRequest, X11DecodedValue, X11EntryPasteRequest, X11EntryPasteTarget,
    X11LabelCopyRequest, X11SelectionCancel, X11SelectionEncoding, X11SelectionOperation,
    X11SelectionReply, X11SelectionWorker,
};
use std::task::Poll;

const SELECTION: &str = "HEX_CLIP_SCHED_SELECTION";
const COPY_SELECTION: &str = "HEX_CLIP_SCHED_COPY";
const TEXT: &str = "UTF8_STRING";

fn read(worker: &X11SelectionWorker) -> X11SelectionOperation {
    X11SelectionOperation::Read {
        selection: worker_atom(worker, SELECTION),
        target: worker_atom(worker, TEXT),
        time_ms: 0,
        timeout: NATIVE_WAIT,
    }
}

fn value(
    outcome: Result<X11SelectionReply, hex_toolkit::x11_selection::X11SelectionError>,
) -> Vec<u8> {
    match outcome {
        Ok(X11SelectionReply::Value(value)) => value.bytes,
        other => panic!("not a value: {other:?}"),
    }
}

#[test]
fn polls_are_ready_first_and_a_panicking_clone_keeps_the_running_outcome() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let operation = read(&worker);
    let mut ticket = worker.try_submit(operation).unwrap();
    let request = owner.next_request().expect("running read");
    let broken = faulty_waker(Fault::Clone);
    assert!(poll_once(&mut ticket, &broken).is_pending());
    assert!(ticket.diagnosis().clone_panicked);
    assert_eq!(
        ticket.cancel(),
        X11SelectionCancel::Running,
        "the job keeps running"
    );
    answer_text(&mut owner, request, b"kept");
    server_time(&worker);
    let completion = wait(&mut ticket).unwrap();
    assert_eq!(
        value(completion.outcome),
        b"kept",
        "the outcome was not lost"
    );
    assert!(
        completion.diagnosis.clone_panicked,
        "the bit is sticky and sampled"
    );
    assert!(!completion.diagnosis.wake_panicked && !completion.diagnosis.drop_panicked);

    let mut legacy = worker.submit(read(&worker)).unwrap();
    let request = owner.next_request().expect("legacy read");
    assert!(poll_once(&mut legacy, &broken).is_pending());
    answer_text(&mut owner, request, b"legacy");
    server_time(&worker);
    assert_eq!(
        value(wait(&mut legacy)),
        b"legacy",
        "a plain future also survives a panicking clone"
    );

    let mut finished = worker
        .try_submit(X11SelectionOperation::AtomName(worker_atom(&worker, TEXT)))
        .unwrap();
    let mut finished_legacy = worker
        .submit(X11SelectionOperation::AtomName(worker_atom(&worker, TEXT)))
        .unwrap();
    server_time(&worker);
    match poll_once(&mut finished, &broken) {
        Poll::Ready(Ok(completion)) => {
            assert!(matches!(
                completion.outcome,
                Ok(X11SelectionReply::AtomName(_))
            ));
            assert!(
                completion.diagnosis.is_clean(),
                "a finished outcome is returned before any waker clone"
            );
        }
        other => panic!("finished ticket: {other:?}"),
    }
    assert!(matches!(
        poll_once(&mut finished_legacy, &broken),
        Poll::Ready(Ok(X11SelectionReply::AtomName(_)))
    ));
}

#[test]
fn panicking_wakes_and_waker_drops_set_sticky_bits_while_the_worker_keeps_serving() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let mut waking = worker.try_submit(read(&worker)).unwrap();
    let request = owner.next_request().expect("running read");
    assert!(poll_once(&mut waking, &faulty_waker(Fault::Wake)).is_pending());
    answer_text(&mut owner, request, b"woken");
    server_time(&worker);
    assert!(
        waking.diagnosis().wake_panicked,
        "the worker contained the panicking wake"
    );
    let completion = wait(&mut waking).unwrap();
    assert_eq!(value(completion.outcome), b"woken");
    assert!(completion.diagnosis.wake_panicked);
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::InternAtom(crate::hex_clip_support::atom_name(TEXT))
        ),
        X11SelectionReply::Atom(_)
    ));

    let mut dropping = worker.try_submit(read(&worker)).unwrap();
    let request = owner.next_request().expect("second read");
    assert!(poll_once(&mut dropping, &faulty_waker(Fault::Drop)).is_pending());
    let (wakes, waker) = counting_waker();
    assert!(poll_once(&mut dropping, &waker).is_pending());
    assert!(
        dropping.diagnosis().drop_panicked,
        "replacing a waker whose drop panics is contained"
    );
    let queued = worker.try_submit(read(&worker)).unwrap();
    assert_eq!(
        queued.cancel(),
        X11SelectionCancel::Cancelled,
        "queued-only cancellation still works"
    );
    answer_text(&mut owner, request, b"dropped");
    server_time(&worker);
    assert!(wakes.count() >= 1, "the replacement waker was woken");
    let completion = wait(&mut dropping).unwrap();
    assert_eq!(value(completion.outcome), b"dropped");
    assert!(completion.diagnosis.drop_panicked && !completion.diagnosis.wake_panicked);
    assert!(matches!(
        run(&worker, X11SelectionOperation::Close),
        X11SelectionReply::Closed(_)
    ));
}

#[test]
fn typed_reports_sample_diagnosis_apart_from_decoding_and_application() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let utf8 = worker_atom(&worker, TEXT);
    let selection = worker_atom(&worker, SELECTION);
    let request = X11DecodedReadRequest {
        selection,
        target: utf8,
        property_type: utf8,
        time_ms: 0,
        timeout: NATIVE_WAIT,
        encoding: X11SelectionEncoding::Utf8,
    };
    let mut decoded = request.submit(&worker).unwrap();
    let event = owner.next_request().expect("decoded read");
    assert!(poll_once(&mut decoded, &faulty_waker(Fault::Clone)).is_pending());
    answer_text(&mut owner, event, b"decoded");
    server_time(&worker);
    let report = wait(&mut decoded).unwrap();
    assert!(report.diagnosis.clone_panicked);
    assert_eq!(report.diagnosis, decoded.diagnosis());
    assert_eq!(
        report.decoded,
        Some(Ok(X11DecodedValue::Text("decoded".into()))),
        "decoding is independent of the scheduling fault"
    );

    let label = Label::new("label copy");
    label.set_selectable(true).unwrap();
    label.select_region(0, 5).unwrap();
    let copy_selection = worker_atom(&worker, COPY_SELECTION);
    let time_ms = server_time(&worker);
    let copy = X11LabelCopyRequest::prepare(label.snapshot(), utf8, copy_selection, time_ms)
        .unwrap()
        .unwrap();
    let (mut held, event) = hold_receive(&worker, &mut owner, SELECTION);
    let mut copying = copy.submit(&worker).unwrap();
    assert!(poll_once(&mut copying, &faulty_waker(Fault::Wake)).is_pending());
    answer_text(&mut owner, event, b"held");
    wait(&mut held).unwrap();
    server_time(&worker);
    let report = wait(&mut copying).unwrap();
    assert!(report.native.unwrap().confirmed);
    assert!(report.diagnosis.wake_panicked);
    assert_eq!(copying.diagnosis(), report.diagnosis);

    let entry = Entry::new("x").unwrap();
    let target = X11EntryPasteTarget {
        selection,
        utf8_string: utf8,
        time_ms: 0,
        timeout: NATIVE_WAIT,
    };
    let mut paste = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    let event = owner.next_request().expect("paste read");
    assert!(poll_once(&mut paste, &faulty_waker(Fault::Drop)).is_pending());
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut paste, &waker).is_pending());
    answer_text(&mut owner, event, b"y");
    let completion = wait(&mut paste).unwrap();
    assert!(completion.diagnosis.drop_panicked);
    assert_eq!(paste.diagnosis(), completion.diagnosis);
    let text = completion
        .apply(|weak, text| {
            let entry = weak.upgrade().unwrap();
            entry.set_text(&format!("x{text}")).unwrap();
            entry.get_text().unwrap()
        })
        .ok()
        .unwrap();
    assert_eq!(
        text, "xy",
        "UI application is separate from the scheduling diagnosis"
    );
}
