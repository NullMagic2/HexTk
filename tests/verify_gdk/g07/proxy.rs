//! Module: hex_toolkit.tests.verify_gdk.g07.proxy
//! Purpose: Prove the FakeRandrProxy itself: display files, client refusal, request sequence
//! tracking across BIG-REQUESTS, the rewritten RandR replies and injected events.
//! Created: 2026-11-29
//! Architecture: A raw little-endian X client speaks the core protocol to the proxy socket, so
//! these checks do not depend on HexTk; the gdk_g07 scenario modules rely on them.

use crate::fakes::{FakeSession, FakeX, NATIVE_TIMEOUT};
use crate::xproxy::{EDID_BYTES, FakeEdid, FakeRandrEvent, FakeRandrProxy};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

const WORD: usize = 4;
const MESSAGE_BYTES: usize = 32;
const PROTOCOL_MAJOR: u16 = 11;
const SETUP_HEAD_BYTES: usize = 8;
const SETUP_WORDS: usize = 6;
const SETUP_VENDOR_LENGTH: usize = 24;
const SETUP_FORMAT_COUNT: usize = 29;
const SETUP_FIXED_BYTES: usize = 40;
const SETUP_FORMAT_BYTES: usize = 8;
const REPLY: u8 = 1;
const REPLY_LENGTH: usize = 4;
const REQUEST_LENGTH: usize = 2;
const SEQUENCE: usize = 2;
const ATOM_REPLY_ATOM: usize = 8;
const LIST_PROPERTIES_COUNT: usize = 8;
const FORMAT_BYTES: u8 = 8;
const OPCODE_INTERN_ATOM: u8 = 16;
const OPCODE_QUERY_EXTENSION: u8 = 98;
const OPCODE_NO_OPERATION: u8 = 127;
const EXTENSION_MAJOR: usize = 9;
const EXTENSION_FIRST_EVENT: usize = 10;
const BIG_REQUEST_ENABLE: u8 = 0;
const RR_QUERY_VERSION: u8 = 0;
const RR_SELECT_INPUT: u8 = 4;
const RR_GET_OUTPUT_INFO: u8 = 9;
const RR_LIST_OUTPUT_PROPERTIES: u8 = 10;
const RR_GET_OUTPUT_PROPERTY: u8 = 15;
const RR_RESOURCES_CURRENT: u8 = 25;
const RR_VERSION: [u32; 2] = [1, 5];
const RR_OUTPUT_CHANGE_MASK: u32 = 1 << 2;
const RR_NOTIFY: u8 = 1;
const RESOURCES_CONFIG: usize = 12;
const RESOURCES_CRTC_COUNT: usize = 16;
const OUTPUT_INFO_SUBPIXEL: usize = 25;
const PROPERTY_FORMAT: usize = 1;
const PROPERTY_TYPE: usize = 8;
const PROPERTY_AFTER: usize = 12;
const PROPERTY_ITEMS: usize = 16;
const ATOM_INTEGER: u32 = 19;
const EDID_WORDS: u32 = (EDID_BYTES / WORD) as u32;
/// A property window starting two words before the EDID's end and asking for four words.
const TAIL_OFFSET_WORDS: u32 = EDID_WORDS - 2;
const TAIL_LENGTH_WORDS: u32 = 4;
const OUTPUT_CHANGE_OUTPUT: usize = 16;
const OUTPUT_CHANGE_SUBPIXEL: usize = 31;
/// RandR SubPixelVerticalRGB, an arbitrary in-range order for the rewrite.
const FAKED_ORDER: u8 = 3;
/// A no-operation request in the extended form: header, 32-bit length and one data word.
const BIG_NO_OPERATION_WORDS: u32 = 3;

struct RawClient {
    stream: UnixStream,
    sequence: u16,
}

impl RawClient {
    fn connect(proxy: &FakeRandrProxy) -> UnixStream {
        let stream = UnixStream::connect(proxy.socket_path()).expect("proxy accepts");
        stream.set_read_timeout(Some(NATIVE_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(NATIVE_TIMEOUT)).unwrap();
        stream
    }

    /// Completes a little-endian setup and returns the client with the root window.
    fn open(proxy: &FakeRandrProxy) -> (Self, u32) {
        let mut stream = Self::connect(proxy);
        let mut setup = vec![b'l', 0];
        setup.extend(PROTOCOL_MAJOR.to_le_bytes());
        setup.resize(SETUP_HEAD_BYTES + WORD, 0);
        stream.write_all(&setup).unwrap();
        let mut head = vec![0; SETUP_HEAD_BYTES];
        stream.read_exact(&mut head).unwrap();
        assert_eq!(head[0], REPLY, "the server accepts the proxied client");
        let mut body = vec![0; usize::from(short(&head, SETUP_WORDS)) * WORD];
        stream.read_exact(&mut body).unwrap();
        let reply = [head, body].concat();
        let vendor = usize::from(short(&reply, SETUP_VENDOR_LENGTH));
        let screen = SETUP_FIXED_BYTES
            + vendor
            + (WORD - vendor % WORD) % WORD
            + usize::from(reply[SETUP_FORMAT_COUNT]) * SETUP_FORMAT_BYTES;
        let root = word(&reply, screen);
        (
            Self {
                stream,
                sequence: 0,
            },
            root,
        )
    }

    fn send(&mut self, bytes: &[u8]) -> u16 {
        assert_eq!(bytes.len() % WORD, 0);
        self.stream.write_all(bytes).unwrap();
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    fn request(&mut self, opcode: u8, data: u8, words: &[u32]) -> u16 {
        let length = u16::try_from(words.len() + 1).unwrap();
        let mut bytes = vec![opcode, data];
        bytes.extend(length.to_le_bytes());
        for value in words {
            bytes.extend(value.to_le_bytes());
        }
        self.send(&bytes)
    }

    fn named(&mut self, opcode: u8, data: u8, name: &[u8]) -> u16 {
        let mut bytes = vec![opcode, data, 0, 0];
        bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend([0, 0]);
        bytes.extend(name);
        bytes.resize(bytes.len().div_ceil(WORD) * WORD, 0);
        let words = u16::try_from(bytes.len() / WORD).unwrap();
        bytes[REQUEST_LENGTH..REQUEST_LENGTH + 2].copy_from_slice(&words.to_le_bytes());
        self.send(&bytes)
    }

    fn message(&mut self) -> Vec<u8> {
        let mut message = vec![0; MESSAGE_BYTES];
        self.stream.read_exact(&mut message).unwrap();
        if message[0] == REPLY {
            let mut rest = vec![0; word(&message, REPLY_LENGTH) as usize * WORD];
            self.stream.read_exact(&mut rest).unwrap();
            message.extend(rest);
        }
        message
    }

    /// The reply to the request with this sequence; anything else fails the test.
    fn reply(&mut self, sequence: u16) -> Vec<u8> {
        let message = self.message();
        assert_eq!(message[0], REPLY, "a reply, not {message:?}");
        assert_eq!(short(&message, SEQUENCE), sequence);
        message
    }
}

fn short(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + WORD].try_into().unwrap())
}

#[test]
fn the_proxy_display_owns_its_socket_and_lock_only_while_alive() {
    let mut server = FakeX::plain();
    let proxy = FakeRandrProxy::start(&server);
    let (socket, lock) = (proxy.socket_path().to_owned(), proxy.lock_path().to_owned());
    assert_eq!(
        socket.to_str(),
        Some(format!("/tmp/.X11-unix/X{}", proxy.number()).as_str())
    );
    assert_eq!(
        lock.to_str(),
        Some(format!("/tmp/.X{}-lock", proxy.number()).as_str())
    );
    let owner = std::fs::read_to_string(&lock).unwrap();
    assert_eq!(owner.trim().parse::<u32>().ok(), Some(std::process::id()));
    {
        let session = FakeSession::open_name(&proxy.name());
        let monitor = session.display.get_monitor(0).unwrap();
        assert_eq!(monitor.get_model().as_deref(), Some("screen"));
        assert_eq!(monitor.get_manufacturer(), None, "no EDID was set");
    }
    drop(proxy);
    assert!(
        !socket.exists() && !lock.exists(),
        "Drop removes both files"
    );
    assert!(server.is_running(), "the fake server outlives its proxy");
}

#[test]
fn big_endian_clients_are_refused() {
    let server = FakeX::plain();
    let proxy = FakeRandrProxy::start(&server);
    let mut stream = RawClient::connect(&proxy);
    let mut setup = vec![b'B', 0];
    setup.extend(PROTOCOL_MAJOR.to_be_bytes());
    setup.resize(SETUP_HEAD_BYTES + WORD, 0);
    stream.write_all(&setup).unwrap();
    let mut byte = [0; 1];
    assert!(
        matches!(stream.read(&mut byte), Ok(0) | Err(_)),
        "the proxy closes the connection instead of answering"
    );
}

#[test]
fn sequences_survive_big_requests_and_only_randr_output_replies_are_rewritten() {
    let server = FakeX::plain();
    let proxy = FakeRandrProxy::start(&server);
    let edid = FakeEdid::new("ABC").named("Panel");
    proxy.set_subpixel(FAKED_ORDER);
    proxy.set_edid(Some(&edid));
    let (mut client, root) = RawClient::open(&proxy);
    let query = client.named(OPCODE_QUERY_EXTENSION, 0, b"BIG-REQUESTS");
    let big = client.reply(query)[EXTENSION_MAJOR];
    let enable = client.request(big, BIG_REQUEST_ENABLE, &[]);
    client.reply(enable);
    let query = client.named(OPCODE_QUERY_EXTENSION, 0, b"RANDR");
    let extension = client.reply(query);
    let (randr, first_event) = (extension[EXTENSION_MAJOR], extension[EXTENSION_FIRST_EVENT]);
    let version = client.request(randr, RR_QUERY_VERSION, &RR_VERSION);
    client.reply(version);
    let mut extended = vec![OPCODE_NO_OPERATION, 0, 0, 0];
    extended.extend(BIG_NO_OPERATION_WORDS.to_le_bytes());
    extended.extend(0u32.to_le_bytes());
    client.send(&extended);

    let resources = client.request(randr, RR_RESOURCES_CURRENT, &[root]);
    let resources = client.reply(resources);
    let crtcs = usize::from(short(&resources, RESOURCES_CRTC_COUNT));
    let output = word(&resources, MESSAGE_BYTES + crtcs * WORD);
    let config = word(&resources, RESOURCES_CONFIG);
    let info = client.request(randr, RR_GET_OUTPUT_INFO, &[output, config]);
    assert_eq!(
        client.reply(info)[OUTPUT_INFO_SUBPIXEL],
        FAKED_ORDER,
        "the reply after an extended request is still matched to its request"
    );

    let intern = client.named(OPCODE_INTERN_ATOM, 1, b"EDID");
    let atom = word(&client.reply(intern), ATOM_REPLY_ATOM);
    assert_ne!(atom, 0, "the proxy interned EDID on the server");
    let listed = client.request(randr, RR_LIST_OUTPUT_PROPERTIES, &[output]);
    let listed = client.reply(listed);
    let count = usize::from(short(&listed, LIST_PROPERTIES_COUNT));
    assert!((0..count).any(|index| word(&listed, MESSAGE_BYTES + index * WORD) == atom));
    let property = |offset: u32, length: u32| [output, atom, 0, offset, length, 0];
    let whole = client.request(randr, RR_GET_OUTPUT_PROPERTY, &property(0, EDID_WORDS));
    let whole = client.reply(whole);
    assert_eq!(whole[PROPERTY_FORMAT], FORMAT_BYTES);
    assert_eq!(word(&whole, PROPERTY_TYPE), ATOM_INTEGER);
    assert_eq!(word(&whole, PROPERTY_AFTER), 0);
    assert_eq!(word(&whole, PROPERTY_ITEMS) as usize, EDID_BYTES);
    assert_eq!(whole[MESSAGE_BYTES..], edid.bytes()[..]);
    let bytes = edid.bytes();
    assert_eq!(
        bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        0,
        "the synthetic EDID is checksummed"
    );
    let tail = client.request(
        randr,
        RR_GET_OUTPUT_PROPERTY,
        &property(TAIL_OFFSET_WORDS, TAIL_LENGTH_WORDS),
    );
    let tail = client.reply(tail);
    let tail_start = TAIL_OFFSET_WORDS as usize * WORD;
    assert_eq!(
        word(&tail, PROPERTY_ITEMS) as usize,
        EDID_BYTES - tail_start
    );
    assert_eq!(tail[MESSAGE_BYTES..], bytes[tail_start..]);
    assert_eq!(proxy.edid_replies(), 2);

    assert_eq!(
        proxy.notify(FakeRandrEvent::OutputChange),
        0,
        "nothing goes to a client that selected no RandR events"
    );
    client.request(randr, RR_SELECT_INPUT, &[root, RR_OUTPUT_CHANGE_MASK]);
    let sync = client.named(OPCODE_INTERN_ATOM, 1, b"EDID");
    client.reply(sync);
    assert_eq!(proxy.notify(FakeRandrEvent::OutputProperty), 0);
    assert_eq!(proxy.notify(FakeRandrEvent::OutputChange), 1);
    let event = client.message();
    assert_eq!(event[0], first_event + RR_NOTIFY);
    assert_eq!(
        short(&event, SEQUENCE),
        sync,
        "the last sequence the client saw"
    );
    assert_eq!(word(&event, OUTPUT_CHANGE_OUTPUT), output);
    assert_eq!(event[OUTPUT_CHANGE_SUBPIXEL], FAKED_ORDER);
}
