//! Module: hex_toolkit.tests.verify_gdk.xproxy
//! Purpose: Give a FakeX server output EDID and subpixel data that Xvfb cannot provide.
//! Created: 2026-11-29
//! Architecture: FakeRandrProxy listens on /tmp/.X11-unix/X<N> (lock /tmp/.X<N>-lock, claimed
//! with O_EXCL) and forwards every byte between little-endian clients and one FakeX server, one
//! thread pair per client. It counts request sequences (BIG-REQUESTS too), learns the RANDR
//! opcode, event base and EDID atom on its own connection, and rewrites only RRGetOutputInfo's
//! subpixel order, RRListOutputProperties and EDID RRGetOutputProperty replies. Its handle
//! changes those values and injects RRNotify or RRScreenChangeNotify at message boundaries with
//! the client's last sequence. Drop stops and joins every thread and removes both files.

use crate::fakes::{FakeX, LiveServerSlot, NATIVE_TIMEOUT};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Display numbers the proxy may claim; well above Xvfb's and the dummy Xorg's choices.
const FIRST_PROXY_DISPLAY: u32 = 300;
const LAST_PROXY_DISPLAY: u32 = 399;
const SOCKET_DIRECTORY: &str = "/tmp/.X11-unix";
const ABSTRACT_SOCKETS: &str = "/proc/net/unix";
const LOCK_MODE: u32 = 0o444;
/// Reads wake this often to notice Drop; the accept loop polls at the same step.
const READ_SLICE: Duration = Duration::from_millis(50);
const ACCEPT_STEP: Duration = Duration::from_millis(5);

const LITTLE_ENDIAN: u8 = b'l';
const WORD: usize = 4;
const MESSAGE_BYTES: usize = 32;
const SETUP_REQUEST_BYTES: usize = 12;
const SETUP_AUTH_NAME_LENGTH: usize = 6;
const SETUP_AUTH_DATA_LENGTH: usize = 8;
const SETUP_REPLY_HEAD_BYTES: usize = 8;
const SETUP_REPLY_WORDS: usize = 6;
const SETUP_SUCCESS: u8 = 1;
const SETUP_VENDOR_LENGTH: usize = 24;
const SETUP_FORMAT_COUNT: usize = 29;
const SETUP_FIXED_BYTES: usize = 40;
const SETUP_FORMAT_BYTES: usize = 8;
const SCREEN_ROOT: usize = 0;
const SCREEN_PIXEL_SIZE: usize = 20;
const PROTOCOL_MAJOR: u16 = 11;
const REQUEST_HEAD_BYTES: usize = 4;
const REQUEST_LENGTH: usize = 2;
const MESSAGE_ERROR: u8 = 0;
const MESSAGE_REPLY: u8 = 1;
const MESSAGE_SEQUENCE: usize = 2;
const REPLY_LENGTH: usize = 4;
const SEND_EVENT_BIT: u8 = 0x80;
const KEYMAP_NOTIFY: u8 = 11;
const GENERIC_EVENT: u8 = 35;
const OPCODE_INTERN_ATOM: u8 = 16;
const OPCODE_QUERY_EXTENSION: u8 = 98;
const ATOM_REPLY_ATOM: usize = 8;
const EXTENSION_PRESENT: usize = 8;
const EXTENSION_MAJOR: usize = 9;
const EXTENSION_FIRST_EVENT: usize = 10;
const RANDR_NAME: &[u8] = b"RANDR";
const EDID_NAME: &[u8] = b"EDID";
const ATOM_INTEGER: u32 = 19;
const FORMAT_BYTES: u8 = 8;

const RR_SELECT_INPUT: u8 = 4;
const RR_GET_OUTPUT_INFO: u8 = 9;
const RR_LIST_OUTPUT_PROPERTIES: u8 = 10;
const RR_GET_OUTPUT_PROPERTY: u8 = 15;
const SELECT_INPUT_MASK: usize = 8;
const OUTPUT_INFO_OUTPUT: usize = 4;
const OUTPUT_INFO_CRTC: usize = 12;
const OUTPUT_INFO_SUBPIXEL: usize = 25;
const LIST_PROPERTIES_COUNT: usize = 8;
const PROPERTY_QUERY_ATOM: usize = 8;
const PROPERTY_QUERY_OFFSET: usize = 16;
const PROPERTY_QUERY_LENGTH: usize = 20;
const PROPERTY_REPLY_TYPE: usize = 8;
const PROPERTY_REPLY_AFTER: usize = 12;
const PROPERTY_REPLY_ITEMS: usize = 16;
const RR_SCREEN_CHANGE_NOTIFY: u8 = 0;
const RR_NOTIFY: u8 = 1;
const RR_NOTIFY_OUTPUT_CHANGE: u8 = 1;
const RR_NOTIFY_OUTPUT_PROPERTY: u8 = 2;
const RR_SCREEN_CHANGE_MASK: u16 = 1;
const RR_OUTPUT_CHANGE_MASK: u16 = 1 << 2;
const RR_OUTPUT_PROPERTY_MASK: u16 = 1 << 3;
const RR_ROTATE_0: u16 = 1;
const RR_CONNECTED: u8 = 0;
const RR_PROPERTY_NEW_VALUE: u8 = 0;

/// EDID 1.4 block: header, packed manufacturer letters, product code, version, four 18-byte
/// descriptors (display name tag 0xfc, dummy tag 0x10) and a checksum making the sum zero.
pub const EDID_BYTES: usize = 128;
const EDID_HEADER: [u8; 8] = [0, 255, 255, 255, 255, 255, 255, 0];
const EDID_MANUFACTURER: usize = 8;
const EDID_PRODUCT: usize = 10;
const EDID_PRODUCT_CODE: u16 = 0x1234;
const EDID_VERSION: usize = 18;
const EDID_VERSION_1_4: [u8; 2] = [1, 4];
const EDID_DESCRIPTORS: [usize; 4] = [54, 72, 90, 108];
const EDID_DESCRIPTOR_BYTES: usize = 18;
const EDID_DESCRIPTOR_TEXT: usize = 5;
const EDID_NAME_TAG: u8 = 0xfc;
const EDID_DUMMY_TAG: u8 = 0x10;
const EDID_TAG: usize = 3;
const EDID_TEXT_BYTES: usize = 13;
const EDID_CHECKSUM: usize = 127;
const EDID_LETTER_BITS: u16 = 5;

/// An output EDID: three manufacturer letters, an optional display name and a valid or
/// deliberately broken checksum.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FakeEdid {
    manufacturer: [u8; 3],
    name: Option<String>,
    valid_checksum: bool,
}

impl FakeEdid {
    pub fn new(manufacturer: &str) -> Self {
        let letters: [u8; 3] = manufacturer
            .as_bytes()
            .try_into()
            .expect("three manufacturer letters");
        assert!(letters.iter().all(u8::is_ascii_uppercase), "letters A..Z");
        Self {
            manufacturer: letters,
            name: None,
            valid_checksum: true,
        }
    }

    pub fn named(mut self, name: &str) -> Self {
        assert!(
            name.len() <= EDID_TEXT_BYTES && name.is_ascii(),
            "short ASCII name"
        );
        self.name = Some(name.to_owned());
        self
    }

    pub fn with_bad_checksum(mut self) -> Self {
        self.valid_checksum = false;
        self
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut edid = vec![0; EDID_BYTES];
        edid[..EDID_HEADER.len()].copy_from_slice(&EDID_HEADER);
        let code = self.manufacturer.iter().fold(0u16, |code, letter| {
            (code << EDID_LETTER_BITS) | u16::from(letter - b'A' + 1)
        });
        edid[EDID_MANUFACTURER..EDID_MANUFACTURER + 2].copy_from_slice(&code.to_be_bytes());
        edid[EDID_PRODUCT..EDID_PRODUCT + 2].copy_from_slice(&EDID_PRODUCT_CODE.to_le_bytes());
        edid[EDID_VERSION..EDID_VERSION + 2].copy_from_slice(&EDID_VERSION_1_4);
        for (index, offset) in EDID_DESCRIPTORS.into_iter().enumerate() {
            let descriptor = &mut edid[offset..offset + EDID_DESCRIPTOR_BYTES];
            match (&self.name, index) {
                (Some(name), 1) => {
                    descriptor[EDID_TAG] = EDID_NAME_TAG;
                    let text = &mut descriptor[EDID_DESCRIPTOR_TEXT..];
                    text.fill(b' ');
                    text[..name.len()].copy_from_slice(name.as_bytes());
                    if name.len() < EDID_TEXT_BYTES {
                        text[name.len()] = b'\n';
                    }
                }
                _ => descriptor[EDID_TAG] = EDID_DUMMY_TAG,
            }
        }
        let sum = edid[..EDID_CHECKSUM]
            .iter()
            .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        edid[EDID_CHECKSUM] = 0u8.wrapping_sub(sum);
        if !self.valid_checksum {
            edid[EDID_CHECKSUM] ^= 1;
        }
        edid
    }
}

/// The RandR events a FakeRandrProxy handle can inject.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FakeRandrEvent {
    ScreenChange,
    OutputChange,
    OutputProperty,
}

impl FakeRandrEvent {
    const fn mask(self) -> u16 {
        match self {
            Self::ScreenChange => RR_SCREEN_CHANGE_MASK,
            Self::OutputChange => RR_OUTPUT_CHANGE_MASK,
            Self::OutputProperty => RR_OUTPUT_PROPERTY_MASK,
        }
    }
}

// What the proxy learned on its own upstream connection.
#[derive(Clone, Copy, Debug)]
struct Upstream {
    randr_major: u8,
    event_base: u8,
    edid_atom: u32,
    root: u32,
    pixels: (u16, u16),
    millimeters: (u16, u16),
}

#[derive(Clone, Debug, Default)]
struct Faked {
    subpixel: u8,
    edid: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug)]
enum Pending {
    OutputInfo,
    ListProperties,
    Edid { offset: u32, length: u32 },
}

// The client's write side: only whole messages are written under this lock.
struct Downstream {
    stream: UnixStream,
    last_sequence: u16,
    ready: bool,
}

struct Link {
    down: Mutex<Downstream>,
    pending: Mutex<HashMap<u16, Pending>>,
    randr_mask: AtomicU16,
    output: AtomicU32,
    crtc: AtomicU32,
    sockets: [UnixStream; 2],
}

impl Link {
    fn close(&self) {
        for socket in &self.sockets {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}

struct Shared {
    upstream: Upstream,
    upstream_path: PathBuf,
    faked: Mutex<Faked>,
    links: Mutex<Vec<Arc<Link>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    stopping: AtomicBool,
    edid_replies: AtomicUsize,
}

/// A RandR-rewriting proxy display in front of one FakeX; see the module header.
pub struct FakeRandrProxy {
    number: u32,
    shared: Arc<Shared>,
    acceptor: Option<JoinHandle<()>>,
    lock_path: PathBuf,
    socket_path: PathBuf,
    _slot: LiveServerSlot,
}

impl FakeRandrProxy {
    pub fn start(server: &FakeX) -> Self {
        let slot = LiveServerSlot::reserve();
        let upstream_path = Path::new(SOCKET_DIRECTORY).join(format!("X{}", server.number()));
        let upstream = learn_upstream(&upstream_path);
        let (number, listener, lock_path, socket_path) = claim_display();
        listener
            .set_nonblocking(true)
            .expect("nonblocking proxy listener");
        let shared = Arc::new(Shared {
            upstream,
            upstream_path,
            faked: Mutex::new(Faked::default()),
            links: Mutex::new(Vec::new()),
            threads: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            edid_replies: AtomicUsize::new(0),
        });
        let accepting = shared.clone();
        let acceptor = std::thread::spawn(move || accept_clients(&listener, &accepting));
        Self {
            number,
            shared,
            acceptor: Some(acceptor),
            lock_path,
            socket_path,
            _slot: slot,
        }
    }

    pub fn number(&self) -> u32 {
        self.number
    }

    pub fn name(&self) -> String {
        format!(":{}", self.number)
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    /// The RandR subpixel order later RRGetOutputInfo replies carry; any byte, in range or not.
    pub fn set_subpixel(&self, order: u8) {
        self.shared.faked.lock().expect("proxy state").subpixel = order;
    }

    /// The EDID later EDID property replies carry; None leaves the server's empty answer.
    pub fn set_edid(&self, edid: Option<&FakeEdid>) {
        self.shared.faked.lock().expect("proxy state").edid = edid.map(FakeEdid::bytes);
    }

    /// EDID property replies the proxy synthesised so far.
    pub fn edid_replies(&self) -> usize {
        self.shared.edid_replies.load(Ordering::SeqCst)
    }

    /// Injects the event into every client whose RRSelectInput mask selects it, after any
    /// message already forwarded; returns how many clients received it.
    pub fn notify(&self, event: FakeRandrEvent) -> usize {
        let links = self.shared.links.lock().expect("proxy links").clone();
        let subpixel = self.shared.faked.lock().expect("proxy state").subpixel;
        let mut reached = 0;
        for link in links {
            if link.randr_mask.load(Ordering::SeqCst) & event.mask() == 0 {
                continue;
            }
            let bytes = event_bytes(event, &self.shared.upstream, &link, subpixel);
            let mut down = link.down.lock().expect("client writer");
            if !down.ready {
                continue;
            }
            let mut message = bytes;
            message[MESSAGE_SEQUENCE..MESSAGE_SEQUENCE + 2]
                .copy_from_slice(&down.last_sequence.to_le_bytes());
            if down.stream.write_all(&message).is_ok() {
                reached += 1;
            }
        }
        reached
    }
}

impl Drop for FakeRandrProxy {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        if let Some(acceptor) = self.acceptor.take() {
            let _ = acceptor.join();
        }
        for link in self.shared.links.lock().expect("proxy links").iter() {
            link.close();
        }
        let threads = std::mem::take(&mut *self.shared.threads.lock().expect("proxy threads"));
        for thread in threads {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

fn pad(length: usize) -> usize {
    (WORD - length % WORD) % WORD
}

fn short(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + WORD].try_into().expect("four bytes"))
}

fn abstract_socket_in_use(number: u32) -> bool {
    let name = format!("@{SOCKET_DIRECTORY}/X{number}");
    std::fs::read_to_string(ABSTRACT_SOCKETS)
        .map(|table| {
            table
                .lines()
                .any(|line| line.split_whitespace().last() == Some(name.as_str()))
        })
        .unwrap_or(true)
}

// The first number with no socket (file or abstract) whose lock this process creates itself.
fn claim_display() -> (u32, UnixListener, PathBuf, PathBuf) {
    for number in FIRST_PROXY_DISPLAY..=LAST_PROXY_DISPLAY {
        let socket_path = Path::new(SOCKET_DIRECTORY).join(format!("X{number}"));
        if socket_path.exists() || abstract_socket_in_use(number) {
            continue;
        }
        let lock_path = PathBuf::from(format!("/tmp/.X{number}-lock"));
        let Ok(mut lock) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(LOCK_MODE)
            .open(&lock_path)
        else {
            continue;
        };
        if lock
            .write_all(format!("{:>10}\n", std::process::id()).as_bytes())
            .is_err()
        {
            let _ = std::fs::remove_file(&lock_path);
            continue;
        }
        match UnixListener::bind(&socket_path) {
            Ok(listener) => return (number, listener, lock_path, socket_path),
            Err(_) => {
                let _ = std::fs::remove_file(&lock_path);
            }
        }
    }
    panic!("no free proxy display in {FIRST_PROXY_DISPLAY}..={LAST_PROXY_DISPLAY}");
}

fn connect_upstream(path: &Path) -> UnixStream {
    let stream = UnixStream::connect(path).expect("the fake server accepts the proxy");
    stream
        .set_read_timeout(Some(NATIVE_TIMEOUT))
        .expect("upstream read timeout");
    stream
        .set_write_timeout(Some(NATIVE_TIMEOUT))
        .expect("upstream write timeout");
    stream
}

fn read_reply(stream: &mut UnixStream) -> Vec<u8> {
    loop {
        let mut message = vec![0; MESSAGE_BYTES];
        stream.read_exact(&mut message).expect("upstream reply");
        match message[0] {
            MESSAGE_REPLY => {
                let extra = word(&message, REPLY_LENGTH) as usize * WORD;
                let mut rest = vec![0; extra];
                stream.read_exact(&mut rest).expect("upstream reply body");
                message.extend(rest);
                return message;
            }
            MESSAGE_ERROR => panic!("upstream refuses a proxy query: {message:?}"),
            _ => {}
        }
    }
}

fn named_request(opcode: u8, data: u8, name: &[u8]) -> Vec<u8> {
    let words = (REQUEST_HEAD_BYTES * 2 + name.len() + pad(name.len())) / WORD;
    let mut request = vec![opcode, data];
    request.extend(u16::try_from(words).expect("short request").to_le_bytes());
    request.extend(u16::try_from(name.len()).expect("short name").to_le_bytes());
    request.extend([0, 0]);
    request.extend(name);
    request.resize(words * WORD, 0);
    request
}

// One short connection: setup, QueryExtension RANDR and InternAtom EDID (created so clients
// that intern it only if it exists find it).
fn learn_upstream(path: &Path) -> Upstream {
    let mut stream = connect_upstream(path);
    let mut setup = vec![LITTLE_ENDIAN, 0];
    setup.extend(PROTOCOL_MAJOR.to_le_bytes());
    setup.resize(SETUP_REQUEST_BYTES, 0);
    stream.write_all(&setup).expect("proxy setup request");
    let mut head = vec![0; SETUP_REPLY_HEAD_BYTES];
    stream.read_exact(&mut head).expect("proxy setup reply");
    assert_eq!(head[0], SETUP_SUCCESS, "the fake server accepts the proxy");
    let mut reply = vec![0; usize::from(short(&head, SETUP_REPLY_WORDS)) * WORD];
    stream.read_exact(&mut reply).expect("proxy setup body");
    let reply = [head, reply].concat();
    let vendor = usize::from(short(&reply, SETUP_VENDOR_LENGTH));
    let screen = SETUP_FIXED_BYTES
        + vendor
        + pad(vendor)
        + usize::from(reply[SETUP_FORMAT_COUNT]) * SETUP_FORMAT_BYTES;
    let size = screen + SCREEN_PIXEL_SIZE;
    stream
        .write_all(&named_request(OPCODE_QUERY_EXTENSION, 0, RANDR_NAME))
        .expect("RANDR query");
    let extension = read_reply(&mut stream);
    assert_eq!(extension[EXTENSION_PRESENT], 1, "the fake server has RANDR");
    stream
        .write_all(&named_request(OPCODE_INTERN_ATOM, 0, EDID_NAME))
        .expect("EDID atom");
    let atom = read_reply(&mut stream);
    Upstream {
        randr_major: extension[EXTENSION_MAJOR],
        event_base: extension[EXTENSION_FIRST_EVENT],
        edid_atom: word(&atom, ATOM_REPLY_ATOM),
        root: word(&reply, screen + SCREEN_ROOT),
        pixels: (short(&reply, size), short(&reply, size + 2)),
        millimeters: (short(&reply, size + 4), short(&reply, size + 6)),
    }
}

fn accept_clients(listener: &UnixListener, shared: &Arc<Shared>) {
    while !shared.stopping.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((client, _)) => start_link(client, shared),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(ACCEPT_STEP);
            }
            Err(_) => return,
        }
    }
}

fn start_link(client: UnixStream, shared: &Arc<Shared>) {
    let Ok(server) = UnixStream::connect(&shared.upstream_path) else {
        return;
    };
    let configured = [&client, &server].iter().all(|stream| {
        stream.set_nonblocking(false).is_ok()
            && stream.set_read_timeout(Some(READ_SLICE)).is_ok()
            && stream.set_write_timeout(Some(NATIVE_TIMEOUT)).is_ok()
    });
    let clones = (
        client.try_clone(),
        server.try_clone(),
        client.try_clone(),
        server.try_clone(),
    );
    let (Ok(client_reader), Ok(server_reader), Ok(client_socket), Ok(server_socket)) = clones
    else {
        return;
    };
    if !configured {
        return;
    }
    let link = Arc::new(Link {
        down: Mutex::new(Downstream {
            stream: client,
            last_sequence: 0,
            ready: false,
        }),
        pending: Mutex::new(HashMap::new()),
        randr_mask: AtomicU16::new(0),
        output: AtomicU32::new(0),
        crtc: AtomicU32::new(0),
        sockets: [client_socket, server_socket],
    });
    shared.links.lock().expect("proxy links").push(link.clone());
    let (requests, replies) = (shared.clone(), shared.clone());
    let request_link = link.clone();
    let forward = std::thread::spawn(move || {
        forward_requests(client_reader, server, &request_link, &requests);
        request_link.close();
    });
    let backward = std::thread::spawn(move || {
        forward_replies(server_reader, &link, &replies);
        link.close();
    });
    let mut threads = shared.threads.lock().expect("proxy threads");
    threads.push(forward);
    threads.push(backward);
}

// Fills the buffer, waking every READ_SLICE to notice Drop; false on end of stream or stop.
fn fill(stream: &mut UnixStream, buffer: &mut [u8], shared: &Shared) -> bool {
    let mut done = 0;
    while done < buffer.len() {
        if shared.stopping.load(Ordering::SeqCst) {
            return false;
        }
        match stream.read(&mut buffer[done..]) {
            Ok(0) => return false,
            Ok(read) => done += read,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(_) => return false,
        }
    }
    true
}

fn read_bytes(stream: &mut UnixStream, length: usize, shared: &Shared) -> Option<Vec<u8>> {
    let mut buffer = vec![0; length];
    fill(stream, &mut buffer, shared).then_some(buffer)
}

fn forward_requests(mut client: UnixStream, mut server: UnixStream, link: &Link, shared: &Shared) {
    let Some(setup) = read_bytes(&mut client, SETUP_REQUEST_BYTES, shared) else {
        return;
    };
    if setup[0] != LITTLE_ENDIAN {
        return;
    }
    let name = usize::from(short(&setup, SETUP_AUTH_NAME_LENGTH));
    let data = usize::from(short(&setup, SETUP_AUTH_DATA_LENGTH));
    let Some(auth) = read_bytes(&mut client, name + pad(name) + data + pad(data), shared) else {
        return;
    };
    if server.write_all(&[setup, auth].concat()).is_err() {
        return;
    }
    let mut sequence = 0u16;
    loop {
        let Some(head) = read_bytes(&mut client, REQUEST_HEAD_BYTES, shared) else {
            return;
        };
        let mut words = usize::from(short(&head, REQUEST_LENGTH));
        let mut extended = Vec::new();
        if words == 0 {
            let Some(length) = read_bytes(&mut client, WORD, shared) else {
                return;
            };
            words = word(&length, 0) as usize;
            extended = length;
        }
        let Some(body_length) = (words * WORD).checked_sub(head.len() + extended.len()) else {
            return;
        };
        let Some(body) = read_bytes(&mut client, body_length, shared) else {
            return;
        };
        sequence = sequence.wrapping_add(1);
        // Field offsets below follow the normal header, so the extended length word is skipped.
        let request = [head.as_slice(), body.as_slice()].concat();
        note_request(&request, sequence, link, &shared.upstream);
        if server.write_all(&[head, extended, body].concat()).is_err() {
            return;
        }
    }
}

fn note_request(request: &[u8], sequence: u16, link: &Link, upstream: &Upstream) {
    if request[0] != upstream.randr_major {
        return;
    }
    let pending = match request[1] {
        RR_SELECT_INPUT if request.len() >= SELECT_INPUT_MASK + 2 => {
            let mask = short(request, SELECT_INPUT_MASK);
            link.randr_mask.store(mask, Ordering::SeqCst);
            None
        }
        RR_GET_OUTPUT_INFO if request.len() >= OUTPUT_INFO_OUTPUT + WORD => {
            let output = word(request, OUTPUT_INFO_OUTPUT);
            link.output.store(output, Ordering::SeqCst);
            Some(Pending::OutputInfo)
        }
        RR_LIST_OUTPUT_PROPERTIES => Some(Pending::ListProperties),
        RR_GET_OUTPUT_PROPERTY
            if request.len() >= PROPERTY_QUERY_LENGTH + WORD
                && word(request, PROPERTY_QUERY_ATOM) == upstream.edid_atom =>
        {
            Some(Pending::Edid {
                offset: word(request, PROPERTY_QUERY_OFFSET),
                length: word(request, PROPERTY_QUERY_LENGTH),
            })
        }
        _ => None,
    };
    if let Some(pending) = pending {
        link.pending
            .lock()
            .expect("pending replies")
            .insert(sequence, pending);
    }
}

fn forward_replies(mut server: UnixStream, link: &Link, shared: &Shared) {
    let Some(head) = read_bytes(&mut server, SETUP_REPLY_HEAD_BYTES, shared) else {
        return;
    };
    let Some(body) = read_bytes(
        &mut server,
        usize::from(short(&head, SETUP_REPLY_WORDS)) * WORD,
        shared,
    ) else {
        return;
    };
    {
        let mut down = link.down.lock().expect("client writer");
        if down
            .stream
            .write_all(&[head.as_slice(), &body].concat())
            .is_err()
        {
            return;
        }
        down.ready = head[0] == SETUP_SUCCESS;
    }
    loop {
        let Some(mut message) = read_bytes(&mut server, MESSAGE_BYTES, shared) else {
            return;
        };
        let kind = message[0] & !SEND_EVENT_BIT;
        if message[0] == MESSAGE_REPLY || kind == GENERIC_EVENT {
            let extra = word(&message, REPLY_LENGTH) as usize * WORD;
            let Some(rest) = read_bytes(&mut server, extra, shared) else {
                return;
            };
            message.extend(rest);
        }
        let sequence = short(&message, MESSAGE_SEQUENCE);
        if matches!(message[0], MESSAGE_REPLY | MESSAGE_ERROR) {
            let pending = link
                .pending
                .lock()
                .expect("pending replies")
                .remove(&sequence);
            if let (MESSAGE_REPLY, Some(pending)) = (message[0], pending) {
                message = rewrite_reply(message, pending, link, shared);
            }
        }
        let mut down = link.down.lock().expect("client writer");
        if down.stream.write_all(&message).is_err() {
            return;
        }
        if kind != KEYMAP_NOTIFY {
            down.last_sequence = sequence;
        }
    }
}

fn rewrite_reply(mut reply: Vec<u8>, pending: Pending, link: &Link, shared: &Shared) -> Vec<u8> {
    let faked = shared.faked.lock().expect("proxy state").clone();
    match pending {
        Pending::OutputInfo if reply.len() > OUTPUT_INFO_SUBPIXEL => {
            link.crtc
                .store(word(&reply, OUTPUT_INFO_CRTC), Ordering::SeqCst);
            reply[OUTPUT_INFO_SUBPIXEL] = faked.subpixel;
            reply
        }
        Pending::ListProperties if faked.edid.is_some() => {
            let count = usize::from(short(&reply, LIST_PROPERTIES_COUNT));
            let edid = shared.upstream.edid_atom;
            let listed = (0..count).any(|index| word(&reply, MESSAGE_BYTES + index * WORD) == edid);
            if listed {
                return reply;
            }
            reply.truncate(MESSAGE_BYTES + count * WORD);
            reply.extend(edid.to_le_bytes());
            let count = u16::try_from(count + 1).expect("property count");
            reply[REPLY_LENGTH..REPLY_LENGTH + WORD]
                .copy_from_slice(&u32::from(count).to_le_bytes());
            reply[LIST_PROPERTIES_COUNT..LIST_PROPERTIES_COUNT + 2]
                .copy_from_slice(&count.to_le_bytes());
            reply
        }
        Pending::Edid { offset, length } => match faked.edid {
            Some(edid) => {
                shared.edid_replies.fetch_add(1, Ordering::SeqCst);
                property_reply(&reply, &edid, offset, length)
            }
            None => reply,
        },
        _ => reply,
    }
}

// An 8-bit INTEGER property reply for the requested 32-bit-unit window of the EDID.
fn property_reply(original: &[u8], edid: &[u8], offset: u32, length: u32) -> Vec<u8> {
    let start = (offset as usize).saturating_mul(WORD).min(edid.len());
    let end = start
        .saturating_add((length as usize).saturating_mul(WORD))
        .min(edid.len());
    let data = &edid[start..end];
    let mut reply = vec![0; MESSAGE_BYTES];
    reply[0] = MESSAGE_REPLY;
    reply[1] = FORMAT_BYTES;
    reply[MESSAGE_SEQUENCE..MESSAGE_SEQUENCE + 2]
        .copy_from_slice(&original[MESSAGE_SEQUENCE..MESSAGE_SEQUENCE + 2]);
    let units = u32::try_from(data.len()).expect("EDID length");
    let words = u32::try_from((data.len() + pad(data.len())) / WORD).expect("EDID words");
    let after = u32::try_from(edid.len() - end).expect("EDID remainder");
    for (offset, value) in [
        (REPLY_LENGTH, words),
        (PROPERTY_REPLY_TYPE, ATOM_INTEGER),
        (PROPERTY_REPLY_AFTER, after),
        (PROPERTY_REPLY_ITEMS, units),
    ] {
        reply[offset..offset + WORD].copy_from_slice(&value.to_le_bytes());
    }
    reply.extend(data);
    reply.resize(MESSAGE_BYTES + words as usize * WORD, 0);
    reply
}

// Wire layouts of RRScreenChangeNotify and the RRNotify OutputChange and OutputProperty
// subcodes; the sequence is filled in when the event is written.
fn event_bytes(event: FakeRandrEvent, upstream: &Upstream, link: &Link, subpixel: u8) -> Vec<u8> {
    let output = link.output.load(Ordering::SeqCst);
    let mut bytes = Vec::with_capacity(MESSAGE_BYTES);
    match event {
        FakeRandrEvent::ScreenChange => {
            bytes.extend([
                upstream.event_base + RR_SCREEN_CHANGE_NOTIFY,
                RR_ROTATE_0 as u8,
            ]);
            bytes.extend([0; 2 + 2 * WORD]);
            bytes.extend(upstream.root.to_le_bytes());
            bytes.extend(upstream.root.to_le_bytes());
            bytes.extend(0u16.to_le_bytes());
            bytes.extend(u16::from(subpixel).to_le_bytes());
            for value in [
                upstream.pixels.0,
                upstream.pixels.1,
                upstream.millimeters.0,
                upstream.millimeters.1,
            ] {
                bytes.extend(value.to_le_bytes());
            }
        }
        FakeRandrEvent::OutputChange => {
            bytes.extend([upstream.event_base + RR_NOTIFY, RR_NOTIFY_OUTPUT_CHANGE]);
            bytes.extend([0; 2 + 2 * WORD]);
            for value in [upstream.root, output, link.crtc.load(Ordering::SeqCst), 0] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend(RR_ROTATE_0.to_le_bytes());
            bytes.extend([RR_CONNECTED, subpixel]);
        }
        FakeRandrEvent::OutputProperty => {
            bytes.extend([
                upstream.event_base + RR_NOTIFY,
                RR_NOTIFY_OUTPUT_PROPERTY,
                0,
                0,
            ]);
            for value in [upstream.root, output, upstream.edid_atom, 0] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.push(RR_PROPERTY_NEW_VALUE);
        }
    }
    bytes.resize(MESSAGE_BYTES, 0);
    bytes
}
