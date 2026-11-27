//! Module: hex_toolkit.tests.verify_hex.h03.support
//! Purpose: Share Xvfb connections, a scripted fake X server and synthetic core packets.
//! Created: 2026-11-18
//! Architecture: Native scenarios open their own X11Connection to the Xvfb display named by
//! xvfb-run, plus an observer connection that reads properties, owners and events the way
//! another client would. FakeServer is the far end of a socketpair: it writes a scripted setup
//! reply and later packets, so framing and decoding failures happen without a real server.
//! Keymap helpers build exact GetKeyboardMapping replies. Every native wait is bounded.

use hex_toolkit::x11::{
    X11Atom, X11AtomName, X11Connection, X11Display, X11Event, X11EventKind, X11EventMask,
    X11InputEvent, X11InputKind, X11PeerWindow, X11Reply, X11Request, X11RequestError,
    X11ServerMessage, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_keyboard::{
    X11CoreKeymap, X11CoreModifierMap, X11KeyboardMappingRequest, X11KeyboardRange,
    X11ModifierMappingRequest,
};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use crate::hex_h01_support::{Gate, GateGuard, counting_waker, poll_once, wait};

/// Upper bound for one native round trip, event or worker completion in these scenarios.
pub const NATIVE_WAIT: Duration = Duration::from_secs(5);
/// Read timeout of one bounded poll while waiting for an event.
pub const POLL_STEP: Duration = Duration::from_millis(20);
/// Ordinary unmapped test window geometry in root pixels.
pub const WINDOW_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 16,
    y: 24,
    width: 96,
    height: 64,
};
/// Core X11 protocol numbers used to script packets and decode replies.
pub const REPLY_CODE: u8 = 1;
pub const KEY_PRESS_CODE: u8 = 2;
pub const FOCUS_IN_CODE: u8 = 9;
pub const KEYMAP_NOTIFY_CODE: u8 = 11;
pub const EXPOSE_CODE: u8 = 12;
pub const CONFIGURE_NOTIFY_CODE: u8 = 22;
pub const PROPERTY_NOTIFY_CODE: u8 = 28;
pub const CLIENT_MESSAGE_CODE: u8 = 33;
pub const MAPPING_NOTIFY_CODE: u8 = 34;
pub const GENERIC_EVENT_CODE: u8 = 35;
pub const SYNTHETIC_BIT: u8 = 0x80;
pub const PREDEFINED_ATOM: u32 = 4;
pub const PREDEFINED_CARDINAL: u32 = 6;
pub const PREDEFINED_STRING: u32 = 31;
pub const PREDEFINED_WM_HINTS: u32 = 35;
pub const PREDEFINED_WM_NAME: u32 = 39;
pub const PREDEFINED_WM_CLASS: u32 = 67;
/// Fake server identities: a valid little-endian 11.0 setup with one TrueColor root.
pub const FAKE_ROOT: u32 = 0x0000_0100;
pub const FAKE_COLORMAP: u32 = 0x0000_0020;
pub const FAKE_VISUAL: u32 = 0x0000_0021;
pub const FAKE_RESOURCE_BASE: u32 = 0x0040_0000;
pub const FAKE_RESOURCE_MASK: u32 = 0x003f_ffff;
pub const FAKE_ROOT_DEPTH: u8 = 24;
pub const FAKE_WIDTH: u16 = 640;
pub const FAKE_HEIGHT: u16 = 480;
pub const FAKE_MIN_KEYCODE: u8 = 8;
pub const FAKE_MAX_KEYCODE: u8 = 255;
pub const FAKE_MAX_REQUEST_WORDS: u16 = 65_535;
const FAKE_VENDOR: &[u8] = b"hex-h03 fake";
const SETUP_SUCCESS: u8 = 1;
const PROTOCOL_MAJOR: u16 = 11;
const TRUE_COLOR_CLASS: u8 = 4;
const WORD: usize = 4;
const PACKET: usize = 32;
const FAKE_BITS_PER_RGB: u8 = 8;
const FAKE_COLORMAP_ENTRIES: u16 = 256;
const FAKE_PIXMAP_BPP: u8 = 32;
const FAKE_SCANLINE_PAD: u8 = 32;
const FAKE_RED_MASK: u32 = 0x00ff_0000;
const FAKE_GREEN_MASK: u32 = 0x0000_ff00;
const FAKE_BLUE_MASK: u32 = 0x0000_00ff;

pub fn display_name() -> String {
    std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY")
}

/// Xvfb regenerates when its last client leaves and refuses connections meanwhile; this
/// idle connection stays open for the whole test process so scenarios never race a reset.
static KEEPER: OnceLock<Mutex<X11Connection>> = OnceLock::new();

fn open_display() -> X11Connection {
    let name = display_name();
    let address = X11Display::parse(&name).expect("display name parses");
    let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
    let deadline = Instant::now() + NATIVE_WAIT;
    loop {
        match X11Connection::connect(address, cookie.as_ref(), NATIVE_WAIT) {
            Ok(connection) => return connection,
            Err(error) if Instant::now() < deadline => {
                eprintln!("retrying Xvfb connection after {error}");
                std::thread::sleep(POLL_STEP);
            }
            Err(error) => panic!("Xvfb connection: {error:?}"),
        }
    }
}

/// A fresh connection to the Xvfb display, authenticated with xvfb-run's cookie.
pub fn connect() -> X11Connection {
    KEEPER.get_or_init(|| Mutex::new(open_display()));
    open_display()
}

pub fn atom_name(name: &str) -> X11AtomName {
    X11AtomName::new(name.as_bytes().to_vec()).expect("atom name")
}

pub fn atom(connection: &mut X11Connection, name: &str) -> X11Atom {
    connection
        .intern_atom(&atom_name(name), false)
        .expect("intern atom")
        .expect("created atom")
}

pub fn root(connection: &X11Connection) -> X11PeerWindow {
    connection
        .peer_window(connection.screen().root)
        .expect("root peer")
}

pub fn peer(connection: &X11Connection, window: X11Window) -> X11PeerWindow {
    connection.peer_window(window.id()).expect("peer window")
}

/// An unmapped root child, confirmed by a barrier without errors.
pub fn window(connection: &mut X11Connection, events: X11EventMask) -> X11Window {
    let (window, _) = connection
        .create_window(WINDOW_GEOMETRY, events)
        .expect("create window");
    let barrier = connection.synchronize().expect("barrier");
    assert!(barrier.errors.is_empty(), "create rejected: {barrier:?}");
    window
}

/// Polls until an event matches; earlier events are dropped and errors are collected.
pub fn next_event(
    connection: &mut X11Connection,
    errors: &mut Vec<X11RequestError>,
    mut matches: impl FnMut(&X11Event) -> bool,
) -> Option<X11Event> {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        match connection.poll_message(POLL_STEP).expect("poll message") {
            Some(X11ServerMessage::Event(event)) if matches(&event) => return Some(event),
            Some(X11ServerMessage::Error(error)) => errors.push(error),
            _ => {}
        }
    }
    None
}

/// Like next_event, but for events that must not arrive: drains for a short quiet period.
pub fn quiet_events(connection: &mut X11Connection, quiet: Duration) -> Vec<X11Event> {
    let deadline = Instant::now() + quiet;
    let mut events = Vec::new();
    while Instant::now() < deadline {
        if let Some(X11ServerMessage::Event(event)) =
            connection.poll_message(POLL_STEP).expect("poll message")
        {
            events.push(event);
        }
    }
    events
}

/// Raw property as another client sees it: actual type ID, format and exact bytes.
pub struct ObservedProperty {
    pub type_id: u32,
    pub format: u8,
    pub bytes: Vec<u8>,
}

impl ObservedProperty {
    pub fn words(&self) -> Vec<u32> {
        assert_eq!(self.format, 32, "format-32 property");
        self.bytes
            .chunks_exact(WORD)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
            .collect()
    }
}

pub fn read_property(
    observer: &mut X11Connection,
    window_id: u32,
    name: &str,
) -> Option<ObservedProperty> {
    let window = observer.peer_window(window_id).expect("peer");
    let property = atom(observer, name);
    read_property_atom(observer, window, property)
}

pub fn read_property_atom(
    observer: &mut X11Connection,
    window: X11PeerWindow,
    property: X11Atom,
) -> Option<ObservedProperty> {
    let reply = observer
        .get_property(window, property, None, 0, 4096, false)
        .expect("get property");
    assert_eq!(reply.bytes_after, 0, "whole property read");
    let property_type = reply.property_type?;
    let data = reply.data.expect("matching any-type data");
    Some(ObservedProperty {
        type_id: property_type.id(),
        format: reply.format,
        bytes: data.encoded().to_vec(),
    })
}

/// A scripted far end of the client socket.
pub struct FakeServer {
    pub stream: UnixStream,
}

impl FakeServer {
    /// Connect a client over a socketpair whose server end already holds the setup reply.
    pub fn connect(reply: &[u8]) -> (Result<X11Connection, hex_toolkit::x11::X11Error>, Self) {
        let (client, mut server) = UnixStream::pair().expect("socketpair");
        server.write_all(reply).expect("setup reply");
        server
            .set_read_timeout(Some(NATIVE_WAIT))
            .expect("server timeout");
        let connection = X11Connection::from_stream(client, 0, None, NATIVE_WAIT);
        (connection, Self { stream: server })
    }

    pub fn open() -> (X11Connection, Self) {
        let (connection, server) = Self::connect(&setup_reply(&FakeSetup::default()));
        (connection.expect("fake setup accepted"), server)
    }

    pub fn send(&mut self, packet: &[u8]) {
        self.stream.write_all(packet).expect("fake packet");
    }

    /// Reads exactly the given number of request bytes the client wrote.
    pub fn read_request(&mut self, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        self.stream.read_exact(&mut bytes).expect("client request");
        bytes
    }
}

/// Fields of the scripted setup that scenarios vary.
#[derive(Clone)]
pub struct FakeSetup {
    pub status: u8,
    pub major: u16,
    pub resource_base: u32,
    pub resource_mask: u32,
    pub maximum_request_words: u16,
    pub minimum_keycode: u8,
    pub root_visual: u32,
}

impl Default for FakeSetup {
    fn default() -> Self {
        Self {
            status: SETUP_SUCCESS,
            major: PROTOCOL_MAJOR,
            resource_base: FAKE_RESOURCE_BASE,
            resource_mask: FAKE_RESOURCE_MASK,
            maximum_request_words: FAKE_MAX_REQUEST_WORDS,
            minimum_keycode: FAKE_MIN_KEYCODE,
            root_visual: FAKE_VISUAL,
        }
    }
}

fn put16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend(value.to_le_bytes());
}

fn put32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend(value.to_le_bytes());
}

/// Complete setup prefix and body for one screen, one depth and one TrueColor visual.
pub fn setup_reply(setup: &FakeSetup) -> Vec<u8> {
    let mut body = Vec::new();
    put32(&mut body, 1);
    put32(&mut body, setup.resource_base);
    put32(&mut body, setup.resource_mask);
    put32(&mut body, 0);
    put16(&mut body, FAKE_VENDOR.len() as u16);
    put16(&mut body, setup.maximum_request_words);
    body.extend([1, 1, 0, 0, 32, 32, setup.minimum_keycode, FAKE_MAX_KEYCODE]);
    put32(&mut body, 0);
    body.extend(FAKE_VENDOR);
    body.resize(body.len().next_multiple_of(WORD), 0);
    body.extend([
        FAKE_ROOT_DEPTH,
        FAKE_PIXMAP_BPP,
        FAKE_SCANLINE_PAD,
        0,
        0,
        0,
        0,
        0,
    ]);
    for value in [FAKE_ROOT, FAKE_COLORMAP, 0x00ff_ffff, 0, 0] {
        put32(&mut body, value);
    }
    for value in [FAKE_WIDTH, FAKE_HEIGHT, 169, 127, 1, 1] {
        put16(&mut body, value);
    }
    put32(&mut body, setup.root_visual);
    body.extend([0, 0, FAKE_ROOT_DEPTH, 1]);
    body.extend([FAKE_ROOT_DEPTH, 0]);
    put16(&mut body, 1);
    put32(&mut body, 0);
    put32(&mut body, FAKE_VISUAL);
    body.extend([TRUE_COLOR_CLASS, FAKE_BITS_PER_RGB]);
    put16(&mut body, FAKE_COLORMAP_ENTRIES);
    for value in [FAKE_RED_MASK, FAKE_GREEN_MASK, FAKE_BLUE_MASK, 0] {
        put32(&mut body, value);
    }
    let mut reply = vec![setup.status, 0];
    put16(&mut reply, setup.major);
    put16(&mut reply, 0);
    put16(&mut reply, (body.len() / WORD) as u16);
    reply.extend(body);
    reply
}

/// A 32-byte event packet with the given code, detail, sequence and body after the sequence.
pub fn event_packet(code: u8, detail: u8, sequence: u16, body: &[u8]) -> Vec<u8> {
    let mut packet = vec![code, detail];
    put16(&mut packet, sequence);
    packet.extend(body);
    packet.resize(PACKET, 0);
    packet
}

/// A reply packet: detail byte, sequence, length word, header tail (from byte 8) and payload.
pub fn reply_packet(sequence: u16, detail: u8, tail: &[u8], additional: &[u8]) -> Vec<u8> {
    let mut packet = vec![REPLY_CODE, detail];
    put16(&mut packet, sequence);
    put32(&mut packet, (additional.len() / WORD) as u32);
    packet.extend(tail);
    packet.resize(PACKET, 0);
    packet.extend(additional);
    packet
}

pub fn error_packet(code: u8, sequence: u16, bad_value: u32, major: u8) -> Vec<u8> {
    let mut packet = vec![0, code];
    put16(&mut packet, sequence);
    put32(&mut packet, bad_value);
    put16(&mut packet, 0);
    packet.push(major);
    packet.resize(PACKET, 0);
    packet
}

/// Little-endian words of a body, for scripted event fields.
pub fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Keymap snapshot over keycodes 8..=255 holding rows from first, with columns per row.
pub fn keymap(first: u8, columns: u8, rows: &[&[u32]]) -> X11CoreKeymap {
    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let query = X11KeyboardMappingRequest::new(range, first, rows.len() as u16).unwrap();
    let mut symbols = Vec::new();
    for row in rows {
        assert_eq!(row.len(), usize::from(columns));
        symbols.extend(row.iter().flat_map(|symbol| symbol.to_le_bytes()));
    }
    let expected = X11Request {
        sequence: 7,
        opcode: hex_toolkit::x11_keyboard::X11_GET_KEYBOARD_MAPPING_OPCODE,
    };
    X11CoreKeymap::from_reply(query, expected, &core_reply(7, columns, symbols)).unwrap()
}

/// Modifier map over keycodes 8..=255 from eight slots of equal length.
pub fn modifier_map(slots: [&[u8]; 8]) -> X11CoreModifierMap {
    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let per = slots[0].len();
    let mut bytes = Vec::new();
    for slot in slots {
        assert_eq!(slot.len(), per);
        bytes.extend(slot);
    }
    let expected = X11Request {
        sequence: 9,
        opcode: hex_toolkit::x11_keyboard::X11_GET_MODIFIER_MAPPING_OPCODE,
    };
    let query = X11ModifierMappingRequest::new(range);
    X11CoreModifierMap::from_reply(query, expected, &core_reply(9, per as u8, bytes)).unwrap()
}

/// A decoded core reply as the connection would hand it to keyboard parsers.
pub fn core_reply(sequence: u16, detail: u8, additional: Vec<u8>) -> X11Reply {
    let mut header = [0u8; PACKET];
    header[0] = REPLY_CODE;
    header[1] = detail;
    header[2..4].copy_from_slice(&sequence.to_le_bytes());
    header[4..8].copy_from_slice(&((additional.len() / WORD) as u32).to_le_bytes());
    X11Reply {
        sequence,
        header,
        additional,
    }
}

/// A genuine (non-synthetic) core input event on the window at window-relative x/y.
pub fn input_event(
    window: X11Window,
    root: u32,
    kind: X11InputKind,
    detail: u8,
    state: u16,
    position: (i16, i16),
) -> X11Event {
    X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::Input(X11InputEvent {
            kind,
            detail,
            time_ms: 1000,
            root,
            window: window.id(),
            child: 0,
            root_x: position.0,
            root_y: position.1,
            x: position.0,
            y: position.1,
            state,
            same_screen: true,
        }),
    }
}

pub fn key(window: X11Window, root: u32, press: bool, keycode: u8, state: u16) -> X11Event {
    let kind = if press {
        X11InputKind::KeyPress
    } else {
        X11InputKind::KeyRelease
    };
    input_event(window, root, kind, keycode, state, (1, 1))
}
