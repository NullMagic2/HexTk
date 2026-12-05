//! Module: hex_toolkit.tests.verify_hex.fl.x11_gpu
//! Purpose: Prove the reported GPU protocol query, DRI3 modifier query and tiled image upload:
//! the extension observation, written requests, negotiated versions, decoded lists and exact
//! upload progress survive policy, framing, list-limit and socket failures.
//! Created: 2026-12-02
//! Architecture: Present negotiation and a complete upload run on the runner's Xvfb. DRI3,
//! malformed replies and a peer that stops reading mid-upload use the scripted fake server; its
//! upload peer is a thread that answers the target queries, reads three tiles and shuts down.

use crate::hex_h03_support::{FakeServer, reply_packet, words};
use crate::hex_h03b_support::{connect, window};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::x11::report::MAX_X11_DRI3_MODIFIERS;
use hex_toolkit::x11::{
    MAX_X11_IMAGE_REQUEST_BYTES, X11Connection, X11Error, X11EventMask, X11GpuProtocol,
    X11GpuProtocolVersion, X11ImagePosition, X11ReportStage, X11Window, X11WindowGeometry,
};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

const DRI3_OPCODE: u8 = 150;
const OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const DRI3_10: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 0 };
const PUT_IMAGE: u8 = 72;
const PUT_IMAGE_HEADER: u64 = 24;
const FAKE_ROOT: u32 = 0x0000_0100;
const FAKE_VISUAL: u32 = 0x0000_0021;
const FAKE_COLORMAP: u32 = 0x0000_0020;
const FAKE_DEPTH: u8 = 24;
const INPUT_OUTPUT: u16 = 1;
const UPLOAD_SIDE: u32 = 1024;
const PIXEL_BYTES: u64 = 4;
const READ_TILES: u32 = 3;
const SMALL: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 32,
    height: 24,
};
const OPAQUE: RgbaPixel = RgbaPixel {
    red: 10,
    green: 20,
    blue: 30,
    alpha: 255,
};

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

fn fake_with_window() -> (X11Connection, FakeServer, X11Window) {
    let (mut connection, server) = FakeServer::open();
    let window = connection
        .create_window(SMALL, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    (connection, server, window)
}

#[test]
fn gpu_query_reports_keep_extension_request_and_version_through_failures() {
    let mut connection = connect();
    let report = connection.query_gpu_protocol_reported(X11GpuProtocol::Present, OFFER);
    assert!(report.failure.is_none());
    assert_eq!(
        (report.protocol, report.offered),
        (X11GpuProtocol::Present, OFFER)
    );
    let opcode = report
        .extension
        .expect("observed")
        .expect("Xvfb advertises Present");
    let request = report.request.expect("QueryVersion written");
    assert_eq!(request.opcode, opcode);
    let negotiated = report.negotiated.expect("negotiated");
    assert_eq!(negotiated.major, 1);
    assert!(negotiated.minor <= OFFER.minor);
    let absent = connection.query_gpu_protocol_reported(X11GpuProtocol::Dri3, OFFER);
    assert_eq!(
        absent.extension,
        Some(None),
        "absence is an observation, not an error"
    );
    assert!(absent.request.is_none() && absent.negotiated.is_none() && absent.failure.is_none());
    let before = connection.request_serial_snapshot().unwrap();
    let refused = connection.query_gpu_protocol_reported(
        X11GpuProtocol::Present,
        X11GpuProtocolVersion { major: 2, minor: 0 },
    );
    assert_eq!(refused.failure.unwrap().stage, X11ReportStage::Validation);
    assert!(refused.extension.is_none());
    assert_eq!(connection.request_serial_snapshot().unwrap(), before);

    let (mut fake, mut server, _) = fake_with_window();
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 2]), &words(&[0])));
    let report = fake.query_gpu_protocol_reported(X11GpuProtocol::Dri3, OFFER);
    assert_eq!(report.extension, Some(Some(DRI3_OPCODE)));
    assert_eq!(report.request.map(|request| request.sequence), Some(3));
    assert!(report.negotiated.is_none());
    let failure = report.failure.expect("malformed version reply");
    assert_eq!(failure.stage, X11ReportStage::Query);
    assert!(matches!(failure.error, X11Error::Invalid(_)));
    assert!(fake.is_closed(), "malformed framing closes transport");
    let closed = fake.query_gpu_protocol_reported(X11GpuProtocol::Dri3, OFFER);
    assert_eq!(closed.failure.unwrap().stage, X11ReportStage::Read);
}

#[test]
fn dri3_modifier_reports_keep_format_version_request_and_lists_across_refusals() {
    let (mut connection, mut server, window) = fake_with_window();
    server.send(&reply_packet(2, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 0]), &[]));
    connection
        .query_gpu_protocol(X11GpuProtocol::Dri3, OFFER)
        .unwrap();
    let report = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert_eq!((report.depth, report.bits_per_pixel), (24, 32));
    assert_eq!(
        report.negotiated,
        Some(DRI3_10),
        "the too-old negotiation is kept"
    );
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Validation);
    assert!(report.request.is_none());

    server.send(&reply_packet(4, 0, &extension(DRI3_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 2]), &[]));
    connection
        .query_gpu_protocol(X11GpuProtocol::Dri3, OFFER)
        .unwrap();
    server.send(&modifiers_reply(6, &[7, 0], &[9]));
    let report = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert!(report.failure.is_none());
    assert_eq!(report.window, window);
    assert_eq!(report.negotiated, Some(OFFER));
    let request = report.request.unwrap();
    assert_eq!((request.sequence, request.opcode), (6, DRI3_OPCODE));
    let modifiers = report.modifiers.unwrap();
    assert_eq!(
        (modifiers.window(), modifiers.screen()),
        (&[7, 0][..], &[9][..])
    );

    let long: Vec<u64> = (0..=MAX_X11_DRI3_MODIFIERS as u64).collect();
    server.send(&modifiers_reply(7, &long, &[]));
    let report = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert_eq!(report.request.map(|request| request.sequence), Some(7));
    let failure = report.failure.expect("over-long list refused");
    assert_eq!(failure.stage, X11ReportStage::Query);
    assert!(matches!(failure.error, X11Error::Limit(_)));
    assert!(report.modifiers.is_none());
    assert!(
        !connection.is_closed(),
        "a well-framed over-long list leaves transport open"
    );
    let exact: Vec<u64> = (0..MAX_X11_DRI3_MODIFIERS as u64).collect();
    server.send(&modifiers_reply(8, &[], &exact));
    let report = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert_eq!(
        report.modifiers.unwrap().screen().len(),
        MAX_X11_DRI3_MODIFIERS
    );
    server.send(&modifiers_reply(9, &long, &long));
    assert!(
        matches!(
            connection.query_dri3_modifiers(window, 24, 32),
            Err(X11Error::Limit(_))
        ),
        "the plain query refuses the same lists"
    );
    let mut broken = modifiers_reply(10, &[1], &[]);
    broken.truncate(32);
    broken[4..8].copy_from_slice(&0u32.to_le_bytes());
    server.send(&broken);
    let report = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert_eq!(report.request.map(|request| request.sequence), Some(10));
    assert_eq!(
        report.negotiated,
        Some(OFFER),
        "the negotiation stays owned by the report"
    );
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Query);
    assert!(
        connection.is_closed(),
        "inconsistent counts close transport"
    );
    let closed = connection.query_dri3_modifiers_reported(window, 24, 32);
    assert!(matches!(closed.failure.unwrap().error, X11Error::Closed));
    assert!(closed.request.is_none());
}

#[test]
fn completed_uploads_report_every_tile_and_refusals_report_no_progress() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    let (context, _) = connection.create_graphics_context(target).unwrap();
    let surface = CpuSurface::new(PixelDimensions::new(8, 4).unwrap(), OPAQUE).unwrap();
    let progress =
        connection.upload_surface_reported(target, context, &surface, X11ImagePosition::default());
    assert!(progress.is_complete(), "{progress:?}");
    assert_eq!(
        (progress.planned_requests, progress.completed_requests),
        (1, 1)
    );
    assert_eq!(progress.pixels, 32);
    assert_eq!(progress.bytes, PUT_IMAGE_HEADER + 32 * PIXEL_BYTES);
    assert_eq!(progress.last.unwrap().opcode, PUT_IMAGE);
    assert!(connection.synchronize().unwrap().errors.is_empty());

    let mut other = connect();
    let foreign = window(&mut other, X11EventMask::DEFAULT);
    let (foreign_context, _) = other.create_graphics_context(foreign).unwrap();
    let refused = connection.upload_surface_reported(
        target,
        foreign_context,
        &surface,
        X11ImagePosition::default(),
    );
    assert_eq!(refused.failure.unwrap().stage, X11ReportStage::Validation);
    assert_eq!(
        (refused.planned_requests, refused.completed_requests),
        (0, 0)
    );
    assert!(refused.last.is_none() && refused.bytes == 0);
    connection.destroy_window(target).unwrap();
    let destroyed =
        connection.upload_surface_reported(target, context, &surface, X11ImagePosition::default());
    assert!(matches!(
        destroyed.failure.unwrap().error,
        X11Error::InvalidWindow
    ));
}

/// Consume the client's connection setup prefix: 12 fixed bytes plus padded authorization.
fn skip_setup(stream: &mut UnixStream) {
    let mut prefix = [0u8; 12];
    stream.read_exact(&mut prefix).expect("setup prefix");
    let name = usize::from(u16::from_le_bytes([prefix[6], prefix[7]]));
    let data = usize::from(u16::from_le_bytes([prefix[8], prefix[9]]));
    let mut rest = vec![0u8; name.next_multiple_of(4) + data.next_multiple_of(4)];
    stream.read_exact(&mut rest).expect("setup authorization");
}

fn read_request(stream: &mut UnixStream) -> Vec<u8> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).expect("request header");
    let length = usize::from(u16::from_le_bytes([header[2], header[3]])) * 4;
    let mut body = vec![0u8; length - 4];
    stream.read_exact(&mut body).expect("request body");
    let mut request = header.to_vec();
    request.extend(body);
    request
}

fn attributes_reply(sequence: u16) -> Vec<u8> {
    let mut tail = FAKE_VISUAL.to_le_bytes().to_vec();
    tail.extend(INPUT_OUTPUT.to_le_bytes());
    tail.extend([0, 0]);
    tail.extend([0u8; 8]);
    tail.extend([0, 1, 0, 0]);
    tail.extend(FAKE_COLORMAP.to_le_bytes());
    reply_packet(sequence, 0, &tail, &[0u8; 12])
}

fn geometry_reply(sequence: u16) -> Vec<u8> {
    let mut tail = FAKE_ROOT.to_le_bytes().to_vec();
    for value in [0u16, 0, SMALL.width, SMALL.height, 0] {
        tail.extend(value.to_le_bytes());
    }
    reply_packet(sequence, FAKE_DEPTH, &tail, &[])
}

#[test]
fn an_upload_cut_by_the_peer_reports_exactly_the_fully_written_tiles() {
    let (mut connection, server, target) = fake_with_window();
    let mut far = server.stream.try_clone().unwrap();
    let peer = std::thread::spawn(move || {
        skip_setup(&mut far);
        read_request(&mut far);
        read_request(&mut far);
        far.write_all(&attributes_reply(2)).unwrap();
        read_request(&mut far);
        far.write_all(&geometry_reply(3)).unwrap();
        read_request(&mut far);
        for _ in 0..READ_TILES {
            assert_eq!(read_request(&mut far)[0], PUT_IMAGE);
        }
        far.shutdown(Shutdown::Read).unwrap();
    });
    let (context, _) = connection.create_graphics_context(target).unwrap();
    let side = PixelDimensions::new(UPLOAD_SIDE, UPLOAD_SIDE).unwrap();
    let surface = CpuSurface::new(side, OPAQUE).unwrap();
    let progress =
        connection.upload_surface_reported(target, context, &surface, X11ImagePosition::default());
    peer.join().unwrap();
    let failure = progress.failure.as_ref().expect("the peer stopped reading");
    assert_eq!(failure.stage, X11ReportStage::Write);
    assert!(matches!(failure.error, X11Error::Io(_)));
    assert!(progress.planned_requests > READ_TILES + 1);
    assert_eq!(
        progress.completed_requests, READ_TILES,
        "a tile larger than the socket buffer cannot complete unread"
    );
    let stride = u64::from(UPLOAD_SIDE) * PIXEL_BYTES;
    let tile_rows = (MAX_X11_IMAGE_REQUEST_BYTES as u64 - PUT_IMAGE_HEADER) / stride;
    assert_eq!(
        u64::from(progress.planned_requests),
        u64::from(UPLOAD_SIDE).div_ceil(tile_rows)
    );
    let tile_pixels = u64::from(UPLOAD_SIDE) * tile_rows;
    assert_eq!(progress.pixels, u64::from(READ_TILES) * tile_pixels);
    assert_eq!(
        progress.bytes,
        u64::from(READ_TILES) * (PUT_IMAGE_HEADER + tile_pixels * PIXEL_BYTES)
    );
    assert_eq!(progress.last.unwrap().sequence, 4 + u64::from(READ_TILES));
    assert!(!progress.is_complete());
    assert!(
        connection.is_closed(),
        "a partial tile write closes transport"
    );
    drop(server);
}
