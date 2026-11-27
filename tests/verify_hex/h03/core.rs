//! Module: hex_toolkit.tests.verify_hex.h03.core
//! Purpose: Prove X11 core authority, setup, window, event, barrier, atom and property contracts.
//! Created: 2026-11-18
//! Architecture: Real requests go to the Xvfb display and a second connection observes them as
//! another client would. Malformed setups, packets and replies come from the scripted fake
//! server on a socketpair, so framing failures are provoked deterministically.

use crate::hex_h03_support::{
    CLIENT_MESSAGE_CODE, CONFIGURE_NOTIFY_CODE, EXPOSE_CODE, FAKE_MAX_REQUEST_WORDS,
    FAKE_RESOURCE_BASE, FAKE_ROOT, FAKE_WIDTH, FOCUS_IN_CODE, FakeServer, FakeSetup,
    GENERIC_EVENT_CODE, KEY_PRESS_CODE, KEYMAP_NOTIFY_CODE, MAPPING_NOTIFY_CODE,
    PROPERTY_NOTIFY_CODE, SYNTHETIC_BIT, WINDOW_GEOMETRY, atom, atom_name, connect, error_packet,
    event_packet, next_event, peer, read_property_atom, reply_packet, root, setup_reply, window,
    words,
};
use hex_toolkit::x11::{
    MAX_X11_AUTHORITY_BYTES, MAX_X11_PROPERTY_BYTES, MAX_X11_SERVER_PAYLOAD_BYTES, X11AtomName,
    X11Connection, X11Cookie, X11Display, X11Error, X11EventKind, X11EventMask, X11InputKind,
    X11MappingKind, X11PropertyData, X11PropertyState, X11ServerMessage, X11WindowGeometry,
};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

const COOKIE_PROTOCOL: &[u8] = b"MIT-MAGIC-COOKIE-1";
/// An authority record whose family and four length fields are all zero.
const EMPTY_AUTHORITY_RECORD_BYTES: usize = 10;
const AUTH_FAMILY_LOCAL: u16 = 256;
const AUTH_FAMILY_WILD: u16 = u16::MAX;
const AUTH_FAMILY_INTERNET: u16 = 0;
const AUTH_HOST: &[u8] = b"hex-h03-host";
const LOCAL_COOKIE: [u8; 16] = [0x11; 16];
const WILD_COOKIE: [u8; 16] = [0x22; 16];
const OTHER_COOKIE: [u8; 16] = [0x33; 16];
/// Setup request with a cookie: 12 fixed bytes, the padded protocol name and the cookie.
const COOKIE_REQUEST_BYTES: usize = 12 + 20 + 16;
const NO_COOKIE_REQUEST_BYTES: usize = 12;
const SETUP_FAILED: u8 = 0;
const SETUP_AUTHENTICATE: u8 = 2;
const BAD_WINDOW: u8 = 3;
const GET_INPUT_FOCUS_OPCODE: u8 = 43;
const CREATE_WINDOW_OPCODE: u8 = 1;
const CHANGE_PROPERTY_OPCODE: u8 = 18;
const PRESENT_LIKE_OPCODE: u8 = 147;
const EVENT_TIME: u32 = 0x0102_0304;
const BOGUS_WINDOW: u32 = 0x0000_0007;
/// Smallest admitted request limit (one CreateWindow) and the property payload it leaves.
const NARROW_REQUEST_WORDS: u16 = 10;
const NARROW_PROPERTY_BYTES: usize = 16;

fn authority_record(family: u16, address: &[u8], number: &[u8], cookie: &[u8]) -> Vec<u8> {
    let mut record = family.to_be_bytes().to_vec();
    for field in [address, number, COOKIE_PROTOCOL, cookie] {
        record.extend((field.len() as u16).to_be_bytes());
        record.extend(field);
    }
    record
}

fn authority_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::File::create(&path)
        .and_then(|mut file| file.write_all(bytes))
        .expect("authority fixture");
    path
}

/// The cookie bytes a client sent in its setup request through the fake server.
fn sent_cookie(cookie: &X11Cookie) -> Vec<u8> {
    let (client, mut server) = std::os::unix::net::UnixStream::pair().unwrap();
    server
        .write_all(&setup_reply(&FakeSetup::default()))
        .unwrap();
    X11Connection::from_stream(client, 0, Some(cookie), Duration::from_secs(1)).unwrap();
    let mut fake = FakeServer { stream: server };
    let request = fake.read_request(COOKIE_REQUEST_BYTES);
    assert_eq!(&request[12..12 + COOKIE_PROTOCOL.len()], COOKIE_PROTOCOL);
    request[COOKIE_REQUEST_BYTES - 16..].to_vec()
}

#[test]
fn display_addresses_and_authority_records_resolve_only_explicit_local_cookies() {
    let display = X11Display::parse(":12.1").unwrap();
    assert_eq!((display.display, display.screen), (12, 1));
    assert_eq!(X11Display::parse("unix:3").unwrap().display, 3);
    assert_eq!(X11Display::parse("unix/:4.0").unwrap().display, 4);
    assert_eq!(
        X11Display::parse(":5").unwrap().socket_path(),
        PathBuf::from("/tmp/.X11-unix/X5")
    );
    for remote in ["host:0", "tcp/host:1", "0"] {
        assert!(matches!(
            X11Display::parse(remote),
            Err(X11Error::Unsupported(_))
        ));
    }
    for malformed in [":", ":a", ":1.2.3", ":70000", ":1."] {
        assert!(matches!(
            X11Display::parse(malformed),
            Err(X11Error::Invalid(_))
        ));
    }

    let mut file = authority_record(AUTH_FAMILY_WILD, b"", b"7", &WILD_COOKIE);
    file.extend(authority_record(
        AUTH_FAMILY_INTERNET,
        AUTH_HOST,
        b"7",
        &OTHER_COOKIE,
    ));
    file.extend(authority_record(
        AUTH_FAMILY_LOCAL,
        AUTH_HOST,
        b"7",
        &LOCAL_COOKIE,
    ));
    file.extend(authority_record(
        AUTH_FAMILY_LOCAL,
        b"other-host",
        b"7",
        &OTHER_COOKIE,
    ));
    let path = authority_file("hex-h03-authority", &file);
    let display = X11Display::parse(":7").unwrap();
    let local = X11Cookie::from_authority_file(&path, display, AUTH_HOST).unwrap();
    assert_eq!(format!("{local:?}"), "X11Cookie([redacted])");
    assert_eq!(sent_cookie(&local), LOCAL_COOKIE);
    let wild = X11Cookie::from_authority_file(&path, display, b"unlisted-host").unwrap();
    assert_eq!(sent_cookie(&wild), WILD_COOKIE);

    let other_display = X11Display::parse(":8").unwrap();
    assert!(matches!(
        X11Cookie::from_authority_file(&path, other_display, AUTH_HOST),
        Err(X11Error::MissingCookie)
    ));
    let any_display = authority_file(
        "hex-h03-any-display",
        &authority_record(AUTH_FAMILY_LOCAL, AUTH_HOST, b"", &OTHER_COOKIE),
    );
    assert_eq!(
        sent_cookie(
            &X11Cookie::from_authority_file(&any_display, other_display, AUTH_HOST).unwrap()
        ),
        OTHER_COOKIE,
        "an empty display number matches every display, as in libXau"
    );
    assert!(matches!(
        X11Cookie::from_authority_file(&path, display, b""),
        Err(X11Error::Invalid(_))
    ));
    let short = authority_file(
        "hex-h03-short-cookie",
        &authority_record(AUTH_FAMILY_LOCAL, AUTH_HOST, b"7", &[1, 2, 3]),
    );
    assert!(matches!(
        X11Cookie::from_authority_file(&short, display, AUTH_HOST),
        Err(X11Error::Invalid(_))
    ));
    let truncated = authority_file("hex-h03-truncated", &file[..file.len() - 3]);
    assert!(X11Cookie::from_authority_file(&truncated, display, AUTH_HOST).is_err());
    let mut oversized = file.clone();
    oversized.resize(MAX_X11_AUTHORITY_BYTES + 1, 0);
    let oversized = authority_file("hex-h03-oversized-authority", &oversized);
    assert!(matches!(
        X11Cookie::from_authority_file(&oversized, display, AUTH_HOST),
        Err(X11Error::Limit(_))
    ));
    let mut padded = file.clone();
    padded.resize(file.len() + EMPTY_AUTHORITY_RECORD_BYTES * 3, 0);
    let padded = authority_file("hex-h03-padded-authority", &padded);
    assert_eq!(
        sent_cookie(&X11Cookie::from_authority_file(&padded, display, AUTH_HOST).unwrap()),
        LOCAL_COOKIE,
        "empty records never displace a matching cookie"
    );
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hex-h03-absent-authority");
    assert!(matches!(
        X11Cookie::from_authority_file(&missing, display, AUTH_HOST),
        Err(X11Error::Io(_))
    ));

    let (connection, mut server) = FakeServer::open();
    assert_eq!(server.read_request(NO_COOKIE_REQUEST_BYTES)[6..8], [0, 0]);
    drop(connection);
    let failure = X11Error::SetupRejected(SETUP_FAILED).to_string();
    assert!(!failure.contains(&format!("{:?}", LOCAL_COOKIE[0])));
}

#[test]
fn setup_framing_keeps_root_visual_metadata_and_rejects_malformed_or_refused_replies() {
    let (connection, _server) = FakeServer::open();
    let setup = connection.setup();
    assert_eq!(setup.resource_id_base, FAKE_RESOURCE_BASE);
    assert_eq!(setup.maximum_request_words, FAKE_MAX_REQUEST_WORDS);
    assert_eq!(setup.vendor, b"hex-h03 fake");
    assert!(setup.image_little_endian);
    let screen = connection.screen();
    assert_eq!((screen.root, screen.width), (FAKE_ROOT, FAKE_WIDTH));
    assert_eq!((screen.visual.class, screen.visual.depth), (4, 24));
    assert_eq!(screen.visual.red_mask, 0x00ff_0000);
    assert_eq!(connection.maximum_property_bytes(), MAX_X11_PROPERTY_BYTES);

    let refused = |setup: FakeSetup| FakeServer::connect(&setup_reply(&setup)).0;
    assert!(matches!(
        refused(FakeSetup {
            status: SETUP_FAILED,
            ..FakeSetup::default()
        }),
        Err(X11Error::SetupRejected(SETUP_FAILED))
    ));
    assert!(matches!(
        refused(FakeSetup {
            status: SETUP_AUTHENTICATE,
            ..FakeSetup::default()
        }),
        Err(X11Error::SetupRejected(SETUP_AUTHENTICATE))
    ));
    assert!(matches!(
        refused(FakeSetup {
            major: 12,
            ..FakeSetup::default()
        }),
        Err(X11Error::Unsupported(_))
    ));
    for malformed in [
        FakeSetup {
            resource_mask: 0x0000_ffff,
            ..FakeSetup::default()
        },
        FakeSetup {
            resource_base: FAKE_RESOURCE_BASE | 1,
            ..FakeSetup::default()
        },
        FakeSetup {
            maximum_request_words: 4,
            ..FakeSetup::default()
        },
        FakeSetup {
            minimum_keycode: 7,
            ..FakeSetup::default()
        },
        FakeSetup {
            root_visual: 0x99,
            ..FakeSetup::default()
        },
    ] {
        assert!(matches!(refused(malformed), Err(X11Error::Invalid(_))));
    }
    let (narrow, _narrow_server) = FakeServer::connect(&setup_reply(&FakeSetup {
        maximum_request_words: NARROW_REQUEST_WORDS,
        ..FakeSetup::default()
    }));
    let mut narrow = narrow.unwrap();
    assert_eq!(narrow.maximum_property_bytes(), NARROW_PROPERTY_BYTES);
    let (narrow_window, _) = narrow
        .create_window(WINDOW_GEOMETRY, X11EventMask::DEFAULT)
        .unwrap();
    let name = narrow
        .observed_atom(crate::hex_h03_support::PREDEFINED_WM_NAME)
        .unwrap();
    let fits = X11PropertyData::from_bytes(vec![1; NARROW_PROPERTY_BYTES]).unwrap();
    narrow
        .change_property(narrow_window, name, name, &fits)
        .unwrap();
    let too_long = X11PropertyData::from_bytes(vec![1; NARROW_PROPERTY_BYTES + 1]).unwrap();
    assert!(matches!(
        narrow.change_property(narrow_window, name, name, &too_long),
        Err(X11Error::Limit(_))
    ));
    assert!(
        !narrow.is_closed(),
        "an oversized request is refused before any byte is written"
    );
    let mut short = setup_reply(&FakeSetup::default());
    short.truncate(40);
    let (client, mut far) = std::os::unix::net::UnixStream::pair().unwrap();
    far.write_all(&short).unwrap();
    drop(far);
    assert!(matches!(
        X11Connection::from_stream(client, 0, None, Duration::from_secs(1)),
        Err(X11Error::Io(_))
    ));
    let (client, mut far) = std::os::unix::net::UnixStream::pair().unwrap();
    far.write_all(&setup_reply(&FakeSetup::default())).unwrap();
    assert!(matches!(
        X11Connection::from_stream(client, 1, None, Duration::from_secs(1)),
        Err(X11Error::ScreenUnavailable)
    ));
    for timeout in [Duration::ZERO, Duration::from_secs(61)] {
        let (client, _far) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(matches!(
            X11Connection::from_stream(client, 0, None, timeout),
            Err(X11Error::Invalid(_))
        ));
    }

    let mut real = connect();
    let setup = real.setup().clone();
    assert!(setup.resource_id_mask.count_ones() >= 18);
    assert_eq!(setup.minimum_keycode, 8);
    assert_eq!((real.screen().width, real.screen().height), (1280, 1024));
    assert_eq!(real.screen().visual.depth, 24);
    let created = window(&mut real, X11EventMask::DEFAULT);
    assert_eq!(
        created.id() & !setup.resource_id_mask,
        setup.resource_id_base
    );
    let second = window(&mut real, X11EventMask::DEFAULT);
    assert_ne!(created.id(), second.id());
    drop(real);
    let mut other = connect();
    assert!(matches!(
        other.map_window(created),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn root_children_are_created_configured_mapped_and_destroyed_through_owned_tokens() {
    let mut owner = connect();
    let mut observer = connect();
    let mut errors = Vec::new();
    let created = window(&mut owner, X11EventMask::STRUCTURE);
    let observed = observer
        .query_window_geometry(peer(&observer, created))
        .unwrap();
    assert_eq!(observed.geometry, WINDOW_GEOMETRY);
    assert_eq!(observed.root.id(), observer.screen().root);
    let tree = observer.query_window_tree(root(&observer)).unwrap();
    assert!(tree.children.iter().any(|child| child.id() == created.id()));

    let moved = X11WindowGeometry {
        x: 40,
        y: 50,
        width: 120,
        height: 80,
    };
    owner.configure_window(created, moved).unwrap();
    let configure = next_event(&mut owner, &mut errors, |event| {
        matches!(event.kind, X11EventKind::Configure { .. })
    })
    .expect("ConfigureNotify");
    let X11EventKind::Configure { geometry, .. } = configure.kind else {
        unreachable!()
    };
    assert_eq!(geometry, moved);
    owner.map_window(created).unwrap();
    assert!(
        next_event(&mut owner, &mut errors, |event| matches!(
            event.kind,
            X11EventKind::Map { window, .. } if window == created.id()
        ))
        .is_some()
    );
    assert!(matches!(
        owner.configure_window(created, X11WindowGeometry { width: 0, ..moved }),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        observer.map_window(created),
        Err(X11Error::InvalidWindow)
    ));

    let (orphan, request) = owner
        .create_input_window_with_policy(
            owner.peer_window(BOGUS_WINDOW).unwrap(),
            WINDOW_GEOMETRY,
            X11EventMask::DEFAULT,
            false,
        )
        .unwrap();
    owner.validate_owned_window(orphan).unwrap();
    let barrier = owner.synchronize().unwrap();
    let rejection = barrier
        .errors
        .iter()
        .find(|error| error.is_for(request))
        .expect("asynchronous create rejection");
    assert_eq!(
        (rejection.code, rejection.major_opcode),
        (BAD_WINDOW, CREATE_WINDOW_OPCODE)
    );
    assert!(matches!(
        owner.validate_owned_window(orphan),
        Err(X11Error::InvalidWindow)
    ));

    owner.destroy_window(created).unwrap();
    assert!(matches!(
        owner.map_window(created),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        owner.destroy_window(created),
        Err(X11Error::InvalidWindow)
    ));
    assert!(
        next_event(&mut owner, &mut errors, |event| matches!(
            event.kind,
            X11EventKind::Destroy { window, .. } if window == created.id()
        ))
        .is_some()
    );
    assert!(errors.is_empty(), "{errors:?}");
    let tree = observer.query_window_tree(root(&observer)).unwrap();
    assert!(!tree.children.iter().any(|child| child.id() == created.id()));
}

#[test]
fn core_events_decode_raw_fields_and_synthetic_flags_while_malformed_packets_close() {
    let (mut connection, mut server) = FakeServer::open();
    let window_id = 0x0040_0001;
    let mut key = words(&[EVENT_TIME, FAKE_ROOT, window_id, 0]);
    key.extend([10, 0, 20, 0, 3, 0, 4, 0, 0x01, 0x00, 1]);
    server.send(&event_packet(KEY_PRESS_CODE, 38, 5, &key));
    server.send(&event_packet(FOCUS_IN_CODE, 3, 6, &[1, 0, 0x40, 0, 2]));
    let mut expose = words(&[window_id]);
    expose.extend([1, 0, 2, 0, 30, 0, 40, 0, 2, 0]);
    server.send(&event_packet(EXPOSE_CODE, 0, 7, &expose));
    let mut configure = words(&[window_id, window_id, 0]);
    configure.extend([0xfb, 0xff, 9, 0, 100, 0, 50, 0, 0, 0, 1]);
    server.send(&event_packet(
        CONFIGURE_NOTIFY_CODE | SYNTHETIC_BIT,
        0,
        8,
        &configure,
    ));
    let mut property = words(&[window_id, 300, EVENT_TIME]);
    property.push(1);
    server.send(&event_packet(PROPERTY_NOTIFY_CODE, 0, 9, &property));
    server.send(&event_packet(MAPPING_NOTIFY_CODE, 0, 10, &[1, 38, 4]));
    server.send(&event_packet(MAPPING_NOTIFY_CODE, 0, 10, &[9, 1, 2]));
    let mut message = words(&[window_id, 77]);
    message.extend(words(&[1, 2, 3, 4, 5]));
    server.send(&event_packet(CLIENT_MESSAGE_CODE, 32, 11, &message));
    server.send(&event_packet(KEYMAP_NOTIFY_CODE, 0xaa, 0xbbcc, &[]));
    server.send(&event_packet(60, 0, 12, &[9, 9]));
    server.send(&error_packet(
        BAD_WINDOW,
        13,
        BOGUS_WINDOW,
        CHANGE_PROPERTY_OPCODE,
    ));
    let mut read = || match connection.read_message().expect("framed message") {
        X11ServerMessage::Event(event) => Ok(event),
        X11ServerMessage::Error(error) => Err(error),
        X11ServerMessage::Reply(reply) => panic!("unexpected reply {reply:?}"),
    };
    let key = read().unwrap();
    assert_eq!((key.sequence, key.synthetic), (Some(5), false));
    let X11EventKind::Input(input) = key.kind else {
        panic!("key event")
    };
    assert_eq!((input.kind, input.detail), (X11InputKind::KeyPress, 38));
    assert_eq!(
        (input.time_ms, input.root, input.window),
        (EVENT_TIME, FAKE_ROOT, window_id)
    );
    assert_eq!(
        (input.root_x, input.root_y, input.x, input.y),
        (10, 20, 3, 4)
    );
    assert_eq!((input.state, input.same_screen), (1, true));
    assert_eq!(
        read().unwrap().kind,
        X11EventKind::Focus {
            window: window_id,
            focused: true,
            detail: 3,
            mode: 2
        }
    );
    assert_eq!(
        read().unwrap().kind,
        X11EventKind::Expose {
            window: window_id,
            x: 1,
            y: 2,
            width: 30,
            height: 40,
            remaining: 2
        }
    );
    let configure = read().unwrap();
    assert!(configure.synthetic);
    let X11EventKind::Configure {
        geometry,
        override_redirect,
        ..
    } = configure.kind
    else {
        panic!("configure")
    };
    assert_eq!((geometry.x, geometry.y, geometry.width), (-5, 9, 100));
    assert!(override_redirect);
    assert_eq!(
        read().unwrap().kind,
        X11EventKind::PropertyChanged {
            window: window_id,
            atom: 300,
            time_ms: EVENT_TIME,
            state: X11PropertyState::Deleted
        }
    );
    let X11EventKind::MappingChanged(keyboard) = read().unwrap().kind else {
        panic!("mapping")
    };
    assert_eq!(
        (keyboard.kind, keyboard.first_keycode, keyboard.count),
        (X11MappingKind::Keyboard, 38, 4)
    );
    let X11EventKind::MappingChanged(unknown) = read().unwrap().kind else {
        panic!("mapping")
    };
    assert_eq!(
        (unknown.kind, unknown.first_keycode, unknown.count),
        (X11MappingKind::Unknown(9), 1, 2)
    );
    let X11EventKind::ClientMessage {
        window,
        message_type,
        format,
        data,
    } = read().unwrap().kind
    else {
        panic!("client message")
    };
    assert_eq!((window, message_type, format), (window_id, 77, 32));
    assert_eq!(data[..8], words(&[1, 2])[..]);
    let keymap = read().unwrap();
    assert_eq!(keymap.sequence, None);
    assert!(matches!(
        read().unwrap().kind,
        X11EventKind::Opaque { event_type: 60, .. }
    ));
    let error = read().unwrap_err();
    assert_eq!(
        (
            error.code,
            error.sequence,
            error.bad_value,
            error.major_opcode
        ),
        (BAD_WINDOW, 13, BOGUS_WINDOW, CHANGE_PROPERTY_OPCODE)
    );
    assert!(!connection.is_closed());

    server.send(&event_packet(CLIENT_MESSAGE_CODE, 7, 14, &message));
    assert!(matches!(
        connection.read_message(),
        Err(X11Error::Invalid(_))
    ));
    assert!(connection.is_closed());
    assert!(matches!(connection.read_message(), Err(X11Error::Closed)));
    assert!(matches!(
        connection.poll_message(Duration::ZERO),
        Err(X11Error::Closed)
    ));
    assert!(matches!(
        connection.request_serial_snapshot(),
        Err(X11Error::Closed)
    ));
}

#[test]
fn synchronize_orders_prior_requests_returns_their_errors_once_and_fails_terminally() {
    let mut connection = connect();
    let bogus = connection.peer_window(BOGUS_WINDOW).unwrap();
    let property = atom(&mut connection, "HEX_H03_BARRIER");
    let data = X11PropertyData::from_bytes(b"x".to_vec()).unwrap();
    let rejected = connection
        .change_peer_property(bogus, property, property, &data)
        .unwrap();
    let before = connection.request_serial_snapshot().unwrap();
    let barrier = connection.synchronize().unwrap();
    assert_eq!(barrier.request.sequence, before.next_sequence());
    assert_eq!(barrier.request.opcode, GET_INPUT_FOCUS_OPCODE);
    assert_eq!(barrier.errors.len(), 1);
    assert!(barrier.errors[0].is_for(rejected));
    assert_eq!(barrier.errors[0].code, BAD_WINDOW);
    assert!(connection.synchronize().unwrap().errors.is_empty());
    assert!(!connection.is_closed());

    let (mut fake, mut server) = FakeServer::open();
    server.send(&event_packet(EXPOSE_CODE, 0, 0, &words(&[5])));
    server.send(&error_packet(BAD_WINDOW, 0, 9, CHANGE_PROPERTY_OPCODE));
    server.send(&reply_packet(1, 2, &words(&[FAKE_ROOT]), &[]));
    let barrier = fake.synchronize().unwrap();
    assert_eq!(barrier.request.sequence, 1);
    assert_eq!(barrier.errors.len(), 1);
    assert!(matches!(
        fake.read_message().unwrap(),
        X11ServerMessage::Event(event) if matches!(event.kind, X11EventKind::Expose { window: 5, .. })
    ));
    server.send(&reply_packet(9, 2, &words(&[FAKE_ROOT]), &[]));
    assert!(matches!(fake.synchronize(), Err(X11Error::Invalid(_))));
    assert!(fake.is_closed());
    assert!(matches!(fake.synchronize(), Err(X11Error::Closed)));

    let (mut ended, server) = FakeServer::open();
    drop(server);
    assert!(matches!(ended.synchronize(), Err(X11Error::Io(_))));
    assert!(ended.is_closed());
}

#[test]
fn atoms_are_cached_per_connection_while_only_if_exists_misses_stay_uncached() {
    let mut connection = connect();
    let name = atom_name("HEX_H03_CACHED_ATOM");
    let first = connection.intern_atom(&name, false).unwrap().unwrap();
    let serial = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    let again = connection.intern_atom(&name, false).unwrap().unwrap();
    assert_eq!(first, again);
    assert_eq!(
        connection
            .request_serial_snapshot()
            .unwrap()
            .next_sequence(),
        serial
    );
    assert_eq!(connection.get_atom_name(first).unwrap(), name);

    let missing = atom_name("HEX_H03_NEVER_CREATED_ATOM_9f2c");
    assert_eq!(connection.intern_atom(&missing, true).unwrap(), None);
    let after_miss = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    assert_eq!(after_miss, serial + 1);
    assert_eq!(connection.intern_atom(&missing, true).unwrap(), None);
    assert_eq!(
        connection
            .request_serial_snapshot()
            .unwrap()
            .next_sequence(),
        after_miss + 1
    );

    let mut other = connect();
    let foreign = atom(&mut other, "HEX_H03_CACHED_ATOM");
    assert_eq!(foreign.id(), first.id());
    assert_ne!(foreign, first);
    assert!(matches!(
        connection.get_atom_name(foreign),
        Err(X11Error::InvalidAtom)
    ));
    let observed = connection.observed_atom(first.id()).unwrap();
    assert_eq!(observed, first);
    assert!(matches!(
        connection.observed_atom(0),
        Err(X11Error::InvalidAtom)
    ));
    let unnamed = connection.observed_atom(0x00ff_fff0).unwrap();
    assert!(matches!(
        connection.get_atom_name(unnamed),
        Err(X11Error::ServerRequest(_))
    ));
    assert!(matches!(
        X11AtomName::new(Vec::new()),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        X11AtomName::new(vec![b'a'; usize::from(u16::MAX) + 1]),
        Err(X11Error::Invalid(_))
    ));
    assert!(X11AtomName::new(vec![b'a'; usize::from(u16::MAX)]).is_ok());

    let (mut fake, server) = FakeServer::open();
    drop(server);
    assert!(fake.intern_atom(&name, false).is_err());
    assert!(matches!(
        fake.intern_atom(&name, false),
        Err(X11Error::Closed)
    ));
}

#[test]
fn properties_round_trip_each_format_with_little_endian_units_offsets_and_type_mismatch() {
    let bytes = X11PropertyData::from_bytes(vec![1, 2, 3]).unwrap();
    assert_eq!(
        (bytes.format(), bytes.units(), bytes.encoded()),
        (8, 3, &[1, 2, 3][..])
    );
    let shorts = X11PropertyData::from_shorts(vec![0x0102, 0xfffe]).unwrap();
    assert_eq!((shorts.format(), shorts.units()), (16, 2));
    assert_eq!(shorts.encoded(), &[0x02, 0x01, 0xfe, 0xff]);
    let long = X11PropertyData::from_words(vec![0x0a0b_0c0d, 7, 8, 9]).unwrap();
    assert_eq!((long.format(), long.units()), (32, 4));
    assert_eq!(long.encoded()[..4], [0x0d, 0x0c, 0x0b, 0x0a]);
    assert_eq!(X11PropertyData::from_words(Vec::new()).unwrap().units(), 0);
    assert!(X11PropertyData::from_bytes(vec![0; MAX_X11_PROPERTY_BYTES]).is_ok());
    assert!(matches!(
        X11PropertyData::from_bytes(vec![0; MAX_X11_PROPERTY_BYTES + 1]),
        Err(X11Error::Limit(_))
    ));
    assert!(matches!(
        X11PropertyData::from_shorts(vec![0; MAX_X11_PROPERTY_BYTES / 2 + 1]),
        Err(X11Error::Limit(_))
    ));
    assert!(matches!(
        X11PropertyData::from_words(vec![0; MAX_X11_PROPERTY_BYTES / 4 + 1]),
        Err(X11Error::Limit(_))
    ));

    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let words_name = atom(&mut owner, "HEX_H03_WORDS");
    let shorts_name = atom(&mut owner, "HEX_H03_SHORTS");
    let cardinal = owner
        .observed_atom(crate::hex_h03_support::PREDEFINED_CARDINAL)
        .unwrap();
    owner
        .change_property(target, words_name, cardinal, &long)
        .unwrap();
    owner
        .change_property(target, shorts_name, cardinal, &shorts)
        .unwrap();
    assert!(owner.synchronize().unwrap().errors.is_empty());

    let target_peer = peer(&observer, target);
    let words_atom = atom(&mut observer, "HEX_H03_WORDS");
    let seen = read_property_atom(&mut observer, target_peer, words_atom).unwrap();
    assert_eq!(seen.words(), vec![0x0a0b_0c0d, 7, 8, 9]);
    let shorts_atom = atom(&mut observer, "HEX_H03_SHORTS");
    let short_seen = read_property_atom(&mut observer, target_peer, shorts_atom).unwrap();
    assert_eq!(
        (short_seen.format, short_seen.bytes.clone()),
        (16, shorts.encoded().to_vec())
    );

    let partial = observer
        .get_property(target_peer, words_atom, None, 1, 2, false)
        .unwrap();
    assert_eq!(partial.bytes_after, 4);
    assert_eq!(partial.data.unwrap().encoded(), &long.encoded()[4..12]);
    let string = observer
        .observed_atom(crate::hex_h03_support::PREDEFINED_STRING)
        .unwrap();
    let mismatched = observer
        .get_property(target_peer, words_atom, Some(string), 0, 16, true)
        .unwrap();
    assert_eq!(mismatched.property_type.unwrap().id(), cardinal.id());
    // Xorg reports the remaining length of a type mismatch in format units, not bytes.
    assert_eq!((mismatched.format, mismatched.bytes_after), (32, 4));
    assert!(mismatched.data.is_none() && !mismatched.deleted);
    assert!(matches!(
        observer.get_property(target_peer, words_atom, None, 0, 4097, false),
        Err(X11Error::Limit(_))
    ));
    let deleted = observer
        .get_property(target_peer, words_atom, None, 0, 16, true)
        .unwrap();
    assert!(deleted.deleted);
    let absent = observer
        .get_property(target_peer, words_atom, None, 0, 16, false)
        .unwrap();
    assert!(absent.property_type.is_none() && absent.data.is_none());
    assert_eq!(absent.format, 0);
    observer.delete_property(target_peer, shorts_atom).unwrap();
    assert!(observer.synchronize().unwrap().errors.is_empty());
    assert!(read_property_atom(&mut observer, target_peer, shorts_atom).is_none());

    assert!(matches!(
        observer.change_property(target, words_atom, cardinal, &long),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        owner.change_property(target, words_atom, cardinal, &long),
        Err(X11Error::InvalidAtom)
    ));
    let limit = owner.maximum_property_bytes();
    assert_eq!(limit % 4, 0);
    assert!(limit <= MAX_X11_PROPERTY_BYTES && limit > 0);
}

#[test]
fn polling_retains_partial_packets_and_generic_events_keep_exact_bounded_suffixes() {
    let (mut connection, mut server) = FakeServer::open();
    assert_eq!(
        connection.poll_message(Duration::ZERO).unwrap().map(|_| ()),
        None
    );
    assert!(!connection.has_pending_input());
    let mut generic = vec![GENERIC_EVENT_CODE, PRESENT_LIKE_OPCODE, 3, 0];
    generic.extend(2u32.to_le_bytes());
    generic.extend(1u16.to_le_bytes());
    generic.resize(32, 0);
    generic.extend([0xa1, 0xa2, 0xa3, 0xa4, 0xb1, 0xb2, 0xb3, 0xb4]);
    server.send(&generic[..20]);
    assert!(connection.poll_message(Duration::ZERO).unwrap().is_none());
    assert!(
        connection
            .poll_message(Duration::from_millis(5))
            .unwrap()
            .is_none()
    );
    assert!(!connection.is_closed());
    server.send(&generic[20..]);
    assert!(connection.has_pending_input());
    let Some(X11ServerMessage::Event(event)) = connection.poll_message(Duration::ZERO).unwrap()
    else {
        panic!("generic event")
    };
    assert_eq!((event.sequence, event.synthetic), (Some(3), false));
    let X11EventKind::Generic(generic_event) = event.kind else {
        panic!("generic kind")
    };
    assert_eq!(generic_event.extension_opcode(), PRESENT_LIKE_OPCODE);
    assert_eq!(generic_event.event_type(), 1);
    assert_eq!(generic_event.wire_length(), 40);
    assert_eq!(generic_event.additional(), &generic[32..]);
    assert_eq!(&generic_event.header()[..], &generic[..32]);
    assert!(matches!(
        connection.poll_message(Duration::from_secs(61)),
        Err(X11Error::Limit(_))
    ));

    let mut synthetic = generic.clone();
    synthetic[0] |= SYNTHETIC_BIT;
    server.send(&synthetic);
    let Some(X11ServerMessage::Event(event)) =
        connection.poll_message(Duration::from_secs(1)).unwrap()
    else {
        panic!("synthetic generic")
    };
    assert!(event.synthetic);

    let mut core_namespace = generic.clone();
    core_namespace[1] = 12;
    server.send(&core_namespace);
    assert!(matches!(
        connection.poll_message(Duration::from_secs(1)),
        Err(X11Error::Invalid(_))
    ));
    assert!(connection.is_closed());

    let (mut oversized, mut server) = FakeServer::open();
    let mut huge = vec![GENERIC_EVENT_CODE, PRESENT_LIKE_OPCODE, 1, 0];
    huge.extend(((MAX_X11_SERVER_PAYLOAD_BYTES / 4 + 1) as u32).to_le_bytes());
    huge.resize(32, 0);
    server.send(&huge);
    assert!(matches!(
        oversized.poll_message(Duration::from_secs(1)),
        Err(X11Error::Limit(_))
    ));
    assert!(oversized.is_closed());
}

#[test]
fn observed_input_messages_expand_low_sequences_only_within_the_issued_interval() {
    let (mut connection, mut server) = FakeServer::open();
    for sequence in 1..=3u16 {
        server.send(&reply_packet(sequence, 0, &words(&[0]), &[]));
        connection.get_input_focus().unwrap();
    }
    let issued = connection.request_serial_snapshot().unwrap();
    assert_eq!(issued.next_sequence(), 4);
    let mut key = words(&[EVENT_TIME, FAKE_ROOT, 0x0040_0001, 0]);
    key.extend([1, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1]);
    server.send(&event_packet(KEY_PRESS_CODE, 38, 3, &key));
    let observed = connection.read_observed_message().unwrap();
    let serial = observed
        .event_serial()
        .expect("sequence within the issued interval");
    assert_eq!(serial.sequence(), 3);
    assert!(matches!(observed.message(), X11ServerMessage::Event(_)));
    assert!(
        matches!(observed.into_message(), X11ServerMessage::Event(event) if event.sequence == Some(3))
    );
    server.send(&event_packet(KEY_PRESS_CODE, 38, 2, &key));
    assert_eq!(
        connection.read_observed_message().unwrap().event_serial(),
        None,
        "a sequence before the processed floor is ambiguous"
    );
    server.send(&event_packet(KEY_PRESS_CODE, 38, 9, &key));
    assert_eq!(
        connection.read_observed_message().unwrap().event_serial(),
        None,
        "a sequence the client never issued stays unqualified"
    );
    server.send(&event_packet(EXPOSE_CODE, 0, 3, &words(&[1])));
    assert_eq!(
        connection.read_observed_message().unwrap().event_serial(),
        None,
        "only input is qualified"
    );
    let mut generic = vec![GENERIC_EVENT_CODE, PRESENT_LIKE_OPCODE, 3, 0];
    generic.extend(1u32.to_le_bytes());
    generic.resize(36, 0);
    server.send(&generic);
    match connection
        .poll_observed_message(Duration::from_secs(1))
        .unwrap()
    {
        Some(observed) => {
            assert!(observed.event_serial().is_none());
            assert!(matches!(
                observed.into_message(),
                X11ServerMessage::Event(event) if matches!(event.kind, X11EventKind::Generic(ref generic) if generic.additional().len() == 4)
            ));
        }
        None => panic!("generic event not polled"),
    }
    let mut real = connect();
    let target = window(&mut real, X11EventMask::DEFAULT);
    let snapshot = real.request_serial_snapshot().unwrap();
    assert!(snapshot.is_for_window(target));
    let mut other = connect();
    let foreign = window(&mut other, X11EventMask::DEFAULT);
    assert!(!snapshot.is_for_window(foreign));
}
