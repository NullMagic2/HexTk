//! Module: hex_toolkit.tests.verify_hex.h03b.dri3_life
//! Purpose: Prove DRI3 modifier queries and DRI3/Present preparation against a scripted server
//! that advertises both extensions: negotiation gates, exact request bytes, ordered decoding,
//! root-format choice, selection qualification and terminal failures.
//! Created: 2026-11-25
//! Architecture: Xvfb has no DRI3, so a fake server on a socketpair answers each request with
//! pre-sent replies numbered by request sequence. No descriptor is passed and no device opened.

use crate::hex_h03_support::{
    FAKE_ROOT, FakeServer, FakeSetup, WINDOW_GEOMETRY, error_packet, reply_packet, setup_reply,
    words,
};
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11::{
    X11Connection, X11Error, X11EventMask, X11GpuProtocol, X11GpuProtocolVersion,
    X11PresentEventMask, X11Window,
};
use std::io::Read;

const DRI3_OPCODE: u8 = 150;
const PRESENT_OPCODE: u8 = 151;
const DRI3_12: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const GET_MODIFIERS_MINOR: u8 = 6;
const BAD_MATCH: u8 = 8;
const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
const SETUP_VISUAL_RED: usize = 16;
const SETUP_VISUAL_GREEN: usize = 12;
const SETUP_VISUAL_BLUE: usize = 8;

fn extension(opcode: u8) -> Vec<u8> {
    vec![1, opcode, 90, 160]
}

fn modifiers_reply(sequence: u16, window: &[u64], screen: &[u64]) -> Vec<u8> {
    let payload: Vec<u8> = window
        .iter()
        .chain(screen)
        .flat_map(|value| value.to_le_bytes())
        .collect();
    reply_packet(
        sequence,
        0,
        &words(&[window.len() as u32, screen.len() as u32]),
        &payload,
    )
}

/// Fake connection with one created window (request sequence 1).
fn fake_with_window(setup: &[u8]) -> (X11Connection, FakeServer, X11Window) {
    let (connection, server) = FakeServer::connect(setup);
    let mut connection = connection.expect("fake setup");
    let window = connection
        .create_window(WINDOW_GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    (connection, server, window)
}

/// Every request byte written so far, read without blocking past what was sent.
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

fn setup_with_masks(red: u32, green: u32, blue: u32) -> Vec<u8> {
    let mut setup = setup_reply(&FakeSetup::default());
    let length = setup.len();
    for (offset, mask) in [
        (SETUP_VISUAL_RED, red),
        (SETUP_VISUAL_GREEN, green),
        (SETUP_VISUAL_BLUE, blue),
    ] {
        setup[length - offset..length - offset + 4].copy_from_slice(&mask.to_le_bytes());
    }
    setup
}

#[test]
fn modifier_queries_need_dri3_12_and_decode_ordered_lists_until_inconsistent_counts() {
    let (mut connection, mut server, window) =
        fake_with_window(&setup_reply(&FakeSetup::default()));
    assert!(matches!(
        connection.query_dri3_modifiers(window, 24, 32),
        Err(X11Error::Unsupported(_))
    ));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 0]), &[]));
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Dri3, DRI3_12)
            .unwrap(),
        Some(X11GpuProtocolVersion { major: 1, minor: 0 })
    );
    assert!(
        matches!(
            connection.query_dri3_modifiers(window, 24, 32),
            Err(X11Error::Unsupported(_))
        ),
        "a server that negotiates only 1.0 has no modifier query"
    );
    server.send(&reply_packet(4, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 2]), &[]));
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Dri3, DRI3_12)
            .unwrap(),
        Some(DRI3_12)
    );
    let before = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    for (depth, bpp) in [(24, 24), (0, 32), (32, 24), (16, 16)] {
        assert!(
            matches!(
                connection.query_dri3_modifiers(window, depth, bpp),
                Err(X11Error::Unsupported(_))
            ),
            "{depth}/{bpp} is not an advertised pixmap format"
        );
    }
    assert_eq!(
        connection
            .request_serial_snapshot()
            .unwrap()
            .next_sequence(),
        before
    );

    written(&mut server);
    server.send(&modifiers_reply(6, &[MOD_INVALID, 0], &[0, 0, 7]));
    let modifiers = connection.query_dri3_modifiers(window, 24, 32).unwrap();
    assert_eq!(modifiers.window(), &[MOD_INVALID, 0]);
    assert_eq!(
        modifiers.screen(),
        &[0, 0, 7],
        "duplicates and order are kept"
    );
    let request = written(&mut server);
    let mut expected = vec![DRI3_OPCODE, GET_MODIFIERS_MINOR, 3, 0];
    expected.extend(window.id().to_le_bytes());
    expected.extend([24, 32, 0, 0]);
    assert_eq!(
        request, expected,
        "exact 12-byte GetSupportedModifiers request"
    );
    server.send(&modifiers_reply(7, &[], &[]));
    let empty = connection.query_dri3_modifiers(window, 24, 32).unwrap();
    assert!(empty.window().is_empty() && empty.screen().is_empty());
    let mut short = modifiers_reply(8, &[1], &[]);
    short.truncate(32);
    short[4..8].copy_from_slice(&0u32.to_le_bytes());
    server.send(&short);
    assert!(matches!(
        connection.query_dri3_modifiers(window, 24, 32),
        Err(X11Error::Invalid(_))
    ));
    assert!(
        connection.is_closed(),
        "inconsistent counts close the transport"
    );
    assert!(matches!(
        connection.query_dri3_modifiers(window, 24, 32),
        Err(X11Error::Closed | X11Error::Unsupported(_))
    ));

    let (mut overflow, mut server, window) = fake_with_window(&setup_reply(&FakeSetup::default()));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &[]));
    overflow
        .query_gpu_protocol(X11GpuProtocol::Dri3, DRI3_12)
        .unwrap();
    server.send(&reply_packet(4, 0, &words(&[u32::MAX, u32::MAX]), &[]));
    assert!(matches!(
        overflow.query_dri3_modifiers(window, 24, 32),
        Err(X11Error::Invalid(_))
    ));
    assert!(overflow.is_closed());
    let (mut destroyed, _server, window) = fake_with_window(&setup_reply(&FakeSetup::default()));
    destroyed.destroy_window(window).unwrap();
    assert!(matches!(
        destroyed.query_dri3_modifiers(window, 24, 32),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn preparation_chooses_the_root_storage_negotiates_both_protocols_and_qualifies_selection() {
    let (mut connection, mut server, window) =
        fake_with_window(&setup_reply(&FakeSetup::default()));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(4, 0, &extension(PRESENT_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 0]), &[]));
    server.send(&reply_packet(7, 2, &words(&[FAKE_ROOT]), &[]));
    let target = connection.prepare_dri3_output(window).unwrap();
    assert_eq!(
        target.format(),
        VulkanDmaBufFormat::Bgra8888,
        "0xff0000 red is BGRA storage"
    );
    assert_eq!(target.window(), window);
    let selection = target.selection();
    assert!(selection.mask().contains(X11PresentEventMask::COMPLETE));
    assert!(selection.mask().contains(X11PresentEventMask::IDLE));
    let written_bytes = written(&mut server);
    let select = &written_bytes[written_bytes.len() - 20..written_bytes.len() - 4];
    assert_eq!(
        &select[..4],
        &[PRESENT_OPCODE, 3, 4, 0],
        "PresentSelectInput header"
    );
    assert_eq!(&select[4..8], &selection.event_id().to_le_bytes());
    assert_eq!(&select[8..12], &window.id().to_le_bytes());
    connection.deselect_present_events(selection).unwrap();

    let (mut rejected, mut server, window) = fake_with_window(&setup_reply(&FakeSetup::default()));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(4, 0, &extension(PRESENT_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 0]), &[]));
    server.send(&error_packet(BAD_MATCH, 6, window.id(), PRESENT_OPCODE));
    server.send(&reply_packet(7, 2, &words(&[FAKE_ROOT]), &[]));
    assert!(matches!(
        rejected.prepare_dri3_output(window),
        Err(X11Error::ServerRequest(error)) if error.code == BAD_MATCH
    ));
    assert!(
        !rejected.is_closed(),
        "a rejected selection is an ordinary server error"
    );
    let retry = rejected
        .select_present_events(window, X11PresentEventMask::COMPLETE)
        .unwrap();
    assert_eq!(
        retry.window(),
        window,
        "the rejected selection released its local slot"
    );

    let (mut rgba, mut server, window) =
        fake_with_window(&setup_with_masks(0xff, 0xff00, 0xff_0000));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(4, 0, &extension(PRESENT_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 0]), &[]));
    server.send(&reply_packet(7, 2, &words(&[FAKE_ROOT]), &[]));
    assert_eq!(
        rgba.prepare_dri3_output(window).unwrap().format(),
        VulkanDmaBufFormat::Rgba8888
    );

    let (mut odd, _server, window) = fake_with_window(&setup_with_masks(0xff_0000, 0xff, 0xff00));
    let before = odd.request_serial_snapshot().unwrap().next_sequence();
    assert!(matches!(
        odd.prepare_dri3_output(window),
        Err(X11Error::Unsupported(_))
    ));
    assert_eq!(
        odd.request_serial_snapshot().unwrap().next_sequence(),
        before,
        "an unsupported root format is refused before any discovery"
    );

    let (mut no_present, mut server, window) =
        fake_with_window(&setup_reply(&FakeSetup::default()));
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(4, 0, &[0, 0, 0, 0], &[]));
    assert!(matches!(
        no_present.prepare_dri3_output(window),
        Err(X11Error::Unsupported(_))
    ));
    server.send(&modifiers_reply(5, &[3], &[]));
    assert_eq!(
        no_present
            .query_dri3_modifiers(window, 24, 32)
            .unwrap()
            .window(),
        &[3],
        "the completed DRI3 negotiation survives the missing Present"
    );
    assert!(matches!(
        no_present.select_present_events(window, X11PresentEventMask::COMPLETE),
        Err(X11Error::Unsupported(_))
    ));
}

/// Replies for one PrepareDri3Output starting at the given request sequence.
fn send_preparation(server: &mut FakeServer, first: u16) {
    server.send(&reply_packet(first, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(first + 1, 0, &words(&[1, 2]), &[]));
    server.send(&reply_packet(first + 2, 0, &extension(PRESENT_OPCODE), &[]));
    server.send(&reply_packet(first + 3, 0, &words(&[1, 0]), &[]));
    server.send(&reply_packet(first + 5, 2, &words(&[FAKE_ROOT]), &[]));
}

#[test]
fn worker_preparation_binds_tracked_outputs_and_refuses_unqualified_screen_profiles() {
    use crate::hex_h03b_support::wait;
    use hex_toolkit::context::MainContext;
    use hex_toolkit::x11::{X11PresentMscSchedule, X11ScreenIccState};
    use hex_toolkit::x11_output::{X11GpuOutput, X11GpuOutputError};
    use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker, X11WorkerError};

    let (connection, mut server, window) = fake_with_window(&setup_reply(&FakeSetup::default()));
    let worker = X11Worker::from_connection(connection).unwrap();
    send_preparation(&mut server, 2);
    let prepared = wait(&mut Box::pin(X11GpuOutput::prepare_window(
        worker.clone(),
        window,
    )))
    .unwrap();
    let target = prepared.target();
    assert_eq!(
        (target.window(), target.format()),
        (window, VulkanDmaBufFormat::Bgra8888)
    );
    server.send(&modifiers_reply(8, &[5, 6], &[6]));
    match wait(
        &mut worker
            .submit(X11Operation::QueryDri3Modifiers {
                window,
                depth: 24,
                bits_per_pixel: 32,
            })
            .unwrap(),
    ) {
        Ok(X11OperationResult::Dri3ModifiersQueried(modifiers)) => {
            assert_eq!(
                (modifiers.window(), modifiers.screen()),
                (&[5, 6][..], &[6][..])
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    server.send(&reply_packet(9, 0, &words(&[0]), &[]));
    let discovery = wait(&mut Box::pin(prepared.read_screen_icc())).unwrap();
    assert!(
        matches!(discovery, X11ScreenIccState::Absent),
        "no ICC atom on the root"
    );
    let context = MainContext::new();
    assert!(matches!(
        prepared.bind_with_screen_icc(context.clone(), &discovery),
        Err(hex_toolkit::x11_output::X11GpuBindRefusal {
            error: X11GpuOutputError::Unqualified,
            ..
        })
    ));

    send_preparation(&mut server, 10);
    let second = wait(&mut Box::pin(X11GpuOutput::prepare_window(
        worker.clone(),
        window,
    )))
    .unwrap();
    assert_ne!(
        second.target().selection().event_id(),
        target.selection().event_id(),
        "each preparation qualifies a fresh selection"
    );
    let output = second.bind(context).unwrap();
    let schedule = X11PresentMscSchedule::new(0, 0, 0).unwrap();
    let scene = std::sync::Arc::new(crate::hex_h04_support::scene(
        1,
        1,
        crate::hex_h04_support::BLUE,
        hex_toolkit::vector_render::VectorCoverage::Center,
        &[],
    ));
    assert!(
        matches!(
            output.submit(scene, 0, schedule),
            Err(X11GpuOutputError::PresentSerialOrder)
        ),
        "prepared bindings track Present histories by default"
    );
    assert_eq!(output.unfinished(), 0);
    output.request_shutdown();

    server.send(&reply_packet(16, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(17, 0, &words(&[1, 0]), &[]));
    match wait(&mut Box::pin(X11GpuOutput::prepare_window(
        worker.clone(),
        window,
    ))) {
        Err(X11GpuOutputError::Native {
            error: X11WorkerError::Connection(error),
            ..
        }) => {
            assert!(
                matches!(*error, X11Error::Unsupported(_)),
                "DRI3 1.0 cannot prepare"
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    let queued = worker
        .submit(X11Operation::PrepareDri3Output(window))
        .unwrap();
    worker.request_shutdown();
    match wait(&mut { queued }) {
        Err(X11WorkerError::Closed) | Ok(_) | Err(X11WorkerError::Connection(_)) => {}
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        wait(&mut Box::pin(X11GpuOutput::prepare_window(worker, window))),
        Err(X11GpuOutputError::Native {
            error: X11WorkerError::Closed,
            ..
        })
    ));
}
