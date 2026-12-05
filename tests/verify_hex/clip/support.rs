//! Module: hex_toolkit.tests.verify_hex.clip.support
//! Purpose: Share clip-impl helpers: selection workers, raw MULTIPLE/INCR owner steps, faulty
//! wakers and a relay that stalls a session connection after a counted number of replies.
//! Created: 2026-11-30
//! Architecture: Builds on the h03b raw selection peer. Every native wait is bounded and every
//! selection is a test-created atom on the runner's Xvfb. Faulty wakers use static raw vtables
//! whose clone, wake or drop panics, so scheduling faults reach the library deterministically.
//! The relay sits between a session and Xvfb on a socketpair and stops forwarding server bytes
//! once an allowance of replies is spent, so a later barrier fails at a known point.
#![allow(unsafe_code)]

pub use crate::hex_h03b_support::{
    NATIVE_WAIT, POLL_STEP, SelectionPeer, atom_name, connect, next_event, wait, window, words,
};
use hex_toolkit::x11::{
    X11Atom, X11Connection, X11Display, X11EventKind, X11EventMask, X11PeerWindow, X11PropertyData,
    X11PropertyState, X11SelectionRequestEvent,
};
use hex_toolkit::x11_selection::{
    X11SelectionFuture, X11SelectionOffer, X11SelectionOperation, X11SelectionReply,
    X11SelectionSession, X11SelectionWorker,
};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{RawWaker, RawWakerVTable, Waker};
use std::thread;
use std::time::Duration;

/// One whole property read: the connection's 16 KiB ceiling in 32-bit units.
const PROPERTY_READ_UNITS: u32 = 4096;
const REPLY_TYPE: u8 = 1;
const GENERIC_EVENT_TYPE: u8 = 35;
const PACKET_BYTES: usize = 32;
/// Clears the SendEvent bit of an event code.
const EVENT_CODE_MASK: u8 = 0x7f;
const SETUP_PREFIX_BYTES: usize = 8;
const WORD: usize = 4;
/// Socket timeout of a relayed session: a stalled barrier fails after this.
pub const RELAY_IO_TIMEOUT: Duration = Duration::from_millis(400);

pub fn session_worker() -> X11SelectionWorker {
    X11SelectionWorker::with_factory(|| {
        let mut connection = connect();
        let window = window(&mut connection, X11EventMask::DEFAULT);
        X11SelectionSession::new(connection, window)
    })
    .unwrap()
}

pub fn run(worker: &X11SelectionWorker, operation: X11SelectionOperation) -> X11SelectionReply {
    let mut future = worker.submit(operation).unwrap();
    wait(&mut future).expect("selection job succeeds")
}

pub fn worker_atom(worker: &X11SelectionWorker, name: &str) -> X11Atom {
    match run(worker, X11SelectionOperation::InternAtom(atom_name(name))) {
        X11SelectionReply::Atom(atom) => atom,
        other => panic!("unexpected {other:?}"),
    }
}

pub fn server_time(worker: &X11SelectionWorker) -> u32 {
    match run(worker, X11SelectionOperation::ServerTime) {
        X11SelectionReply::ServerTime(time) => time,
        other => panic!("unexpected {other:?}"),
    }
}

pub fn claim(worker: &X11SelectionWorker, selection: &str, offer: Arc<X11SelectionOffer>) -> bool {
    let selection = worker_atom(worker, selection);
    let time_ms = server_time(worker);
    match run(
        worker,
        X11SelectionOperation::Claim {
            selection,
            offer,
            time_ms,
        },
    ) {
        X11SelectionReply::Claimed(report) => report.confirmed,
        other => panic!("unexpected {other:?}"),
    }
}

pub fn pattern(length: usize, modulus: usize) -> Vec<u8> {
    (0..length).map(|index| (index % modulus) as u8).collect()
}

/// A Read the owner never answers: it occupies the receive slot so later jobs stay queued.
/// Returns once the owner saw the conversion, a server-ordered proof that the Read runs.
pub fn hold_receive(
    worker: &X11SelectionWorker,
    owner: &mut SelectionPeer,
    selection: &str,
) -> (X11SelectionFuture, X11SelectionRequestEvent) {
    let read = X11SelectionOperation::Read {
        selection: worker_atom(worker, selection),
        target: worker_atom(worker, "UTF8_STRING"),
        time_ms: 0,
        timeout: NATIVE_WAIT,
    };
    let future = worker.submit(read).unwrap();
    let request = owner.next_request().expect("held read reached the owner");
    (future, request)
}

/// The far side of one requestor MULTIPLE as the owner sees it.
pub struct MultipleCall {
    pub request: X11SelectionRequestEvent,
    pub requestor: X11PeerWindow,
    pub control: X11Atom,
    pub list_type: u32,
    pub words: Vec<u32>,
}

/// Wait for the next MULTIPLE request and read its pair list without deleting it.
pub fn next_multiple(owner: &mut SelectionPeer) -> MultipleCall {
    let request = owner.next_request().expect("MULTIPLE request");
    assert_eq!(request.target, owner.atom("MULTIPLE").id());
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    let control = owner
        .connection
        .observed_atom(request.property.expect("control property"))
        .unwrap();
    let reply = owner
        .connection
        .get_property(requestor, control, None, 0, PROPERTY_READ_UNITS, false)
        .unwrap();
    MultipleCall {
        request,
        requestor,
        control,
        list_type: reply.property_type.expect("pair list").id(),
        words: words(reply.data.unwrap().encoded()),
    }
}

/// Write a format-8 or format-32 value into a requestor property.
pub fn put(
    owner: &mut SelectionPeer,
    window: X11PeerWindow,
    property: u32,
    kind: &str,
    data: Data,
) {
    let property = owner.connection.observed_atom(property).unwrap();
    let kind = owner.atom(kind);
    let data = match data {
        Data::Bytes(bytes) => X11PropertyData::from_bytes(bytes).unwrap(),
        Data::Words(words) => X11PropertyData::from_words(words).unwrap(),
    };
    owner
        .connection
        .change_peer_property(window, property, kind, &data)
        .unwrap();
}

pub enum Data {
    Bytes(Vec<u8>),
    Words(Vec<u32>),
}

/// Rewrite the pair list with the given type and words, then notify the requestor.
pub fn answer_multiple(
    owner: &mut SelectionPeer,
    call: &MultipleCall,
    list_type: &str,
    list: Vec<u32>,
) {
    put(
        owner,
        call.requestor,
        call.control.id(),
        list_type,
        Data::Words(list),
    );
    owner.notify(call.request, Some(call.control.id()));
}

/// Select PropertyNotify on another client's window (a per-client interest).
pub fn watch(owner: &mut SelectionPeer, window: X11PeerWindow) {
    owner
        .connection
        .set_peer_event_mask(window, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    owner.connection.synchronize().unwrap();
}

/// Wait until the requestor deleted property, as an INCR receiver does after each read.
pub fn wait_deleted(owner: &mut SelectionPeer, window: u32, property: u32) -> bool {
    let mut errors = Vec::new();
    next_event(&mut owner.connection, &mut errors, |event| {
        matches!(event.kind, X11EventKind::PropertyChanged { window: changed, atom, state: X11PropertyState::Deleted, .. }
            if changed == window && atom == property)
    })
    .is_some()
}

/// Owner side of one INCR child after its marker was read: chunks, then the terminator.
pub fn send_incremental(
    owner: &mut SelectionPeer,
    window: X11PeerWindow,
    property: u32,
    kind: &str,
    chunks: &[&[u8]],
    terminate: bool,
) {
    for chunk in chunks {
        put(owner, window, property, kind, Data::Bytes(chunk.to_vec()));
        owner.connection.synchronize().unwrap();
        assert!(wait_deleted(owner, window.id(), property), "chunk consumed");
    }
    if terminate {
        put(owner, window, property, kind, Data::Bytes(Vec::new()));
        owner.connection.synchronize().unwrap();
    }
}

#[derive(Clone, Copy)]
pub enum Fault {
    Clone,
    Wake,
    Drop,
}

fn noop(_: *const ()) {}

fn clone_panics(_: *const ()) -> RawWaker {
    panic!("clip test waker: clone panics")
}

fn into_wake_panics(_: *const ()) -> RawWaker {
    RawWaker::new(std::ptr::null(), &WAKE_PANICS)
}

fn wake_panics(_: *const ()) {
    panic!("clip test waker: wake panics")
}

fn into_drop_panics(_: *const ()) -> RawWaker {
    RawWaker::new(std::ptr::null(), &DROP_PANICS)
}

fn drop_panics(_: *const ()) {
    panic!("clip test waker: drop panics")
}

static CLONE_PANICS: RawWakerVTable = RawWakerVTable::new(clone_panics, noop, noop, noop);
static WAKE_ORIGIN: RawWakerVTable = RawWakerVTable::new(into_wake_panics, noop, noop, noop);
static WAKE_PANICS: RawWakerVTable =
    RawWakerVTable::new(into_wake_panics, wake_panics, wake_panics, noop);
static DROP_ORIGIN: RawWakerVTable = RawWakerVTable::new(into_drop_panics, noop, noop, noop);
static DROP_PANICS: RawWakerVTable = RawWakerVTable::new(into_drop_panics, noop, noop, drop_panics);

/// A waker whose clone panics, or whose clones panic when woken or dropped. The returned
/// waker itself is safe to drop; only its clones held by the library misbehave.
pub fn faulty_waker(fault: Fault) -> Waker {
    let vtable = match fault {
        Fault::Clone => &CLONE_PANICS,
        Fault::Wake => &WAKE_ORIGIN,
        Fault::Drop => &DROP_ORIGIN,
    };
    // Sound: the data pointer is never read and every vtable function ignores it.
    unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), vtable)) }
}

/// Relay between a session connection and Xvfb. A negative allowance forwards everything;
/// otherwise each forwarded reply spends one unit and server bytes stall at zero.
pub struct Relay {
    allowance: Arc<AtomicIsize>,
    client: UnixStream,
    server: UnixStream,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
}

impl Relay {
    pub fn allow_replies(&self, replies: isize) {
        self.allowance.store(replies, Ordering::SeqCst);
    }

    /// Session worker over a relayed connection with RELAY_IO_TIMEOUT.
    pub fn worker() -> (X11SelectionWorker, Arc<Relay>) {
        let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
        let address = X11Display::parse(&name).unwrap();
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let server = UnixStream::connect(address.socket_path()).unwrap();
        let (session_end, client) = UnixStream::pair().unwrap();
        let allowance = Arc::new(AtomicIsize::new(-1));
        let relay = Arc::new(Relay {
            allowance: Arc::clone(&allowance),
            client: client.try_clone().unwrap(),
            server: server.try_clone().unwrap(),
            threads: Mutex::new(Vec::new()),
        });
        let upstream = {
            let (mut from, mut to) = (client.try_clone().unwrap(), server.try_clone().unwrap());
            thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count) = from.read(&mut buffer) {
                    if count == 0 || to.write_all(&buffer[..count]).is_err() {
                        break;
                    }
                }
            })
        };
        let downstream = thread::spawn(move || relay_downstream(server, client, allowance));
        relay.threads.lock().unwrap().extend([upstream, downstream]);
        let screen = address.screen;
        let worker = X11SelectionWorker::with_factory(move || {
            let mut connection =
                X11Connection::from_stream(session_end, screen, cookie.as_ref(), RELAY_IO_TIMEOUT)?;
            let window = window(&mut connection, X11EventMask::DEFAULT);
            X11SelectionSession::new(connection, window)
        })
        .unwrap();
        (worker, relay)
    }

    /// Cut both directions and join the relay threads.
    pub fn close(&self) {
        let _ = self.client.shutdown(Shutdown::Both);
        let _ = self.server.shutdown(Shutdown::Both);
        for handle in self.threads.lock().unwrap().drain(..) {
            handle.join().unwrap();
        }
    }
}

/// Forward whole server packets; replies spend the allowance and stall once it reaches zero.
fn relay_downstream(mut server: UnixStream, mut client: UnixStream, allowance: Arc<AtomicIsize>) {
    let mut pending: Vec<u8> = Vec::new();
    let mut setup = true;
    let mut buffer = [0u8; 4096];
    server.set_read_timeout(Some(POLL_STEP)).unwrap();
    loop {
        loop {
            let Some(length) = packet_length(&pending, setup) else {
                break;
            };
            if !setup && pending[0] == REPLY_TYPE {
                if allowance.load(Ordering::SeqCst) == 0 {
                    break;
                }
                let _ = allowance.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    (left > 0).then_some(left - 1)
                });
            }
            if client.write_all(&pending[..length]).is_err() {
                return;
            }
            pending.drain(..length);
            setup = false;
        }
        match server.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => pending.extend_from_slice(&buffer[..count]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    }
}

/// Length of the first complete packet: the setup reply, a reply or generic event with its
/// extra words, or a fixed 32-byte event or error.
fn packet_length(pending: &[u8], setup: bool) -> Option<usize> {
    let word = |offset: usize| -> usize {
        u32::from_le_bytes(pending[offset..offset + WORD].try_into().unwrap()) as usize
    };
    let length = if setup {
        if pending.len() < SETUP_PREFIX_BYTES {
            return None;
        }
        SETUP_PREFIX_BYTES + usize::from(u16::from_le_bytes([pending[6], pending[7]])) * WORD
    } else {
        if pending.len() < PACKET_BYTES {
            return None;
        }
        match pending[0] & EVENT_CODE_MASK {
            REPLY_TYPE | GENERIC_EVENT_TYPE => PACKET_BYTES + word(4) * WORD,
            _ => PACKET_BYTES,
        }
    };
    (pending.len() >= length).then_some(length)
}

/// Answer one conversion with format-8 UTF8_STRING bytes.
pub fn answer_text(owner: &mut SelectionPeer, request: X11SelectionRequestEvent, bytes: &[u8]) {
    let kind = owner.atom("UTF8_STRING").id();
    owner.answer(request, kind, bytes);
}
