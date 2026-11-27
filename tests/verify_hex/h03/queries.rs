//! Module: hex_toolkit.tests.verify_hex.h03.queries
//! Purpose: Prove keyboard-query correlation over a scripted server and a genuine MappingNotify
//! raised on Xvfb, routed through the input adapter into keyboard mapper invalidation.
//! Created: 2026-11-18
//! Architecture: The fake server interleaves unrelated events with keyboard replies so query
//! correlation and message retention are exact. xmodmap changes the empty keycode 8 for real and
//! a guard restores it, so later scenarios see the original keymap.

use crate::hex_h03_support::{
    EXPOSE_CODE, FAKE_MAX_KEYCODE, FAKE_MIN_KEYCODE, FakeServer, NATIVE_WAIT, POLL_STEP, connect,
    event_packet, reply_packet, window, words,
};
use hex_toolkit::PixelRect;
use hex_toolkit::x11::{X11Error, X11EventKind, X11EventMask, X11MappingKind, X11ServerMessage};
use hex_toolkit::x11_input::{
    X11InputAdapter, X11InputRoutingOutcome, X11KeyAction, X11SyntheticInputPolicy,
    X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreKeyPolicy, X11KeyboardError, X11KeyboardMapper, X11KeyboardMappingRequest,
    X11KeyboardRange, X11ModifierMappingRequest,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker, X11WorkerError};
use std::time::Instant;

const KEYSYM_F35: u32 = 0xffe0;
const EMPTY_KEYCODE: u8 = 8;

fn xmodmap(expression: &str) {
    let status = std::process::Command::new("xmodmap")
        .args(["-e", expression])
        .status()
        .expect("run xmodmap");
    assert!(status.success(), "xmodmap {expression} failed");
}

/// Restores the empty keycode 8 on drop.
struct KeymapGuard;

impl Drop for KeymapGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("xmodmap")
            .args(["-e", "keycode 8 ="])
            .status();
    }
}

#[test]
fn keyboard_queries_keep_unrelated_messages_and_report_malformed_replies_typed() {
    let (mut connection, mut server) = FakeServer::open();
    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let query = X11KeyboardMappingRequest::new(range, 38, 2).unwrap();
    server.send(&event_packet(EXPOSE_CODE, 0, 0, &words(&[0x44])));
    server.send(&reply_packet(1, 2, &[], &words(&[0x61, 0x41, 0x62, 0x42])));
    let keymap = connection.get_keyboard_mapping(query).unwrap();
    assert_eq!(keymap.row(39).unwrap(), &[0x62, 0x42]);
    assert!(
        matches!(
            connection.read_message().unwrap(),
            X11ServerMessage::Event(event) if matches!(event.kind, X11EventKind::Expose { window: 0x44, .. })
        ),
        "the unrelated event stays queued in order"
    );

    server.send(&reply_packet(2, 3, &[], &words(&[1, 2, 3, 4])));
    assert!(matches!(
        connection.get_keyboard_mapping(query),
        Err(X11Error::Keyboard(X11KeyboardError::InvalidReply))
    ));
    assert!(
        !connection.is_closed(),
        "a well-framed but inconsistent reply keeps the stream"
    );
    let foreign = X11KeyboardRange::new(9, FAKE_MAX_KEYCODE).unwrap();
    assert!(matches!(
        connection.get_modifier_mapping(X11ModifierMappingRequest::new(foreign)),
        Err(X11Error::Keyboard(X11KeyboardError::InvalidRange))
    ));
    server.send(&reply_packet(3, 1, &[], &[0, 0, 0, 0, 0, 0, 0, 0]));
    let modifiers = connection
        .get_modifier_mapping(X11ModifierMappingRequest::new(range))
        .unwrap();
    assert_eq!(modifiers.keycodes_per_modifier(), 1);
    let mut oversized = reply_packet(4, 2, &[], &[]);
    oversized[4..8].copy_from_slice(&(1u32 << 20).to_le_bytes());
    server.send(&oversized);
    assert!(matches!(
        connection.get_keyboard_mapping(query),
        Err(X11Error::Limit(_))
    ));
    assert!(
        connection.is_closed(),
        "broken framing closes the connection"
    );

    let (fake, mut server) = FakeServer::open();
    let worker = X11Worker::from_connection(fake).unwrap();
    server.send(&reply_packet(1, 2, &[], &words(&[0x61, 0x41, 0x62, 0x42])));
    match crate::hex_h03_support::wait(
        &mut worker
            .submit(X11Operation::GetKeyboardMapping(query))
            .unwrap(),
    ) {
        Ok(X11OperationResult::KeyboardMapped(keymap)) => assert_eq!(keymap.columns(), 2),
        other => panic!("unexpected {other:?}"),
    }
    server.send(&reply_packet(2, 2, &[], &[0; 16]));
    match crate::hex_h03_support::wait(
        &mut worker
            .submit(X11Operation::GetModifierMapping(
                X11ModifierMappingRequest::new(range),
            ))
            .unwrap(),
    ) {
        Ok(X11OperationResult::ModifiersMapped(map)) => assert_eq!(map.keycodes().len(), 16),
        other => panic!("unexpected {other:?}"),
    }
    match crate::hex_h03_support::wait(
        &mut worker
            .submit(X11Operation::GetModifierMapping(
                X11ModifierMappingRequest::new(foreign),
            ))
            .unwrap(),
    ) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(
                *error,
                X11Error::Keyboard(X11KeyboardError::InvalidRange)
            ));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn genuine_mapping_notify_invalidates_mappers_through_the_adapter_until_refresh() {
    let _guard = KeymapGuard;
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    let root = connection.screen().root;
    let keymap = connection.keyboard_mapping().unwrap();
    assert_eq!(keymap.lookup_column(EMPTY_KEYCODE, 0).unwrap(), None);
    let mut mapper =
        X11KeyboardMapper::new(target, root, keymap, X11CoreKeyPolicy::default()).unwrap();
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(
            target,
            X11WindowInputMetadata {
                root,
                eligible: true,
                event_bounds: PixelRect::new(0, 0, 10, 10).unwrap(),
                router_offset_x: 0,
                router_offset_y: 0,
                primary_button: 1,
                synthetic_input: X11SyntheticInputPolicy::Reject,
            },
        )
        .unwrap();

    xmodmap("keycode 8 = F35");
    let deadline = Instant::now() + NATIVE_WAIT;
    let event = loop {
        assert!(Instant::now() < deadline, "no MappingNotify arrived");
        if let Some(X11ServerMessage::Event(event)) = connection.poll_message(POLL_STEP).unwrap() {
            if matches!(event.kind, X11EventKind::MappingChanged(change) if change.kind == X11MappingKind::Keyboard)
            {
                break event;
            }
        }
    };
    assert!(!event.synthetic);
    let X11EventKind::MappingChanged(change) = event.kind else {
        unreachable!()
    };
    assert!(change.first_keycode <= EMPTY_KEYCODE);
    assert!(u16::from(change.first_keycode) + u16::from(change.count) > u16::from(EMPTY_KEYCODE));
    assert_eq!(
        adapter
            .route_with_keyboard(id, target, &event, &mut mapper, Default::default())
            .unwrap(),
        X11InputRoutingOutcome::MappingChanged(change)
    );
    assert!(
        !mapper.validity().keymap_current,
        "the genuine notification invalidated the keymap"
    );
    assert_eq!(
        adapter
            .route_event(id, target, &event, |_| X11KeyAction::Ignore)
            .unwrap(),
        X11InputRoutingOutcome::MappingChanged(change),
        "the plain route surfaces the same observation"
    );
    let refreshed = connection.keyboard_mapping().unwrap();
    assert_eq!(
        refreshed.lookup_column(EMPTY_KEYCODE, 0).unwrap(),
        Some(KEYSYM_F35)
    );
    mapper.replace_keymap(refreshed);
    assert!(mapper.validity().keymap_current);
}
