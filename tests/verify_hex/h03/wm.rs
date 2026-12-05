//! Module: hex_toolkit.tests.verify_hex.h03.wm
//! Purpose: Prove native window metadata, ICCCM input, Motif, size-hint, control and focus paths.
//! Created: 2026-11-18
//! Architecture: An owner connection writes metadata on its own Xvfb windows; an observer
//! connection reads the resulting properties and, for window controls, plays the window manager
//! by advertising _NET_SUPPORTED and selecting root substructure redirection. Root properties a
//! scenario writes are removed by a guard so later scenarios see a manager-less display.

use crate::hex_h03_support::{
    PREDEFINED_ATOM, PREDEFINED_STRING, PREDEFINED_WM_CLASS, PREDEFINED_WM_HINTS, atom, connect,
    next_event, peer, quiet_events, read_property, root, window,
};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::x11::{
    X11ClientDecoration, X11CloseButtonPolicy, X11Connection, X11DesktopOperation,
    X11DesktopResult, X11Error, X11EventKind, X11EventMask, X11FocusDestination, X11FocusRevert,
    X11FocusTime, X11NormalSizeHints, X11ObservedFocus, X11PropertyData, X11WindowClass,
    X11WindowControl, X11WindowTitle, X11WmInputModel, X11WmStateHint,
};
use std::time::Duration;

const TITLE: &str = "Grüße ☃";
const LATIN1_TITLE: &[u8] = b"Gr\xfc\xdfe ?";
const UTF8_STRING: &str = "UTF8_STRING";
const NET_WM_NAME: &str = "_NET_WM_NAME";
const WM_PROTOCOLS: &str = "WM_PROTOCOLS";
const WM_DELETE_WINDOW: &str = "WM_DELETE_WINDOW";
const WM_TAKE_FOCUS: &str = "WM_TAKE_FOCUS";
const MOTIF_HINTS: &str = "_MOTIF_WM_HINTS";
const WM_NORMAL_HINTS: &str = "WM_NORMAL_HINTS";
const WM_SIZE_HINTS: &str = "WM_SIZE_HINTS";
const NET_SUPPORTED: &str = "_NET_SUPPORTED";
const QUIET: Duration = Duration::from_millis(150);
const BAD_MATCH: u8 = 8;
/// WM_HINTS: StateHint and IconPixmapHint plus an unknown future bit, iconic state, icon pixmap.
const EXISTING_HINTS: [u32; 9] = [
    (1 << 1) | (1 << 2) | (1 << 10),
    0,
    3,
    0x0012_3400,
    0,
    0,
    0,
    0,
    0,
];
const INPUT_HINT_FLAG: u32 = 1;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_DECORATIONS_FLAG: u32 = 2;
const MOTIF_ALL: u32 = 1;
const MOTIF_ALL_EXCEPT_CLOSE: u32 = 1 | (1 << 5);
/// Motif hints: input-mode flag and word plus a status word that edits must keep.
const EXISTING_MOTIF: [u32; 5] = [1 << 2, 0, 0x7e, 2, 0x55];
/// Normal hints with USPosition, PBaseSize and a base size that size edits must keep.
const EXISTING_NORMAL: [u32; 18] = [
    1 | (1 << 8),
    5,
    6,
    7,
    8,
    10,
    10,
    900,
    900,
    0,
    0,
    0,
    0,
    0,
    0,
    33,
    44,
    0,
];
const MIN_SIZE_FLAG: u32 = 1 << 4;
const MAX_SIZE_FLAG: u32 = 1 << 5;
const PRESS_TIME: u32 = 4_242;
const EWMH_SOURCE: u32 = 1;

fn words_data(words: &[u32]) -> X11PropertyData {
    X11PropertyData::from_words(words.to_vec()).unwrap()
}

fn property_words(observer: &mut X11Connection, window_id: u32, name: &str) -> Vec<u32> {
    read_property(observer, window_id, name)
        .map(|property| property.words())
        .unwrap_or_default()
}

/// Deletes the named root properties on drop, so a failing scenario leaves no fake manager.
struct RootPropertyGuard(Vec<&'static str>);

impl Drop for RootPropertyGuard {
    fn drop(&mut self) {
        let mut cleaner = connect();
        let target = root(&cleaner);
        for name in &self.0 {
            let property = atom(&mut cleaner, name);
            let _ = cleaner.delete_property(target, property);
        }
        let _ = cleaner.synchronize();
    }
}

fn client_message_words(data: &[u8; 20]) -> [u32; 5] {
    let mut words = [0; 5];
    for (index, word) in words.iter_mut().enumerate() {
        *word = u32::from_le_bytes(data[index * 4..index * 4 + 4].try_into().unwrap());
    }
    words
}

#[test]
fn titles_write_exact_utf8_and_latin1_fallback_while_classes_freeze_at_first_mapping() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::STRUCTURE);
    let title = X11WindowTitle::new(TITLE.to_owned()).unwrap();
    assert_eq!(title.as_str(), TITLE);
    owner.set_title(target, &title).unwrap();
    let class = X11WindowClass::new("hex-instance", "HexClass").unwrap();
    assert_eq!(class.encoded(), b"hex-instance\0HexClass\0");
    owner.set_window_class(target, &class).unwrap();
    assert!(owner.synchronize().unwrap().errors.is_empty());

    let utf8 = read_property(&mut observer, target.id(), NET_WM_NAME).unwrap();
    assert_eq!(utf8.type_id, atom(&mut observer, UTF8_STRING).id());
    assert_eq!((utf8.format, utf8.bytes.as_slice()), (8, TITLE.as_bytes()));
    let legacy = read_property(&mut observer, target.id(), "WM_NAME").unwrap();
    assert_eq!(legacy.type_id, PREDEFINED_STRING);
    assert_eq!(legacy.bytes, LATIN1_TITLE);
    let class_seen = read_property(&mut observer, target.id(), "WM_CLASS").unwrap();
    assert_eq!(class_seen.bytes, b"hex-instance\0HexClass\0");

    let empty = X11WindowTitle::new(String::new()).unwrap();
    owner.set_title(target, &empty).unwrap();
    owner.synchronize().unwrap();
    assert!(
        read_property(&mut observer, target.id(), NET_WM_NAME)
            .unwrap()
            .bytes
            .is_empty()
    );
    assert!(matches!(
        X11WindowTitle::new("a\0b".to_owned()),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        X11WindowClass::new("a\0", "b"),
        Err(X11Error::Invalid(_))
    ));
    let raw = X11WindowClass::from_bytes(&[0xff, b'x'], b"").unwrap();
    assert_eq!(raw.components(), (&[0xff, b'x'][..], &b""[..]));
    let decoded = X11WindowClass::from_encoded(b"one\0two\0").unwrap();
    assert_eq!(decoded.components(), (&b"one"[..], &b"two"[..]));
    for malformed in [&b"no-separator"[..], b"one\0two", b"one\0t\0o\0"] {
        assert!(X11WindowClass::from_encoded(malformed).is_err());
    }

    owner.map_window(target).unwrap();
    assert!(matches!(
        owner.set_window_class(target, &class),
        Err(X11Error::Unsupported(_))
    ));
    let target_peer = peer(&owner, target);
    let wm_class = owner.observed_atom(PREDEFINED_WM_CLASS).unwrap();
    assert!(matches!(
        owner.delete_property(target_peer, wm_class),
        Err(X11Error::Unsupported(_))
    ));
    owner.set_title(target, &title).unwrap();
    owner.destroy_window(target).unwrap();
    assert!(matches!(
        owner.set_title(target, &title),
        Err(X11Error::InvalidWindow)
    ));
    let fresh = window(&mut owner, X11EventMask::DEFAULT);
    owner.set_window_class(fresh, &class).unwrap();
    assert!(owner.synchronize().unwrap().errors.is_empty());
}

#[test]
fn delete_window_registration_preserves_protocols_and_classifies_owned_close_messages() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let protocols = atom(&mut owner, WM_PROTOCOLS);
    let custom = atom(&mut owner, "_HEX_H03_PING");
    let atom_type = owner.observed_atom(PREDEFINED_ATOM).unwrap();
    owner
        .change_property(
            target,
            protocols,
            atom_type,
            &words_data(&[custom.id(), custom.id()]),
        )
        .unwrap();
    owner.register_delete_window(target).unwrap();
    owner.register_delete_window(target).unwrap();
    assert!(owner.synchronize().unwrap().errors.is_empty());
    let delete = atom(&mut observer, WM_DELETE_WINDOW).id();
    assert_eq!(
        property_words(&mut observer, target.id(), WM_PROTOCOLS),
        vec![custom.id(), custom.id(), delete]
    );

    owner.send_delete_window(target).unwrap();
    let mut errors = Vec::new();
    let event = next_event(&mut owner, &mut errors, |event| {
        matches!(
            event.kind,
            X11EventKind::CloseRequested { .. } | X11EventKind::ClientMessage { .. }
        )
    })
    .expect("delete message");
    assert!(event.synthetic);
    assert_eq!(
        event.kind,
        X11EventKind::CloseRequested {
            window: target,
            time_ms: 0
        }
    );
    owner.validate_owned_window(target).unwrap();

    owner
        .change_property(
            target,
            protocols,
            atom_type,
            &words_data(&[delete, custom.id()]),
        )
        .unwrap();
    owner.send_delete_window(target).unwrap();
    let raw = next_event(&mut owner, &mut errors, |event| {
        matches!(
            event.kind,
            X11EventKind::CloseRequested { .. } | X11EventKind::ClientMessage { .. }
        )
    })
    .unwrap();
    assert!(matches!(
        raw.kind,
        X11EventKind::ClientMessage { message_type, format: 32, .. } if message_type == protocols.id()
    ));

    owner
        .change_property(target, protocols, atom_type, &words_data(&[0, delete]))
        .unwrap();
    assert!(matches!(
        owner.register_delete_window(target),
        Err(X11Error::Invalid(_))
    ));
    owner.destroy_window(target).unwrap();
    assert!(matches!(
        owner.register_delete_window(target),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        owner.send_delete_window(target),
        Err(X11Error::InvalidWindow)
    ));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn input_models_select_exact_input_hint_and_take_focus_while_preserving_unrelated_hints() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let hints = owner.observed_atom(PREDEFINED_WM_HINTS).unwrap();
    let protocols = atom(&mut owner, WM_PROTOCOLS);
    let custom = atom(&mut owner, "_HEX_H03_SYNC");
    let delete = atom(&mut owner, WM_DELETE_WINDOW);
    let atom_type = owner.observed_atom(PREDEFINED_ATOM).unwrap();
    owner
        .change_property(target, hints, hints, &words_data(&EXISTING_HINTS))
        .unwrap();
    owner
        .change_property(
            target,
            protocols,
            atom_type,
            &words_data(&[custom.id(), delete.id(), custom.id()]),
        )
        .unwrap();
    let take = atom(&mut observer, WM_TAKE_FOCUS).id();
    let base = [custom.id(), delete.id(), custom.id()];
    for (model, input, takes_focus) in [
        (X11WmInputModel::LocallyActive, 1, true),
        (X11WmInputModel::GloballyActive, 0, true),
        (X11WmInputModel::Passive, 1, false),
        (X11WmInputModel::NoInput, 0, false),
    ] {
        owner.configure_wm_input_model(target, model).unwrap();
        assert!(owner.synchronize().unwrap().errors.is_empty());
        let mut expected = EXISTING_HINTS;
        expected[0] |= INPUT_HINT_FLAG;
        expected[1] = input;
        assert_eq!(
            property_words(&mut observer, target.id(), "WM_HINTS"),
            expected,
            "{model:?}"
        );
        let mut listed = base.to_vec();
        if takes_focus {
            listed.push(take);
        }
        assert_eq!(
            property_words(&mut observer, target.id(), WM_PROTOCOLS),
            listed,
            "{model:?}"
        );
    }
    owner.configure_accept_focus(target, true).unwrap();
    owner.synchronize().unwrap();
    assert_eq!(property_words(&mut observer, target.id(), "WM_HINTS")[1], 1);

    let bare = window(&mut owner, X11EventMask::DEFAULT);
    owner.configure_accept_focus(bare, false).unwrap();
    owner.synchronize().unwrap();
    assert_eq!(
        property_words(&mut observer, bare.id(), "WM_HINTS"),
        vec![INPUT_HINT_FLAG, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    owner
        .change_property(bare, hints, hints, &words_data(&[1, 1, 0]))
        .unwrap();
    assert!(matches!(
        owner.configure_accept_focus(bare, true),
        Err(X11Error::Invalid(_))
    ));
    let string = owner.observed_atom(PREDEFINED_STRING).unwrap();
    owner
        .change_property(bare, hints, string, &words_data(&EXISTING_HINTS))
        .unwrap();
    assert!(matches!(
        owner.configure_wm_input_model(bare, X11WmInputModel::Passive),
        Err(X11Error::Invalid(_))
    ));
    // Hint records are bounded at 64 words: a full record keeps its future words, a longer one
    // is refused before WM_HINTS or WM_PROTOCOLS is written.
    let mut full: Vec<u32> = (0..64).map(|word| 0x100 + word).collect();
    full[0] = 0;
    owner
        .change_property(bare, hints, hints, &words_data(&full))
        .unwrap();
    owner.configure_accept_focus(bare, true).unwrap();
    owner.synchronize().unwrap();
    let mut accepted = full.clone();
    accepted[0] = INPUT_HINT_FLAG;
    accepted[1] = 1;
    assert_eq!(
        property_words(&mut observer, bare.id(), "WM_HINTS"),
        accepted
    );
    let mut over = accepted.clone();
    over.push(0x200);
    owner
        .change_property(bare, hints, hints, &words_data(&over))
        .unwrap();
    owner.synchronize().unwrap();
    assert!(matches!(
        owner.configure_accept_focus(bare, false),
        Err(X11Error::Limit("window-manager hint words"))
    ));
    assert!(matches!(
        owner.configure_wm_input_model(bare, X11WmInputModel::LocallyActive),
        Err(X11Error::Limit("window-manager hint words"))
    ));
    assert!(owner.synchronize().unwrap().errors.is_empty());
    assert_eq!(property_words(&mut observer, bare.id(), "WM_HINTS"), over);
    assert!(property_words(&mut observer, bare.id(), WM_PROTOCOLS).is_empty());
    owner.destroy_window(bare).unwrap();
    assert!(matches!(
        owner.configure_accept_focus(bare, true),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn take_focus_offers_keep_raw_timestamps_until_a_raw_protocol_rewrite() {
    let mut owner = connect();
    let mut sender = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    owner
        .configure_wm_input_model(target, X11WmInputModel::LocallyActive)
        .unwrap();
    owner.synchronize().unwrap();
    let protocols = atom(&mut sender, WM_PROTOCOLS);
    let take = atom(&mut sender, WM_TAKE_FOCUS);
    let destination = sender.peer_window(target.id()).unwrap();
    let mut send = |time: u32| {
        let sent = sender
            .desktop_operation(X11DesktopOperation::ClientMessage {
                destination,
                window: destination,
                message_type: protocols,
                payload: [take.id(), time, 0, 0, 0],
            })
            .unwrap();
        assert!(matches!(sent, X11DesktopResult::Sent(_)));
        sender.synchronize().unwrap();
    };
    let mut errors = Vec::new();
    let offered = |event: &hex_toolkit::x11::X11Event| {
        matches!(
            event.kind,
            X11EventKind::TakeFocusRequested { .. } | X11EventKind::ClientMessage { .. }
        )
    };
    send(PRESS_TIME);
    let event = next_event(&mut owner, &mut errors, offered).unwrap();
    assert_eq!(
        event.kind,
        X11EventKind::TakeFocusRequested {
            window: target,
            time_ms: PRESS_TIME
        }
    );
    send(0);
    let event = next_event(&mut owner, &mut errors, offered).unwrap();
    assert_eq!(
        event.kind,
        X11EventKind::TakeFocusRequested {
            window: target,
            time_ms: 0
        }
    );
    owner
        .configure_wm_input_model(target, X11WmInputModel::Passive)
        .unwrap();
    owner.synchronize().unwrap();
    send(PRESS_TIME);
    let event = next_event(&mut owner, &mut errors, offered).unwrap();
    assert!(matches!(event.kind, X11EventKind::ClientMessage { .. }));
    owner
        .configure_wm_input_model(target, X11WmInputModel::GloballyActive)
        .unwrap();
    let target_peer = peer(&owner, target);
    let owner_protocols = atom(&mut owner, WM_PROTOCOLS);
    owner.delete_property(target_peer, owner_protocols).unwrap();
    owner.synchronize().unwrap();
    send(PRESS_TIME);
    let event = next_event(&mut owner, &mut errors, offered).unwrap();
    assert!(matches!(event.kind, X11EventKind::ClientMessage { .. }));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn motif_decoration_and_close_function_edits_preserve_other_words() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let motif = atom(&mut owner, MOTIF_HINTS);
    owner
        .change_property(target, motif, motif, &words_data(&EXISTING_MOTIF))
        .unwrap();
    owner
        .configure_client_decoration(target, X11ClientDecoration::Client)
        .unwrap();
    owner.synchronize().unwrap();
    let mut expected = EXISTING_MOTIF;
    expected[0] |= MOTIF_DECORATIONS_FLAG;
    expected[2] = 0;
    assert_eq!(
        property_words(&mut observer, target.id(), MOTIF_HINTS),
        expected
    );
    owner
        .configure_close_button(target, X11CloseButtonPolicy::Disabled)
        .unwrap();
    owner.synchronize().unwrap();
    expected[0] |= MOTIF_FUNCTIONS_FLAG;
    expected[1] = MOTIF_ALL_EXCEPT_CLOSE;
    assert_eq!(
        property_words(&mut observer, target.id(), MOTIF_HINTS),
        expected
    );
    owner
        .configure_close_button(target, X11CloseButtonPolicy::Enabled)
        .unwrap();
    owner
        .configure_client_decoration(target, X11ClientDecoration::ServerDefault)
        .unwrap();
    owner.synchronize().unwrap();
    expected[1] = MOTIF_ALL;
    expected[0] &= !MOTIF_DECORATIONS_FLAG;
    assert_eq!(
        property_words(&mut observer, target.id(), MOTIF_HINTS),
        expected
    );

    let bare = window(&mut owner, X11EventMask::DEFAULT);
    owner
        .configure_close_button(bare, X11CloseButtonPolicy::Disabled)
        .unwrap();
    owner.synchronize().unwrap();
    assert_eq!(
        property_words(&mut observer, bare.id(), MOTIF_HINTS),
        vec![MOTIF_FUNCTIONS_FLAG, MOTIF_ALL_EXCEPT_CLOSE, 0, 0, 0]
    );
    owner
        .change_property(bare, motif, motif, &words_data(&[2, 0, 0]))
        .unwrap();
    assert!(matches!(
        owner.configure_client_decoration(bare, X11ClientDecoration::Client),
        Err(X11Error::Invalid(_))
    ));
    let string = owner.observed_atom(PREDEFINED_STRING).unwrap();
    owner
        .change_property(bare, motif, string, &words_data(&EXISTING_MOTIF))
        .unwrap();
    assert!(matches!(
        owner.configure_close_button(bare, X11CloseButtonPolicy::Enabled),
        Err(X11Error::Invalid(_))
    ));
    owner.destroy_window(bare).unwrap();
    assert!(matches!(
        owner.configure_close_button(bare, X11CloseButtonPolicy::Enabled),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn normal_size_hints_merge_minimum_and_maximum_into_existing_hints() {
    let small = PixelDimensions::new(120, 80).unwrap();
    let large = PixelDimensions::new(640, 480).unwrap();
    let hints = X11NormalSizeHints::new(Some(small), Some(large)).unwrap();
    assert_eq!(
        (hints.minimum(), hints.maximum()),
        (Some(small), Some(large))
    );
    let words = hints.words();
    assert_eq!(words[0], MIN_SIZE_FLAG | MAX_SIZE_FLAG);
    assert_eq!(words[5..9], [120, 80, 640, 480]);
    assert_eq!(
        X11NormalSizeHints::fixed(small).words()[5..9],
        [120, 80, 120, 80]
    );
    assert_eq!(X11NormalSizeHints::unconstrained().words(), [0; 18]);
    assert!(matches!(
        X11NormalSizeHints::new(Some(large), Some(small)),
        Err(X11Error::Invalid(_))
    ));
    let only_max = X11NormalSizeHints::new(None, Some(large)).unwrap();
    assert_eq!(only_max.words()[0], MAX_SIZE_FLAG);

    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let normal = atom(&mut owner, WM_NORMAL_HINTS);
    let size_hints = atom(&mut owner, WM_SIZE_HINTS);
    owner
        .change_property(target, normal, size_hints, &words_data(&EXISTING_NORMAL))
        .unwrap();
    owner.configure_normal_size_hints(target, hints).unwrap();
    owner.synchronize().unwrap();
    let mut expected = EXISTING_NORMAL;
    expected[0] |= MIN_SIZE_FLAG | MAX_SIZE_FLAG;
    expected[5..9].copy_from_slice(&[120, 80, 640, 480]);
    let seen = read_property(&mut observer, target.id(), WM_NORMAL_HINTS).unwrap();
    assert_eq!(seen.type_id, atom(&mut observer, WM_SIZE_HINTS).id());
    assert_eq!(seen.words(), expected);
    owner
        .configure_normal_size_hints(target, X11NormalSizeHints::unconstrained())
        .unwrap();
    owner.synchronize().unwrap();
    let cleared = property_words(&mut observer, target.id(), WM_NORMAL_HINTS);
    assert_eq!(cleared[0], EXISTING_NORMAL[0]);
    assert_eq!(cleared[15..17], [33, 44]);

    owner
        .change_property(target, normal, size_hints, &words_data(&[0; 4]))
        .unwrap();
    assert!(matches!(
        owner.configure_normal_size_hints(target, hints),
        Err(X11Error::Invalid(_))
    ));
    owner.destroy_window(target).unwrap();
    assert!(matches!(
        owner.configure_normal_size_hints(target, hints),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn window_controls_require_advertised_ewmh_support_and_send_exact_root_messages() {
    let _guard = RootPropertyGuard(vec![NET_SUPPORTED]);
    let mut owner = connect();
    let mut manager = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let manager_root = root(&manager);
    let supported = atom(&mut manager, NET_SUPPORTED);
    manager.delete_property(manager_root, supported).unwrap();
    manager.synchronize().unwrap();
    let close = X11WindowControl::Close {
        time: X11FocusTime::timestamp(PRESS_TIME).unwrap(),
    };
    assert!(!owner.request_window_control(target, close).unwrap());
    assert!(
        !owner
            .request_window_control(target, X11WindowControl::Maximize)
            .unwrap()
    );

    let names = [
        "_NET_CLOSE_WINDOW",
        "_NET_WM_STATE",
        "_NET_WM_STATE_MAXIMIZED_VERT",
        "_NET_WM_STATE_MAXIMIZED_HORZ",
        "_NET_WM_MOVERESIZE",
        "_NET_WM_STATE_FULLSCREEN",
    ];
    let ids: Vec<u32> = names
        .iter()
        .map(|name| atom(&mut manager, name).id())
        .collect();
    let atom_type = manager.observed_atom(PREDEFINED_ATOM).unwrap();
    manager
        .change_peer_property(manager_root, supported, atom_type, &words_data(&ids))
        .unwrap();
    manager
        .set_peer_event_mask(
            manager_root,
            X11EventMask::from_bits(
                X11EventMask::SUBSTRUCTURE.bits() | X11EventMask::SUBSTRUCTURE_REDIRECT.bits(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(manager.synchronize().unwrap().errors.is_empty());

    let mut errors = Vec::new();
    let mut expect = |manager: &mut X11Connection, name: &str, payload: [u32; 5]| {
        let event = next_event(manager, &mut errors, |event| {
            matches!(event.kind, X11EventKind::ClientMessage { .. })
        })
        .expect("window-manager message");
        assert!(event.synthetic);
        let X11EventKind::ClientMessage {
            window,
            message_type,
            format,
            data,
        } = event.kind
        else {
            unreachable!()
        };
        assert_eq!((window, format), (target.id(), 32));
        assert_eq!(message_type, atom(manager, name).id(), "{name}");
        assert_eq!(client_message_words(&data), payload, "{name}");
    };
    let vertical = ids[2];
    let horizontal = ids[3];
    let before = owner.request_serial_snapshot().unwrap().next_sequence();
    assert!(owner.request_window_control(target, close).unwrap());
    let close_requests = owner.request_serial_snapshot().unwrap().next_sequence() - before;
    expect(
        &mut manager,
        "_NET_CLOSE_WINDOW",
        [PRESS_TIME, EWMH_SOURCE, 0, 0, 0],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::Maximize)
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_STATE",
        [1, vertical, horizontal, EWMH_SOURCE, 0],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::Restore)
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_STATE",
        [0, vertical, horizontal, EWMH_SOURCE, 0],
    );
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::State {
                    state: X11WmStateHint::Fullscreen,
                    enabled: true
                }
            )
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_STATE",
        [1, ids[5], 0, EWMH_SOURCE, 0],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::Minimize)
            .unwrap()
    );
    expect(&mut manager, "WM_CHANGE_STATE", [3, 0, 0, 0, 0]);
    let press = X11FocusTime::timestamp(PRESS_TIME).unwrap();
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::Move {
                    root_x: 300,
                    root_y: -4,
                    button: 1,
                    time: press
                }
            )
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_MOVERESIZE",
        [300, (-4i32) as u32, 8, 1, EWMH_SOURCE],
    );
    let before = owner.request_serial_snapshot().unwrap().next_sequence();
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::Move {
                    root_x: 1,
                    root_y: 2,
                    button: 0,
                    time: press
                }
            )
            .unwrap()
    );
    let move_requests = owner.request_serial_snapshot().unwrap().next_sequence() - before;
    assert_eq!(
        move_requests,
        close_requests + 2,
        "pointer and keyboard ungrab first"
    );
    expect(
        &mut manager,
        "_NET_WM_MOVERESIZE",
        [1, 2, 10, 0, EWMH_SOURCE],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::CancelMove)
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_MOVERESIZE",
        [0, 0, 11, 0, EWMH_SOURCE],
    );
    assert!(
        !owner
            .request_window_control(
                target,
                X11WindowControl::Activate {
                    time: X11FocusTime::current_time()
                }
            )
            .unwrap()
    );
    assert!(
        quiet_events(&mut manager, QUIET)
            .iter()
            .all(|event| !matches!(event.kind, X11EventKind::ClientMessage { .. }))
    );
    assert!(matches!(
        X11FocusTime::timestamp(0),
        Err(X11Error::Invalid(_))
    ));
    owner.destroy_window(target).unwrap();
    assert!(matches!(
        owner.request_window_control(target, X11WindowControl::Minimize),
        Err(X11Error::InvalidWindow)
    ));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn input_focus_destinations_validate_ownership_and_observe_exact_server_state() {
    let mut owner = connect();
    let mut observer = connect();
    let mut errors = Vec::new();
    let target = window(&mut owner, X11EventMask::STRUCTURE);
    let unmapped = window(&mut owner, X11EventMask::DEFAULT);
    owner.map_window(target).unwrap();
    next_event(
        &mut owner,
        &mut errors,
        |event| matches!(event.kind, X11EventKind::Map { window, .. } if window == target.id()),
    )
    .expect("mapped");

    let sent = owner
        .set_input_focus(
            X11FocusDestination::Owned(target),
            X11FocusRevert::Parent,
            X11FocusTime::current_time(),
        )
        .unwrap();
    assert_eq!(sent.opcode, 42);
    let state = owner.get_input_focus().unwrap();
    assert_eq!(state.revert_to, X11FocusRevert::Parent);
    assert_eq!(
        state.focus,
        X11ObservedFocus::Window(owner.peer_window(target.id()).unwrap())
    );
    let seen = observer.get_input_focus().unwrap();
    assert_eq!(
        seen.focus,
        X11ObservedFocus::Window(observer.peer_window(target.id()).unwrap())
    );
    assert_ne!(seen.focus, state.focus);

    owner
        .set_input_focus(
            X11FocusDestination::None,
            X11FocusRevert::None,
            X11FocusTime::current_time(),
        )
        .unwrap();
    assert_eq!(
        owner.get_input_focus().unwrap().focus,
        X11ObservedFocus::None
    );
    let rejected = owner
        .set_input_focus(
            X11FocusDestination::Owned(unmapped),
            X11FocusRevert::None,
            X11FocusTime::current_time(),
        )
        .unwrap();
    let barrier = owner.synchronize().unwrap();
    assert!(
        barrier
            .errors
            .iter()
            .any(|error| error.is_for(rejected) && error.code == BAD_MATCH)
    );
    assert_eq!(
        owner.get_input_focus().unwrap().focus,
        X11ObservedFocus::None
    );

    assert!(matches!(
        owner.set_input_focus(
            X11FocusDestination::Peer(owner.peer_window(1).unwrap()),
            X11FocusRevert::None,
            X11FocusTime::current_time()
        ),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        observer.set_input_focus(
            X11FocusDestination::Owned(target),
            X11FocusRevert::None,
            X11FocusTime::current_time()
        ),
        Err(X11Error::InvalidWindow)
    ));
    let foreign_peer = observer.peer_window(target.id()).unwrap();
    assert!(matches!(
        owner.set_input_focus(
            X11FocusDestination::Peer(foreign_peer),
            X11FocusRevert::None,
            X11FocusTime::current_time()
        ),
        Err(X11Error::InvalidWindow)
    ));
    assert_eq!(X11FocusTime::timestamp(7).unwrap().value(), 7);
    assert_eq!(X11FocusTime::current_time().value(), 0);

    owner
        .set_input_focus(
            X11FocusDestination::PointerRoot,
            X11FocusRevert::PointerRoot,
            X11FocusTime::current_time(),
        )
        .unwrap();
    let restored = owner.get_input_focus().unwrap();
    assert_eq!(restored.focus, X11ObservedFocus::PointerRoot);
    assert_eq!(restored.revert_to, X11FocusRevert::PointerRoot);
    owner.destroy_window(target).unwrap();
    assert!(matches!(
        owner.set_input_focus(
            X11FocusDestination::Owned(target),
            X11FocusRevert::None,
            X11FocusTime::current_time()
        ),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn window_menu_resize_desktop_and_monitor_controls_check_roots_and_send_exact_payloads() {
    let _guard = RootPropertyGuard(vec![NET_SUPPORTED]);
    let mut owner = connect();
    let mut manager = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let manager_root = root(&manager);
    let names = [
        "_GTK_SHOW_WINDOW_MENU",
        "_NET_WM_MOVERESIZE",
        "_NET_WM_DESKTOP",
        "_NET_WM_FULLSCREEN_MONITORS",
        "_NET_ACTIVE_WINDOW",
    ];
    let ids: Vec<u32> = names
        .iter()
        .map(|name| atom(&mut manager, name).id())
        .collect();
    let supported = atom(&mut manager, NET_SUPPORTED);
    let atom_type = manager.observed_atom(PREDEFINED_ATOM).unwrap();
    manager
        .change_peer_property(manager_root, supported, atom_type, &words_data(&ids))
        .unwrap();
    manager
        .set_peer_event_mask(
            manager_root,
            X11EventMask::from_bits(
                X11EventMask::SUBSTRUCTURE.bits() | X11EventMask::SUBSTRUCTURE_REDIRECT.bits(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(manager.synchronize().unwrap().errors.is_empty());
    let mut errors = Vec::new();
    let mut expect = |manager: &mut X11Connection, name: &str, payload: [u32; 5]| {
        let event = next_event(manager, &mut errors, |event| {
            matches!(event.kind, X11EventKind::ClientMessage { .. })
        })
        .expect("window-manager message");
        let X11EventKind::ClientMessage {
            window,
            message_type,
            data,
            ..
        } = event.kind
        else {
            unreachable!()
        };
        assert_eq!(window, target.id());
        assert_eq!(message_type, atom(manager, name).id(), "{name}");
        assert_eq!(client_message_words(&data), payload, "{name}");
    };
    let owner_root = root(&owner);
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::WindowMenuSupport { root: owner_root }
            )
            .unwrap()
    );
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::WindowMenu {
                    root: owner_root,
                    root_x: 12,
                    root_y: 34
                }
            )
            .unwrap()
    );
    expect(&mut manager, "_GTK_SHOW_WINDOW_MENU", [0, 12, 34, 0, 0]);
    let press = X11FocusTime::timestamp(PRESS_TIME).unwrap();
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::Resize {
                    root_x: 5,
                    root_y: 6,
                    direction: hex_toolkit::x11::X11ResizeEdge::SouthEast,
                    button: 1,
                    time: press
                }
            )
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_MOVERESIZE",
        [5, 6, 4, 1, EWMH_SOURCE],
    );
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::Resize {
                    root_x: 5,
                    root_y: 6,
                    direction: hex_toolkit::x11::X11ResizeEdge::West,
                    button: 0,
                    time: press
                }
            )
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_MOVERESIZE",
        [5, 6, 9, 0, EWMH_SOURCE],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::Desktop { desktop: 3 })
            .unwrap()
    );
    expect(&mut manager, "_NET_WM_DESKTOP", [3, EWMH_SOURCE, 0, 0, 0]);
    assert!(
        owner
            .request_window_control(
                target,
                X11WindowControl::FullscreenMonitors {
                    edges: [1, 2, 3, 4]
                }
            )
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_WM_FULLSCREEN_MONITORS",
        [1, 2, 3, 4, EWMH_SOURCE],
    );
    assert!(
        owner
            .request_window_control(target, X11WindowControl::Activate { time: press })
            .unwrap()
    );
    expect(
        &mut manager,
        "_NET_ACTIVE_WINDOW",
        [EWMH_SOURCE, PRESS_TIME, 0, 0, 0],
    );
    let foreign_root = owner.peer_window(owner_root.id() + 1).unwrap();
    assert!(matches!(
        owner.request_window_control(
            target,
            X11WindowControl::WindowMenu {
                root: foreign_root,
                root_x: 0,
                root_y: 0
            }
        ),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        owner.request_window_control(
            target,
            X11WindowControl::WindowMenuSupport {
                root: root(&manager)
            }
        ),
        Err(X11Error::InvalidWindow)
    ));
    assert!(
        quiet_events(&mut manager, QUIET)
            .iter()
            .all(|event| !matches!(event.kind, X11EventKind::ClientMessage { .. }))
    );
    assert!(errors.is_empty(), "{errors:?}");
}
