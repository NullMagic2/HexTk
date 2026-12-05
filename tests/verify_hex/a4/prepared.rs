//! Module: hex_toolkit.tests.verify_hex.a4.prepared
//! Purpose: Prove prepared DRI3/Present GPU outputs against a scripted server: parsed root
//! profiles bind tracked FIFO outputs, packing refusals keep their cause, legacy selection
//! construction stays untracked, and screen-profile rereads observe, read and observe again
//! on the worker's live subscription.
//! Created: 2026-11-29
//! Architecture: Xvfb has no DRI3, so the worker's connection is a socketpair fake that is fed
//! one reply per request, numbered by request sequence. Bound outputs never receive a scene the
//! real renderer would export; only refusals before admission and CPU-queue tasks run.

use crate::hex_a4_support::{frame, pump, refusing_queue, render_refused, schedule, wait};
use crate::hex_h03_support::{
    FAKE_ROOT, FakeServer, FakeSetup, WINDOW_GEOMETRY, reply_packet, setup_reply, words,
};
use crate::hex_h04_support::{IccCurveSpec, SRGB_D50_PRIMARIES, icc_bytes, srgb_parametric_curve};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufError, VulkanDmaBufFormat};
use hex_toolkit::vulkan::presentation::PresentationError;
use hex_toolkit::x11::{
    X11Event, X11EventKind, X11EventMask, X11PropertyState, X11ScreenIccState,
    X11ScreenIccSubscription, X11Window,
};
use hex_toolkit::x11_output::{
    X11GpuBindRefusal, X11GpuOutput, X11GpuOutputError, X11GpuOutputStatus, X11GpuPreparedOutput,
    X11IccChangeRefusal,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DRI3_OPCODE: u8 = 150;
const PRESENT_OPCODE: u8 = 151;
const ICC_ATOM: u32 = 0x60;
const OTHER_ATOM: u32 = 0x61;
const PREDEFINED_CARDINAL: u32 = 6;
const PREDEFINED_STRING: u32 = 31;
const FORMAT_BYTES: u8 = 8;
const PROPERTY_CHANGED_BIT: u32 = 1 << 22;
const REQUEST_WAIT: Duration = Duration::from_secs(5);
const POLL_STEP: Duration = Duration::from_millis(5);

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

fn padded(bytes: &[u8]) -> Vec<u8> {
    let mut data = bytes.to_vec();
    data.resize(bytes.len().div_ceil(4) * 4, 0);
    data
}

/// GetProperty reply of the given type/format-8 bytes, or an absent property when None.
fn property_reply(sequence: u16, property: Option<(u32, &[u8])>, bytes_after: u32) -> Vec<u8> {
    match property {
        None => reply_packet(sequence, 0, &words(&[0, 0, 0]), &[]),
        Some((kind, bytes)) => reply_packet(
            sequence,
            FORMAT_BYTES,
            &words(&[kind, bytes_after, bytes.len() as u32]),
            &padded(bytes),
        ),
    }
}

fn attributes_reply(sequence: u16, client_mask: u32) -> Vec<u8> {
    reply_packet(sequence, 0, &[], &words(&[client_mask, client_mask, 0]))
}

fn srgb_bytes() -> Vec<u8> {
    let curve = srgb_parametric_curve();
    icc_bytes(SRGB_D50_PRIMARIES, [curve.clone(), curve.clone(), curve])
}

/// Parses as matrix/TRC but its steep curve cannot be packed for the GPU final pass.
fn steep_bytes() -> Vec<u8> {
    icc_bytes(
        SRGB_D50_PRIMARIES,
        std::array::from_fn(|_| IccCurveSpec::Parametric(1, vec![1.0, 100.0, -99.0])),
    )
}

/// Fake-server worker with one created window (request sequence 1).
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

fn read(prepared: &X11GpuPreparedOutput) -> X11ScreenIccState {
    wait(&mut Box::pin(prepared.read_screen_icc())).unwrap()
}

/// Every request byte written so far, without blocking past what was sent.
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

fn change(window: u32, atom: u32, synthetic: bool) -> X11Event {
    X11Event {
        sequence: Some(0),
        synthetic,
        kind: X11EventKind::PropertyChanged {
            window,
            atom,
            time_ms: 1,
            state: X11PropertyState::NewValue,
        },
    }
}

#[test]
fn parsed_root_profiles_bind_tracked_fifo_outputs_and_packing_refusals_keep_their_cause() {
    let context = MainContext::new();
    let (worker, mut server, window) = fake_worker();
    let next = send_preparation(&mut server, 2);
    let first = prepare(&worker, window);
    server.send(&reply_packet(next, 0, &words(&[ICC_ATOM]), &[]));
    let srgb = srgb_bytes();
    server.send(&property_reply(
        next + 1,
        Some((PREDEFINED_CARDINAL, &srgb)),
        0,
    ));
    let discovery = read(&first);
    let X11ScreenIccState::Parsed(profile) = &discovery else {
        panic!("unexpected {discovery:?}");
    };
    let profile = Arc::clone(profile);
    let discovered = Arc::strong_count(&profile);
    let bound = first
        .bind_with_screen_icc(context.clone(), &discovery)
        .unwrap();
    assert_eq!(bound.queue_mode(), FrameQueueMode::Fifo, "FIFO default");
    assert_eq!(bound.unfinished(), 0);
    assert!(
        matches!(
            bound.submit(frame(), 0, schedule()),
            Err(X11GpuOutputError::PresentSerialOrder)
        ),
        "the prepared binding tracks Present histories"
    );
    let once = Arc::strong_count(&profile);
    assert!(
        once > discovered,
        "the policy shares the discovered profile without reparsing"
    );

    let next = send_preparation(&mut server, next + 2);
    let second = prepare(&worker, window);
    let shared = second
        .bind_with_screen_icc(context.clone(), &discovery)
        .unwrap();
    assert!(Arc::strong_count(&profile) > once);
    shared.configure_queue_mode(FrameQueueMode::LatestPending);
    assert!(matches!(
        shared.submit(frame(), 0, schedule()),
        Err(X11GpuOutputError::PresentSerialOrder)
    ));
    shared.request_shutdown();
    assert!(matches!(
        shared.submit(frame(), 1, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
    drop(shared);
    drop(bound);
    assert_eq!(
        Arc::strong_count(&profile),
        discovered,
        "dropped outputs release their policy owners"
    );

    let next = send_preparation(&mut server, next);
    let third = prepare(&worker, window);
    let steep = steep_bytes();
    server.send(&property_reply(
        next,
        Some((PREDEFINED_CARDINAL, &steep)),
        0,
    ));
    let refused = read(&third);
    let X11ScreenIccState::Parsed(steep_profile) = &refused else {
        panic!("unexpected {refused:?}");
    };
    let steep_profile = Arc::clone(steep_profile);
    let before = Arc::strong_count(&steep_profile);
    assert!(matches!(
        third.bind_with_screen_icc(context.clone(), &refused),
        Err(X11GpuBindRefusal {
            error: X11GpuOutputError::Packing(VulkanDmaBufError::IccPreparation(
                PresentationError::Unsupported(_)
            )),
            ..
        })
    ));
    assert_eq!(
        Arc::strong_count(&steep_profile),
        before,
        "the refusal retains no policy owner; the discovery keeps its profile"
    );

    send_preparation(&mut server, next + 1);
    let fourth = prepare(&worker, window);
    let target = fourth.target();
    assert_eq!(target.format(), VulkanDmaBufFormat::Bgra8888);
    let legacy = X11GpuOutput::with_queue(
        context.clone(),
        refusing_queue(FrameQueueMode::Fifo),
        worker.clone(),
        target.selection(),
        target.format(),
        None,
    )
    .unwrap();
    let mut untracked = legacy.submit(frame(), 0, schedule()).unwrap();
    assert!(pump(&context, || untracked.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut untracked)));
    assert!(
        legacy.present_progress(0).is_none(),
        "explicit selection construction keeps the untracked write chain"
    );
    drop(fourth);
}

#[test]
fn screen_profile_rereads_observe_read_and_observe_again_on_the_live_subscription() {
    let (worker, mut server, window) = fake_worker();
    let mut next = send_preparation(&mut server, 2);
    let prepared = prepare(&worker, window);
    server.send(&reply_packet(next, 0, &words(&[ICC_ATOM]), &[]));
    server.send(&property_reply(next + 1, None, 0));
    server.send(&attributes_reply(next + 2, PROPERTY_CHANGED_BIT));
    next += 3;
    let subscription = match wait(
        &mut worker
            .submit(X11Operation::SubscribeScreenIccProfile)
            .unwrap(),
    ) {
        Ok(X11OperationResult::ScreenIccSubscribed {
            state: X11ScreenIccState::Absent,
            subscription: Some(subscription),
        }) => subscription,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(subscription.root().id(), FAKE_ROOT);
    let reread = |subscription: X11ScreenIccSubscription, event: X11Event| {
        wait(&mut Box::pin(
            prepared.reread_screen_icc(subscription, event),
        ))
    };

    let srgb = srgb_bytes();
    written(&mut server);
    server.send(&property_reply(next, Some((PREDEFINED_CARDINAL, &srgb)), 0));
    next += 1;
    assert!(matches!(
        reread(subscription, change(FAKE_ROOT, ICC_ATOM, false)),
        Ok(X11ScreenIccState::Parsed(_))
    ));
    assert_eq!(
        written(&mut server).len(),
        24,
        "exactly one GetProperty reread was written"
    );
    for event in [
        change(FAKE_ROOT, ICC_ATOM, true),
        change(FAKE_ROOT, OTHER_ATOM, false),
        change(FAKE_ROOT + 1, ICC_ATOM, false),
    ] {
        assert!(matches!(
            reread(subscription, event),
            Err(X11IccChangeRefusal {
                error: X11GpuOutputError::Unqualified,
                ..
            })
        ));
    }
    assert!(
        written(&mut server).is_empty(),
        "unqualified events read nothing"
    );
    let rejected = [1u8, 2, 3];
    let cases: [(Option<(u32, &[u8])>, u32); 4] = [
        (None, 0),
        (Some((PREDEFINED_STRING, &srgb)), 0),
        (Some((PREDEFINED_CARDINAL, &rejected)), 0),
        (Some((PREDEFINED_CARDINAL, &srgb)), 4),
    ];
    let mut states = Vec::new();
    for (property, after) in cases {
        server.send(&property_reply(next, property, after));
        next += 1;
        states.push(reread(subscription, change(FAKE_ROOT, ICC_ATOM, false)).unwrap());
    }
    assert!(matches!(
        states.as_slice(),
        [
            X11ScreenIccState::Absent,
            X11ScreenIccState::UnsupportedProperty,
            X11ScreenIccState::ProfileRejected(_),
            X11ScreenIccState::Incomplete,
        ]
    ));

    written(&mut server);
    let mut staged =
        Box::pin(prepared.reread_screen_icc(subscription, change(FAKE_ROOT, ICC_ATOM, false)));
    let (_, waker) = crate::hex_a4_support::counting_waker();
    let deadline = Instant::now() + REQUEST_WAIT;
    let mut request = Vec::new();
    while request.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the reread never reached its read"
        );
        assert!(crate::hex_a4_support::poll_once(&mut staged, &waker).is_pending());
        std::thread::sleep(POLL_STEP);
        request = written(&mut server);
    }
    assert_eq!(request.len(), 24, "the read is running on the worker");
    let mut retire = worker
        .submit(X11Operation::UnsubscribeScreenIccProfile(subscription))
        .unwrap();
    server.send(&property_reply(next, Some((PREDEFINED_CARDINAL, &srgb)), 0));
    server.send(&attributes_reply(next + 1, PROPERTY_CHANGED_BIT));
    assert!(matches!(
        wait(&mut retire),
        Ok(X11OperationResult::ScreenIccUnsubscribed)
    ));
    assert!(
        matches!(
            wait(&mut staged),
            Err(X11IccChangeRefusal {
                error: X11GpuOutputError::Unqualified,
                ..
            })
        ),
        "a subscription retired during the read fails the second observation"
    );
    assert_eq!(
        written(&mut server).len(),
        8,
        "only the retirement's attribute query followed the single read"
    );
    assert!(matches!(
        reread(subscription, change(FAKE_ROOT, ICC_ATOM, false)),
        Err(X11IccChangeRefusal {
            error: X11GpuOutputError::Unqualified,
            ..
        })
    ));
    assert!(
        written(&mut server).is_empty(),
        "a retired token reads nothing"
    );
}
