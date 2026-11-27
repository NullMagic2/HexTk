//! Module: hex_toolkit.tests.verify_hex.h03b.support
//! Purpose: Share round-two helpers for X11, selection, PNG and keyboard lifecycle scenarios.
//! Created: 2026-11-25
//! Architecture: Builds on the round-one kit (Xvfb connections, the scripted fake server and
//! keymap builders) and adds PNG chunk assembly, a raw selection peer and a bounded poll loop.
//! Every native wait is bounded; nothing here opens devices or talks to host services.

pub use crate::hex_h03_support::{
    FakeServer, NATIVE_WAIT, POLL_STEP, atom, atom_name, connect, input_event, key, keymap,
    next_event, peer, quiet_events, read_property, wait, window,
};
use hex_toolkit::x11::{
    X11Atom, X11Connection, X11EventKind, X11EventMask, X11PropertyData, X11SelectionNotifyEvent,
    X11SelectionRequestEvent, X11Window,
};
use std::future::Future;
use std::time::{Duration, Instant};

pub const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const CRC_POLYNOMIAL: u32 = 0xedb8_8320;
const LENGTH_BYTES: usize = 4;
const TYPE_BYTES: usize = 4;
const CRC_BYTES: usize = 4;
/// One whole property read: the connection's 16 KiB ceiling in 32-bit units.
const PROPERTY_READ_UNITS: u32 = 4096;

/// Reflected CRC-32 as PNG chunks use it.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..u8::BITS {
            let carry = crc & 1;
            crc >>= 1;
            if carry != 0 {
                crc ^= CRC_POLYNOMIAL;
            }
        }
    }
    !crc
}

/// Splits a PNG file into (type, data) chunks without checking CRCs.
pub fn png_chunks(bytes: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut chunks = Vec::new();
    let mut offset = PNG_SIGNATURE.len();
    while offset < bytes.len() {
        let length =
            u32::from_be_bytes(bytes[offset..offset + LENGTH_BYTES].try_into().unwrap()) as usize;
        let kind: [u8; 4] = bytes[offset + LENGTH_BYTES..offset + LENGTH_BYTES + TYPE_BYTES]
            .try_into()
            .unwrap();
        let start = offset + LENGTH_BYTES + TYPE_BYTES;
        chunks.push((kind, bytes[start..start + length].to_vec()));
        offset = start + length + CRC_BYTES;
    }
    chunks
}

/// Reassembles chunks with correct lengths and CRCs.
pub fn png_file(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut bytes = PNG_SIGNATURE.to_vec();
    for (kind, data) in chunks {
        bytes.extend((data.len() as u32).to_be_bytes());
        bytes.extend(kind);
        bytes.extend(data);
        let mut covered = kind.to_vec();
        covered.extend(data);
        bytes.extend(crc32(&covered).to_be_bytes());
    }
    bytes
}

/// Polls a future until it is ready or the bound expires; None means still pending.
pub fn wait_within<F: Future + Unpin>(future: &mut F, bound: Duration) -> Option<F::Output> {
    let (_, waker) = crate::hex_h01_support::counting_waker();
    let deadline = Instant::now() + bound;
    loop {
        if let std::task::Poll::Ready(output) = crate::hex_h01_support::poll_once(future, &waker) {
            return Some(output);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// Polls a condition until it holds or the native bound expires.
pub fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(POLL_STEP);
    }
    condition()
}

/// A raw client on the Xvfb playing the far side of a selection transfer.
pub struct SelectionPeer {
    pub connection: X11Connection,
    pub window: X11Window,
}

impl SelectionPeer {
    pub fn open() -> Self {
        let mut connection = connect();
        let window = window(&mut connection, X11EventMask::PROPERTY_CHANGED);
        Self { connection, window }
    }

    pub fn atom(&mut self, name: &str) -> X11Atom {
        atom(&mut self.connection, name)
    }

    pub fn own(&mut self, selection: &str) {
        let selection = self.atom(selection);
        self.connection
            .set_selection_owner(selection, Some(self.window), 0)
            .unwrap();
        self.connection.synchronize().unwrap();
    }

    /// ConvertSelection into the named property and wait for the notification.
    pub fn convert(
        &mut self,
        selection: &str,
        target: &str,
        property: &str,
    ) -> Option<X11SelectionNotifyEvent> {
        let selection = self.atom(selection);
        let target = self.atom(target);
        let property = self.atom(property);
        self.connection
            .convert_selection(self.window, selection, target, Some(property), 0)
            .unwrap();
        let mut errors = Vec::new();
        let event = next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::SelectionNotified(_))
        })?;
        match event.kind {
            X11EventKind::SelectionNotified(notify) => Some(notify),
            _ => None,
        }
    }

    /// Read and delete this window's property: (type, format, bytes).
    pub fn take(&mut self, property: u32) -> Option<(u32, u8, Vec<u8>)> {
        let own = peer(&self.connection, self.window);
        let property = self.connection.observed_atom(property).unwrap();
        let reply = self
            .connection
            .get_property(own, property, None, 0, PROPERTY_READ_UNITS, true)
            .unwrap();
        let kind = reply.property_type?;
        Some((
            kind.id(),
            reply.format,
            reply.data.unwrap().encoded().to_vec(),
        ))
    }

    pub fn next_request(&mut self) -> Option<X11SelectionRequestEvent> {
        let mut errors = Vec::new();
        let event = next_event(&mut self.connection, &mut errors, |event| {
            matches!(event.kind, X11EventKind::SelectionRequested(_))
        })?;
        match event.kind {
            X11EventKind::SelectionRequested(request) => Some(request),
            _ => None,
        }
    }

    /// Write data of the named type into the requestor property, then notify.
    pub fn answer(&mut self, request: X11SelectionRequestEvent, type_id: u32, data: &[u8]) {
        let requestor = self
            .connection
            .peer_window(request.requestor_window)
            .unwrap();
        let property = self
            .connection
            .observed_atom(request.property.unwrap())
            .unwrap();
        let kind = self.connection.observed_atom(type_id).unwrap();
        self.connection
            .change_peer_property(
                requestor,
                property,
                kind,
                &X11PropertyData::from_bytes(data.to_vec()).unwrap(),
            )
            .unwrap();
        self.notify(request, request.property);
    }

    pub fn notify(&mut self, request: X11SelectionRequestEvent, property: Option<u32>) {
        let requestor = self
            .connection
            .peer_window(request.requestor_window)
            .unwrap();
        self.connection
            .send_selection_notify(
                requestor,
                X11SelectionNotifyEvent {
                    time_ms: request.time_ms,
                    requestor_window: request.requestor_window,
                    selection: request.selection,
                    target: request.target,
                    property,
                },
            )
            .unwrap();
        self.connection.synchronize().unwrap();
    }
}

pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}
