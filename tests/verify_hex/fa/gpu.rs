//! Module: hex_toolkit.tests.verify_hex.fa.gpu
//! Purpose: Verify that refused prepared GPU bindings return their qualified setup for a retry,
//! that parsed-profile bindings share the discovered profile and leave refused ones untouched,
//! and that screen-profile rereads refuse foreign events before any worker job.
//! Created: 2026-12-02
//! Architecture: A worker over the scripted FakeServer answers the PrepareDri3Output, ICC atom,
//! GetProperty and window-attribute requests with the same replies the a4 prepared tests use;
//! no DRI3 import, GPU device or udmabuf is touched, since binding only builds local state.

use crate::hex_a4_support::wait;
use crate::hex_h03_support::{
    FAKE_ROOT, FakeServer, FakeSetup, WINDOW_GEOMETRY, reply_packet, setup_reply, words,
};
use crate::hex_h04_support::{IccCurveSpec, SRGB_D50_PRIMARIES, icc_bytes, srgb_parametric_curve};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufError, VulkanDmaBufIccOutput};
use hex_toolkit::x11::{
    X11Event, X11EventKind, X11EventMask, X11PropertyState, X11ScreenIccState,
    X11ScreenIccSubscription, X11Window,
};
use hex_toolkit::x11_output::{
    X11GpuBindRefusal, X11GpuOutput, X11GpuOutputError, X11GpuPreparedOutput, X11IccChangeRefusal,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::io::Read;
use std::sync::Arc;

const DRI3_OPCODE: u8 = 150;
const PRESENT_OPCODE: u8 = 151;
const ICC_ATOM: u32 = 0x60;
const OTHER_ATOM: u32 = 0x61;
const PREDEFINED_CARDINAL: u32 = 6;
const FORMAT_BYTES: u8 = 8;
const PROPERTY_CHANGED_BIT: u32 = 1 << 22;
/// Bytes of one GetProperty request.
const GET_PROPERTY_BYTES: usize = 24;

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

fn parsed(state: &X11ScreenIccState) -> Arc<hex_toolkit::icc::IccProfile> {
    match state {
        X11ScreenIccState::Parsed(profile) => Arc::clone(profile),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn refused_prepared_bindings_return_their_setup_and_a_retry_binds_it() {
    let context = MainContext::new();
    let (worker, mut server, window) = fake_worker();
    send_preparation(&mut server, 2);
    let prepared = prepare(&worker, window);
    written(&mut server);
    let target = prepared.target();
    let refusal = match prepared.bind_with_screen_icc(context.clone(), &X11ScreenIccState::Absent) {
        Err(refusal) => refusal,
        Ok(_) => panic!("an absent profile cannot bind"),
    };
    let X11GpuBindRefusal { error, prepared } = refusal;
    assert!(matches!(error, X11GpuOutputError::Unqualified));
    assert_eq!(
        prepared.target().selection().event_id(),
        target.selection().event_id(),
        "the same qualified setup comes back"
    );
    let steep = X11ScreenIccState::Parsed(Arc::new(
        hex_toolkit::icc::IccProfile::parse(&steep_bytes()).unwrap(),
    ));
    let steep_profile = parsed(&steep);
    let owners = Arc::strong_count(&steep_profile);
    let refusal = match prepared.bind_with_screen_icc(context.clone(), &steep) {
        Err(refusal) => refusal,
        Ok(_) => panic!("a steep curve cannot be packed"),
    };
    assert!(matches!(
        refusal.error,
        X11GpuOutputError::Packing(VulkanDmaBufError::IccPreparation(_))
    ));
    assert_eq!(
        Arc::strong_count(&steep_profile),
        owners,
        "the refused discovery keeps its profile; no policy owner remains"
    );
    let retried = refusal.prepared.bind(context.clone()).unwrap();
    assert_eq!(
        retried.queue_mode(),
        FrameQueueMode::Fifo,
        "the retry binds normally"
    );
    assert!(
        written(&mut server).is_empty(),
        "refusals and the retry send no native request"
    );
    retried.request_shutdown();
}

#[test]
fn parsed_profile_bindings_share_the_discovery_and_caller_policies_stay_owned() {
    let context = MainContext::new();
    let (worker, mut server, window) = fake_worker();
    let next = send_preparation(&mut server, 2);
    let first = prepare(&worker, window);
    let srgb = X11ScreenIccState::Parsed(Arc::new(
        hex_toolkit::icc::IccProfile::parse(&srgb_bytes()).unwrap(),
    ));
    let profile = parsed(&srgb);
    let discovered = Arc::strong_count(&profile);
    let bound = first.bind_with_screen_icc(context.clone(), &srgb).unwrap();
    assert!(
        Arc::strong_count(&profile) > discovered,
        "the output policy shares the discovered profile"
    );
    assert!(
        matches!(srgb, X11ScreenIccState::Parsed(_)),
        "the change bundle stays intact"
    );
    let policy = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let next = send_preparation(&mut server, next);
    let second = prepare(&worker, window);
    let forwarded = second.bind_with_icc(context.clone(), &policy).unwrap();
    let with_policy = Arc::strong_count(&profile);
    drop(forwarded);
    drop(bound);
    assert!(
        Arc::strong_count(&profile) < with_policy,
        "dropped outputs release the profile"
    );
    send_preparation(&mut server, next);
    let third = prepare(&worker, window);
    let again = third.bind_with_icc(context, &policy).unwrap();
    drop(again);
    drop(policy);
    assert_eq!(
        Arc::strong_count(&profile),
        discovered,
        "the caller's policy was borrowed, never consumed"
    );
}

/// Subscribe on a prepared worker: ICC atom, absent property, attributes with the bit set.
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

#[test]
fn profile_rereads_refuse_foreign_events_before_any_job_and_return_them() {
    let (worker, mut server, window) = fake_worker();
    let next = send_preparation(&mut server, 2);
    let prepared = prepare(&worker, window);
    let (subscription, next) = subscribed(&worker, &mut server, next);
    let reread = |event: X11Event| {
        wait(&mut Box::pin(
            prepared.reread_screen_icc(subscription, event),
        ))
    };
    written(&mut server);
    let srgb = srgb_bytes();
    server.send(&property_reply(next, Some(&srgb)));
    let qualified = change(FAKE_ROOT, ICC_ATOM, false);
    assert!(matches!(
        reread(qualified.clone()),
        Ok(X11ScreenIccState::Parsed(_))
    ));
    assert_eq!(
        written(&mut server).len(),
        GET_PROPERTY_BYTES,
        "exactly one read"
    );
    let destroyed = X11Event {
        sequence: Some(0),
        synthetic: false,
        kind: X11EventKind::Destroy {
            event_window: FAKE_ROOT,
            window: FAKE_ROOT,
        },
    };
    let foreign = [
        change(FAKE_ROOT, ICC_ATOM, true),
        change(FAKE_ROOT, OTHER_ATOM, false),
        change(FAKE_ROOT + 1, ICC_ATOM, false),
        destroyed,
    ];
    for event in foreign {
        match reread(event.clone()) {
            Err(X11IccChangeRefusal {
                error: X11GpuOutputError::Unqualified,
                subscription: returned,
                event: original,
            }) => {
                assert_eq!(returned, subscription, "the target token comes back");
                assert_eq!(original, event, "the original event comes back");
            }
            other => panic!("{event:?}: {other:?}"),
        }
    }
    assert!(
        written(&mut server).is_empty(),
        "foreign events read nothing"
    );
    drop(server);
    match reread(qualified.clone()) {
        Err(refusal) => {
            assert!(
                !matches!(refusal.error, X11GpuOutputError::Unqualified),
                "a qualified event reaches the worker and fails there: {:?}",
                refusal.error
            );
            assert_eq!(
                refusal.event, qualified,
                "the failed reread returns its event"
            );
        }
        Ok(state) => panic!("a lost server cannot answer: {state:?}"),
    }
    assert!(
        matches!(
            reread(change(FAKE_ROOT, OTHER_ATOM, false)),
            Err(X11IccChangeRefusal {
                error: X11GpuOutputError::Unqualified,
                ..
            })
        ),
        "foreign events are still refused locally, before any worker job"
    );
}
