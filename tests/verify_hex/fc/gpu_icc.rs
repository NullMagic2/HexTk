//! Module: hex_toolkit.tests.verify_hex.fc.gpu_icc
//! Purpose: Prove consuming screen-profile discovery on a prepared GPU output and the staged
//! profile-change future: refused admission returns the operation and setup, results transfer
//! the setup back, queued-only cancellation stays distinct from native errors, an accepted
//! stage is collected before the remainder is suppressed, and every failure keeps its evidence.
//! Created: 2026-12-02
//! Architecture: Xvfb has no DRI3, so the worker's connection is the scripted socketpair fake
//! used by the fa/a4 prepared tests; a ReadNextMessage job holds the worker until the fake sends
//! one PropertyNotify, so later jobs stay queued deterministically.

use crate::hex_a4_support::wait;
use crate::hex_h03_support::{
    FAKE_ROOT, FakeServer, FakeSetup, WINDOW_GEOMETRY, error_packet, event_packet, reply_packet,
    setup_reply, words,
};
use crate::hex_h04_support::{SRGB_D50_PRIMARIES, icc_bytes, srgb_parametric_curve};
use hex_toolkit::context::MainContext;
use hex_toolkit::x11::{
    X11Event, X11EventKind, X11EventMask, X11PropertyState, X11ScreenIccState,
    X11ScreenIccSubscription, X11Window,
};
use hex_toolkit::x11_output::{
    X11GpuOutput, X11GpuOutputError, X11GpuOutputStage, X11GpuPreparedOutput, X11IccChangeRefusal,
    X11IccChangeStage, X11PreparedIccRefusal,
};
use hex_toolkit::x11_worker::{
    X11Operation, X11OperationFuture, X11OperationResult, X11OperationStatus, X11Worker,
    X11WorkerError,
};
use std::io::Read;
use std::time::{Duration, Instant};

const DRI3_OPCODE: u8 = 150;
const PRESENT_OPCODE: u8 = 151;
const ICC_ATOM: u32 = 0x60;
const PREDEFINED_CARDINAL: u32 = 6;
const FORMAT_BYTES: u8 = 8;
const PROPERTY_CHANGED_BIT: u32 = 1 << 22;
const GET_PROPERTY_BYTES: usize = 24;
const GET_PROPERTY_OPCODE: u8 = 20;
const BAD_WINDOW: u8 = 3;
const PROPERTY_NOTIFY: u8 = 28;
const RELEASE_WINDOW: u32 = 0x0040_0099;
const STATUS_LIMIT: Duration = Duration::from_secs(5);
const STATUS_STEP: Duration = Duration::from_millis(1);

fn extension(opcode: u8) -> Vec<u8> {
    vec![1, opcode, 90, 160]
}

/// Replies for one PrepareDri3Output starting at the given request sequence; six requests.
fn send_preparation(server: &mut FakeServer, first: u16) -> u16 {
    server.send(&reply_packet(first, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(first + 1, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(first + 2, 0, &extension(PRESENT_OPCODE), &[]));
    server.send(&reply_packet(first + 3, 0, &words(&[1, 0]), &[]));
    server.send(&reply_packet(first + 5, 2, &words(&[FAKE_ROOT]), &[]));
    first + 6
}

fn property_reply(sequence: u16, property: Option<&[u8]>) -> Vec<u8> {
    match property {
        None => reply_packet(sequence, 0, &words(&[0, 0, 0]), &[]),
        Some(bytes) => {
            let mut data = bytes.to_vec();
            data.resize(bytes.len().div_ceil(4) * 4, 0);
            reply_packet(
                sequence,
                FORMAT_BYTES,
                &words(&[PREDEFINED_CARDINAL, 0, bytes.len() as u32]),
                &data,
            )
        }
    }
}

fn srgb_bytes() -> Vec<u8> {
    let curve = srgb_parametric_curve();
    icc_bytes(SRGB_D50_PRIMARIES, [curve.clone(), curve.clone(), curve])
}

fn fake_worker() -> (X11Worker, FakeServer, X11Window) {
    let (connection, server) = FakeServer::connect(&setup_reply(&FakeSetup::default()));
    let mut connection = connection.expect("fake setup");
    let window = connection
        .create_window(WINDOW_GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    (
        X11Worker::from_connection(connection).unwrap(),
        server,
        window,
    )
}

fn prepare(worker: &X11Worker, window: X11Window) -> X11GpuPreparedOutput {
    wait(&mut Box::pin(X11GpuOutput::prepare_window(
        worker.clone(),
        window,
    )))
    .unwrap()
}

fn written(server: &mut FakeServer) -> Vec<u8> {
    server.stream.set_nonblocking(true).unwrap();
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(count) = server.stream.read(&mut chunk) {
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    server.stream.set_nonblocking(false).unwrap();
    bytes
}

fn change(synthetic: bool) -> X11Event {
    X11Event {
        sequence: Some(0),
        synthetic,
        kind: X11EventKind::PropertyChanged {
            window: FAKE_ROOT,
            atom: ICC_ATOM,
            time_ms: 1,
            state: X11PropertyState::NewValue,
        },
    }
}

fn subscribed(
    worker: &X11Worker,
    server: &mut FakeServer,
    next: u16,
) -> (X11ScreenIccSubscription, u16) {
    server.send(&reply_packet(next, 0, &words(&[ICC_ATOM]), &[]));
    server.send(&property_reply(next + 1, None));
    server.send(&reply_packet(
        next + 2,
        0,
        &[],
        &words(&[PROPERTY_CHANGED_BIT, PROPERTY_CHANGED_BIT, 0]),
    ));
    match wait(
        &mut worker
            .submit(X11Operation::SubscribeScreenIccProfile)
            .unwrap(),
    ) {
        Ok(X11OperationResult::ScreenIccSubscribed {
            subscription: Some(subscription),
            ..
        }) => (subscription, next + 3),
        other => panic!("unexpected {other:?}"),
    }
}

fn wait_status(future: &X11OperationFuture, status: X11OperationStatus) {
    let deadline = Instant::now() + STATUS_LIMIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_STEP);
    }
}

/// Holds the worker on a ReadNextMessage job until release sends one event.
fn hold(worker: &X11Worker) -> X11OperationFuture {
    let held = worker.submit(X11Operation::ReadNextMessage).unwrap();
    wait_status(&held, X11OperationStatus::Running);
    held
}

fn release(server: &mut FakeServer, held: &mut X11OperationFuture) {
    let mut body = RELEASE_WINDOW.to_le_bytes().to_vec();
    body.extend(ICC_ATOM.to_le_bytes());
    body.extend(1u32.to_le_bytes());
    server.send(&event_packet(PROPERTY_NOTIFY, 0, 0, &body));
    assert!(wait(held).is_ok());
}

/// Fake worker with a prepared output and a live profile subscription; returns the next
/// request sequence.
fn fixture() -> (
    X11Worker,
    FakeServer,
    X11Window,
    X11GpuPreparedOutput,
    X11ScreenIccSubscription,
    u16,
) {
    let (worker, mut server, window) = fake_worker();
    let next = send_preparation(&mut server, 2);
    let prepared = prepare(&worker, window);
    let (subscription, next) = subscribed(&worker, &mut server, next);
    written(&mut server);
    (worker, server, window, prepared, subscription, next)
}

#[test]
fn consuming_discovery_transfers_the_setup_and_refusals_return_operation_and_setup() {
    let (worker, mut server, window, prepared, _subscription, next) = fixture();
    let target = prepared.target();
    server.send(&property_reply(next, Some(&srgb_bytes())));
    let mut discovery = prepared.discover_screen_icc().unwrap();
    let found = wait(&mut discovery).unwrap();
    assert!(matches!(found.result, Ok(X11ScreenIccState::Parsed(_))));
    assert_eq!(
        found.prepared.target(),
        target,
        "the exact setup comes back with the result"
    );
    assert_eq!(
        written(&mut server).len(),
        GET_PROPERTY_BYTES,
        "one read on the setup's own worker"
    );
    assert!(matches!(
        wait(&mut discovery),
        Err(X11GpuOutputError::AlreadyTaken)
    ));

    let mut held = hold(&worker);
    let queued = found.prepared.discover_screen_icc().unwrap();
    assert_eq!(queued.status(), X11OperationStatus::Queued);
    assert!(queued.cancel(), "a queued read is cancelled");
    assert!(!queued.cancel());
    release(&mut server, &mut held);
    let mut queued = queued;
    let cancelled = wait(&mut queued).unwrap();
    assert!(matches!(
        cancelled.result,
        Err(X11GpuOutputError::Native {
            stage: X11GpuOutputStage::Query,
            error: X11WorkerError::Cancelled,
        })
    ));
    assert!(written(&mut server).is_empty(), "nothing was read");

    server.send(&error_packet(
        BAD_WINDOW,
        next + 1,
        FAKE_ROOT,
        GET_PROPERTY_OPCODE,
    ));
    let mut failing = cancelled.prepared.discover_screen_icc().unwrap();
    let failed = wait(&mut failing).unwrap();
    assert!(
        matches!(
            failed.result,
            Err(X11GpuOutputError::Native {
                stage: X11GpuOutputStage::Query,
                ..
            })
        ),
        "the original native failure: {:?}",
        failed.result
    );
    assert_eq!(
        failed.prepared.target(),
        target,
        "a failure returns the setup"
    );
    let context = MainContext::new();
    let bound = failed.prepared.bind(context.clone()).unwrap();
    bound.request_shutdown();

    let next = send_preparation(&mut server, next + 2);
    let second = prepare(&worker, window);
    written(&mut server);
    let mut held = hold(&worker);
    let dropped = second.discover_screen_icc().unwrap();
    drop(dropped);
    release(&mut server, &mut held);
    assert!(
        written(&mut server).is_empty(),
        "dropping a queued discovery cancelled its read"
    );

    send_preparation(&mut server, next);
    let third = prepare(&worker, window);
    let third_target = third.target();
    worker.request_shutdown();
    match third.discover_screen_icc() {
        Err(X11PreparedIccRefusal {
            error: X11WorkerError::Closed,
            operation: X11Operation::ReadScreenIccProfile,
            prepared,
        }) => assert_eq!(
            prepared.target(),
            third_target,
            "the complete setup comes back unaccepted"
        ),
        other => panic!("unexpected {:?}", other.map(|_| ())),
    }
}

#[test]
fn staged_changes_collect_accepted_stages_and_keep_every_failure_with_its_evidence() {
    let (worker, mut server, _window, prepared, subscription, mut next) = fixture();
    let event = change(false);
    server.send(&property_reply(next, Some(&srgb_bytes())));
    next += 1;
    let mut staged = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    assert_eq!(staged.stage(), X11IccChangeStage::ObserveBefore);
    let done = wait(&mut staged).unwrap();
    assert_eq!((done.subscription, &done.event), (subscription, &event));
    assert!(matches!(done.state, X11ScreenIccState::Parsed(_)));
    assert_eq!(written(&mut server).len(), GET_PROPERTY_BYTES);
    let repoll = wait(&mut staged).unwrap_err();
    assert!(matches!(repoll.error, X11GpuOutputError::AlreadyTaken));

    match prepared.begin_icc_change(subscription, change(true)) {
        Err(X11IccChangeRefusal {
            error: X11GpuOutputError::Unqualified,
            subscription: returned,
            event: original,
        }) => {
            assert_eq!(returned, subscription);
            assert!(original.synthetic, "the original event comes back");
        }
        other => panic!("unexpected {:?}", other.map(|_| ())),
    }

    let mut held = hold(&worker);
    let mut queued = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    assert!(queued.cancel(), "the queued first stage is cancelled");
    release(&mut server, &mut held);
    let cancelled = wait(&mut queued).unwrap_err();
    assert_eq!(cancelled.stage, X11IccChangeStage::ObserveBefore);
    assert!(
        matches!(cancelled.error, X11GpuOutputError::Cancelled),
        "queued cancellation is distinct from native errors: {:?}",
        cancelled.error
    );
    assert!(cancelled.evidence.before.is_none());

    let mut first = hold(&worker);
    let mut accepted = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    let mut second = worker.submit(X11Operation::ReadNextMessage).unwrap();
    release(&mut server, &mut first);
    wait_status(&second, X11OperationStatus::Running);
    assert!(!accepted.cancel(), "the first stage already ran");
    let suppressed = wait(&mut accepted).unwrap_err();
    assert_eq!(
        (suppressed.stage, suppressed.evidence.before),
        (X11IccChangeStage::ObserveBefore, Some(true)),
        "the accepted stage is collected before suppression"
    );
    assert!(matches!(suppressed.error, X11GpuOutputError::Cancelled));
    assert!(suppressed.evidence.discovery.is_none());
    release(&mut server, &mut second);
    assert!(
        written(&mut server).is_empty(),
        "the remainder was never submitted"
    );

    server.send(&error_packet(
        BAD_WINDOW,
        next,
        FAKE_ROOT,
        GET_PROPERTY_OPCODE,
    ));
    next += 1;
    let mut failing = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    let failed = wait(&mut failing).unwrap_err();
    assert_eq!(failed.stage, X11IccChangeStage::Read);
    assert!(matches!(
        failed.error,
        X11GpuOutputError::Native {
            stage: X11GpuOutputStage::Query,
            ..
        }
    ));
    assert_eq!(
        (failed.evidence.before, failed.subscription, &failed.event),
        (Some(true), subscription, &event),
        "the original event and completed evidence are kept"
    );
    assert!(failed.evidence.after.is_none(), "no replay or fallback");
    written(&mut server);

    let mut first = hold(&worker);
    let mut stopping = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    let mut second = worker.submit(X11Operation::ReadNextMessage).unwrap();
    release(&mut server, &mut first);
    wait_status(&second, X11OperationStatus::Running);
    let dropped = prepared.begin_icc_change(subscription, event.clone());
    assert!(dropped.is_ok());
    drop(dropped);
    release(&mut server, &mut second);
    server.send(&reply_packet(next, 0, &[], &words(&[0, 0, 0])));
    let mut unsubscribe = worker
        .submit(X11Operation::UnsubscribeScreenIccProfile(subscription))
        .unwrap();
    assert!(wait(&mut unsubscribe).is_ok());
    written(&mut server);
    let mut retired = prepared
        .begin_icc_change(subscription, event.clone())
        .unwrap();
    let stale = wait(&mut retired).unwrap_err();
    assert_eq!(
        (stale.stage, stale.evidence.before),
        (X11IccChangeStage::ObserveBefore, Some(false)),
        "a retired subscription observes nothing"
    );
    assert!(matches!(stale.error, X11GpuOutputError::Unqualified));
    worker.request_shutdown();
    let later = wait(&mut stopping).unwrap_err();
    assert_eq!(later.stage, X11IccChangeStage::Read);
    assert!(
        matches!(
            later.error,
            X11GpuOutputError::Native {
                error: X11WorkerError::Closed,
                ..
            }
        ),
        "a later refused submission ends the change: {:?}",
        later.error
    );
    assert_eq!(later.evidence.before, Some(true));
    assert!(
        written(&mut server).is_empty(),
        "retired and refused stages read nothing"
    );
}
