//! Module: hex_toolkit.tests.verify_hex.h03b.core_life
//! Purpose: Prove core connection lifecycles: GPU protocol renegotiation and terminal failure,
//! every query family after closure, Present renegotiation and focus after window destruction.
//! Created: 2026-11-25
//! Architecture: A scripted fake server on a socketpair answers with exact replies so the
//! failure point is known; the real Xvfb covers Present, focus and ICC behaviour. Each
//! scenario walks one connection from live use through its terminal state.

use crate::hex_h03_support::{
    FakeServer, FakeSetup, GENERIC_EVENT_CODE, reply_packet, setup_reply, words,
};
use crate::hex_h03b_support::{connect, next_event, window};
use hex_toolkit::x11::{
    MAX_X11_SERVER_PAYLOAD_BYTES, X11AtomName, X11CoreWindowOperation, X11Error, X11EventKind,
    X11EventMask, X11FocusDestination, X11FocusRevert, X11FocusTime, X11GpuProtocol,
    X11GpuProtocolVersion, X11ObservedFocus, X11PresentEvent, X11PresentEventMask,
    X11PresentMscSchedule,
};

const OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const EXTENSION_OPCODE: u8 = 140;
const MSC_SERIAL: u32 = 0x0b0b_0b0b;
const BAD_WINDOW: u8 = 3;

fn extension(present: u8, opcode: u8) -> Vec<u8> {
    vec![present, opcode, 90, 160]
}

fn closed(result: Result<impl std::fmt::Debug, X11Error>) -> bool {
    matches!(result, Err(X11Error::Closed))
}

#[test]
fn gpu_protocol_queries_renegotiate_and_close_only_on_malformed_replies() {
    let (mut connection, mut server) = FakeServer::open();
    server.send(&reply_packet(1, 0, &extension(0, 0), &[]));
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Dri3, OFFER)
            .unwrap(),
        None,
        "a negative advertisement is an ordinary answer"
    );
    server.send(&reply_packet(2, 0, &extension(1, EXTENSION_OPCODE), &[]));
    server.send(&reply_packet(3, 0, &words(&[1, 1]), &[]));
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Present, OFFER)
            .unwrap(),
        Some(X11GpuProtocolVersion { major: 1, minor: 1 })
    );
    let before = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    assert!(matches!(
        connection.query_gpu_protocol(
            X11GpuProtocol::Present,
            X11GpuProtocolVersion { major: 2, minor: 0 }
        ),
        Err(X11Error::Unsupported(_))
    ));
    assert_eq!(
        connection
            .request_serial_snapshot()
            .unwrap()
            .next_sequence(),
        before,
        "an unsupported offer is refused before any request"
    );
    server.send(&reply_packet(4, 0, &extension(1, EXTENSION_OPCODE), &[]));
    server.send(&reply_packet(5, 0, &words(&[1, 2]), &[]));
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Present, OFFER)
            .unwrap(),
        Some(OFFER),
        "a second negotiation on the same connection succeeds"
    );
    server.send(&reply_packet(6, 0, &extension(1, EXTENSION_OPCODE), &[]));
    server.send(&reply_packet(7, 0, &words(&[1, 3]), &[]));
    assert!(matches!(
        connection.query_gpu_protocol(X11GpuProtocol::Present, OFFER),
        Err(X11Error::Invalid(_))
    ));
    assert!(
        connection.is_closed(),
        "a version above the offer closes the transport"
    );
    assert!(closed(
        connection.query_gpu_protocol(X11GpuProtocol::Present, OFFER)
    ));

    for (present, opcode, reason) in [
        (2, EXTENSION_OPCODE, "present byte above one"),
        (1, 12, "core opcode for an extension"),
    ] {
        let (mut broken, mut server) = FakeServer::open();
        server.send(&reply_packet(1, 0, &extension(present, opcode), &[]));
        assert!(
            matches!(
                broken.query_gpu_protocol(X11GpuProtocol::Dri3, OFFER),
                Err(X11Error::Invalid(_))
            ),
            "{reason}"
        );
        assert!(broken.is_closed(), "{reason}");
    }
    let (mut padded, mut server) = FakeServer::open();
    server.send(&reply_packet(1, 0, &extension(1, EXTENSION_OPCODE), &[]));
    server.send(&reply_packet(2, 0, &words(&[1, 0]), &[0; 4]));
    assert!(matches!(
        padded.query_gpu_protocol(X11GpuProtocol::Present, OFFER),
        Err(X11Error::Invalid(_))
    ));
    assert!(
        padded.is_closed(),
        "a version reply with extra data closes the transport"
    );
}

#[test]
fn closed_connections_refuse_every_query_family_and_keep_setup_limits() {
    let setup = FakeSetup {
        maximum_request_words: 100,
        ..FakeSetup::default()
    };
    let (connection, mut server) = FakeServer::connect(&setup_reply(&setup));
    let mut connection = connection.unwrap();
    assert_eq!(
        connection.maximum_property_bytes(),
        376,
        "400 wire bytes minus 24, aligned"
    );
    let target = connection
        .create_window(
            crate::hex_h03_support::WINDOW_GEOMETRY,
            X11EventMask::DEFAULT,
        )
        .unwrap()
        .0;
    let mut oversized = vec![GENERIC_EVENT_CODE, EXTENSION_OPCODE, 1, 0];
    oversized.extend(((MAX_X11_SERVER_PAYLOAD_BYTES / 4 + 1) as u32).to_le_bytes());
    oversized.resize(32, 0);
    server.send(&oversized);
    assert!(
        matches!(
            connection.poll_message(std::time::Duration::from_secs(1)),
            Err(X11Error::Limit(_))
        ),
        "an oversized generic event breaks framing"
    );
    assert!(connection.is_closed());
    drop(server);

    let name = X11AtomName::new(b"HEX_H03B_CLOSED".to_vec()).unwrap();
    let mut refusals = Vec::new();
    let mut check = |label: &str, refused: bool| {
        if !refused {
            refusals.push(label.to_owned());
        }
    };
    check(
        "set_input_focus",
        closed(connection.set_input_focus(
            X11FocusDestination::PointerRoot,
            X11FocusRevert::None,
            X11FocusTime::current_time(),
        )),
    );
    check("get_input_focus", closed(connection.get_input_focus()));
    check("synchronize", closed(connection.synchronize()));
    check("modifier_mapping", closed(connection.modifier_mapping()));
    check("keyboard_mapping", closed(connection.keyboard_mapping()));
    check(
        "query_gpu_protocol",
        closed(connection.query_gpu_protocol(X11GpuProtocol::Present, OFFER)),
    );
    check(
        "read_screen_icc_profile",
        closed(connection.read_screen_icc_profile()),
    );
    check(
        "subscribe_screen_icc_profile",
        closed(connection.subscribe_screen_icc_profile()),
    );
    check("intern_atom", closed(connection.intern_atom(&name, false)));
    check(
        "select_present_events",
        connection
            .select_present_events(target, X11PresentEventMask::COMPLETE)
            .is_err(),
    );
    check(
        "query_present_capabilities",
        connection.query_present_capabilities(target).is_err(),
    );
    check("map_window", closed(connection.map_window(target)));
    assert!(refusals.is_empty(), "accepted after close: {refusals:?}");
    assert_eq!(
        connection.maximum_property_bytes(),
        376,
        "the negotiated ceiling is a setup property and survives closure"
    );
    assert_eq!(connection.current_screen_icc_subscription(), None);
}

#[test]
fn present_selections_survive_renegotiation_and_destroyed_windows_refuse_new_work() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    connection
        .query_gpu_protocol(X11GpuProtocol::Present, OFFER)
        .unwrap()
        .expect("Present");
    let selection = connection
        .select_present_events(target, X11PresentEventMask::COMPLETE)
        .unwrap();
    let first = connection.query_present_capabilities(target).unwrap();
    connection
        .query_gpu_protocol(X11GpuProtocol::Present, OFFER)
        .unwrap()
        .expect("renegotiated");
    assert_eq!(
        connection
            .query_present_capabilities(target)
            .unwrap()
            .bits(),
        first.bits(),
        "capabilities are stable across renegotiation"
    );
    let schedule = X11PresentMscSchedule::new(0, 0, 0).unwrap();
    connection
        .notify_present_msc(selection, MSC_SERIAL, schedule)
        .unwrap();
    let mut errors = Vec::new();
    let event = next_event(&mut connection, &mut errors, |event| {
        matches!(event.kind, X11EventKind::Generic(_))
    })
    .expect("CompleteNotify after renegotiation");
    let observation = selection.decode_event(&event).unwrap().expect("decoded");
    assert!(
        matches!(observation.kind, X11PresentEvent::Complete { serial, .. } if serial == MSC_SERIAL)
    );
    let mut wrapper = event.clone();
    wrapper.synthetic = true;
    wrapper.sequence = Some(u16::MAX);
    let kept = selection.decode_event(&wrapper).unwrap().expect("decoded");
    assert_eq!(
        (kept.synthetic, kept.sequence),
        (false, observation.sequence),
        "provenance comes from the original wire header, not the mutable wrapper"
    );
    connection.destroy_window(target).unwrap();
    assert!(matches!(
        connection.select_present_events(target, X11PresentEventMask::IDLE),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        connection.query_present_capabilities(target),
        Err(X11Error::InvalidWindow)
    ));
    assert!(
        selection.decode_event(&event).unwrap().is_some(),
        "decoding stays pure"
    );
    assert!(connection.synchronize().unwrap().errors.is_empty());
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn native_focus_follows_destruction_and_revert_policies_on_the_server() {
    let mut owner = connect();
    let mut observer = connect();
    let parent = window(&mut owner, X11EventMask::STRUCTURE);
    owner.map_window(parent).unwrap();
    let child = owner
        .create_child_output_window(
            parent,
            hex_toolkit::x11::X11WindowGeometry {
                x: 2,
                y: 2,
                width: 10,
                height: 10,
            },
            X11EventMask::DEFAULT,
        )
        .unwrap()
        .0;
    owner.map_window(child).unwrap();
    owner.synchronize().unwrap();
    for (revert, expected_revert) in [
        (X11FocusRevert::Parent, X11FocusRevert::None),
        (X11FocusRevert::PointerRoot, X11FocusRevert::PointerRoot),
    ] {
        owner.map_window(child).unwrap();
        owner.synchronize().unwrap();
        owner
            .set_input_focus(
                X11FocusDestination::Owned(child),
                revert,
                X11FocusTime::current_time(),
            )
            .unwrap();
        let focused = owner.get_input_focus().unwrap();
        assert_eq!(
            focused.focus,
            X11ObservedFocus::Window(owner.peer_window(child.id()).unwrap())
        );
        owner
            .window_core_operation(child, X11CoreWindowOperation::Unmap)
            .unwrap();
        owner.synchronize().unwrap();
        let after = observer.get_input_focus().unwrap();
        let expected_focus = if revert == X11FocusRevert::Parent {
            X11ObservedFocus::Window(observer.peer_window(parent.id()).unwrap())
        } else {
            X11ObservedFocus::PointerRoot
        };
        assert_eq!(
            (after.focus, after.revert_to),
            (expected_focus, expected_revert),
            "{revert:?}"
        );
    }
    owner
        .set_input_focus(
            X11FocusDestination::Owned(parent),
            X11FocusRevert::None,
            X11FocusTime::current_time(),
        )
        .unwrap();
    owner.destroy_window(parent).unwrap();
    assert_eq!(
        observer.get_input_focus().unwrap().focus,
        X11ObservedFocus::None,
        "RevertToNone discards focus when the window dies"
    );
    assert!(matches!(
        owner.set_input_focus(
            X11FocusDestination::Owned(child),
            X11FocusRevert::None,
            X11FocusTime::current_time()
        ),
        Err(X11Error::InvalidWindow) | Ok(_)
    ));
    owner
        .set_input_focus(
            X11FocusDestination::PointerRoot,
            X11FocusRevert::PointerRoot,
            X11FocusTime::current_time(),
        )
        .unwrap();
    assert_eq!(
        owner.get_input_focus().unwrap().focus,
        X11ObservedFocus::PointerRoot
    );
    assert!(
        owner
            .synchronize()
            .unwrap()
            .errors
            .iter()
            .all(|error| error.code == BAD_WINDOW)
    );
}
