//! Module: hextk_transfer.wayland_data_control
//! Purpose: Pure-Rust headless Wayland ext-data-control-v1 and zwlr-data-control-v1 client.
//! Created: 2026-12-25
//! Architecture: Speaks the Wayland wire protocol directly over UnixStream with zero unsafe code,
//! preferring ext_data_control_manager_v1 with zwlr_data_control_manager_v1 v2 fallback.

#![deny(unsafe_code)]

use crate::broker::{HostEventSink, HostPublishedOffer, HostSelectionBackend, HostSelectionEvent};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const EXT_DATA_CONTROL_MANAGER_INTERFACE: &str = "ext_data_control_manager_v1";
pub const ZWLR_DATA_CONTROL_MANAGER_INTERFACE: &str = "zwlr_data_control_manager_v1";
pub const WL_SEAT_INTERFACE: &str = "wl_seat";

pub const WL_DISPLAY_OBJECT_ID: u32 = 1;
pub const WL_DISPLAY_SYNC_OPCODE: u16 = 0;
pub const WL_DISPLAY_GET_REGISTRY_OPCODE: u16 = 1;
pub const WL_DISPLAY_EVENT_ERROR: u16 = 0;
pub const WL_DISPLAY_EVENT_DELETE_ID: u16 = 1;
pub const WL_CALLBACK_EVENT_DONE: u16 = 0;

pub const WL_REGISTRY_BIND_OPCODE: u16 = 0;
pub const WL_REGISTRY_EVENT_GLOBAL: u16 = 0;

pub const DATA_CONTROL_MANAGER_CREATE_SOURCE: u16 = 0;
pub const DATA_CONTROL_MANAGER_GET_DEVICE: u16 = 1;
pub const DATA_CONTROL_MANAGER_DESTROY: u16 = 2;

pub const DATA_CONTROL_DEVICE_SET_SELECTION: u16 = 0;
pub const DATA_CONTROL_DEVICE_DESTROY: u16 = 1;
pub const DATA_CONTROL_DEVICE_EVENT_DATA_OFFER: u16 = 0;
pub const DATA_CONTROL_DEVICE_EVENT_SELECTION: u16 = 1;
pub const DATA_CONTROL_DEVICE_EVENT_FINISHED: u16 = 2;

pub const DATA_CONTROL_SOURCE_OFFER: u16 = 0;
pub const DATA_CONTROL_SOURCE_DESTROY: u16 = 1;
pub const DATA_CONTROL_SOURCE_EVENT_SEND: u16 = 0;
pub const DATA_CONTROL_SOURCE_EVENT_CANCELLED: u16 = 1;

pub const DATA_CONTROL_OFFER_RECEIVE: u16 = 0;
pub const DATA_CONTROL_OFFER_DESTROY: u16 = 1;
pub const DATA_CONTROL_OFFER_EVENT_OFFER: u16 = 0;

const WL_HEADER_BYTES: usize = 8;
const WL_WORD_BYTES: usize = 4;
const EXT_DATA_CONTROL_MAX_VERSION: u32 = 1;
const ZWLR_DATA_CONTROL_MAX_VERSION: u32 = 2;
const WL_SEAT_MIN_VERSION: u32 = 1;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_SLICE: Duration = Duration::from_millis(25);
const MAX_WL_MESSAGE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataControlProtocol {
    ExtDataControlV1,
    ZwlrDataControlV1,
}

impl DataControlProtocol {
    pub const fn manager_interface(self) -> &'static str {
        match self {
            Self::ExtDataControlV1 => EXT_DATA_CONTROL_MANAGER_INTERFACE,
            Self::ZwlrDataControlV1 => ZWLR_DATA_CONTROL_MANAGER_INTERFACE,
        }
    }

    pub const fn max_version(self) -> u32 {
        match self {
            Self::ExtDataControlV1 => EXT_DATA_CONTROL_MAX_VERSION,
            Self::ZwlrDataControlV1 => ZWLR_DATA_CONTROL_MAX_VERSION,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WlWireMessage {
    pub object_id: u32,
    pub opcode: u16,
    pub payload: Vec<u8>,
}

/// Encodes one Wayland wire message with 8-byte header and 32-bit aligned payload.
pub fn encode_wl_message(object_id: u32, opcode: u16, payload: &[u8]) -> ToolkitResult<Vec<u8>> {
    if !payload.len().is_multiple_of(WL_WORD_BYTES) {
        return Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::InvalidArgument,
            "wayland wire: payload not 4-byte aligned",
        ));
    }
    let total = WL_HEADER_BYTES + payload.len();
    let total_u16 = u16::try_from(total).map_err(|_| {
        ToolkitError::new(ErrorDomain::Native, ErrorKind::Overflow, "wayland wire: frame too large")
    })?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&object_id.to_ne_bytes());
    let size_and_op = (u32::from(total_u16) << 16) | u32::from(opcode);
    out.extend_from_slice(&size_and_op.to_ne_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Encodes a Wayland wire string (u32 len including NUL, bytes, NUL, 4-byte zero padding).
pub fn encode_wl_string(value: &str) -> ToolkitResult<Vec<u8>> {
    if value.as_bytes().contains(&0) {
        return Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::InvalidArgument,
            "wayland wire: string contains interior NUL",
        ));
    }
    let len_with_nul = value.len() + 1;
    let padded = (len_with_nul + (WL_WORD_BYTES - 1)) & !(WL_WORD_BYTES - 1);
    let mut out = Vec::with_capacity(WL_WORD_BYTES + padded);
    out.extend_from_slice(&(len_with_nul as u32).to_ne_bytes());
    out.extend_from_slice(value.as_bytes());
    out.resize(WL_WORD_BYTES + padded, 0);
    Ok(out)
}

/// Decodes a Wayland wire string starting at offset, returning the string and next aligned offset.
pub fn decode_wl_string(payload: &[u8], offset: usize) -> ToolkitResult<(String, usize)> {
    let len_slice = payload.get(offset..offset + WL_WORD_BYTES).ok_or_else(|| {
        ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "wayland wire: truncated string len")
    })?;
    let len = u32::from_ne_bytes(len_slice.try_into().expect("4 bytes")) as usize;
    if len == 0 {
        return Ok((String::new(), offset + WL_WORD_BYTES));
    }
    let padded = (len + (WL_WORD_BYTES - 1)) & !(WL_WORD_BYTES - 1);
    let start = offset + WL_WORD_BYTES;
    let end = start + padded;
    let raw = payload.get(start..start + len).ok_or_else(|| {
        ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "wayland wire: truncated string body")
    })?;
    let body = raw.strip_suffix(&[0]).unwrap_or(raw);
    let text = std::str::from_utf8(body)
        .map_err(|_| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "wayland wire: invalid utf-8"))?
        .to_owned();
    Ok((text, end))
}

pub fn read_wl_message(stream: &mut impl Read) -> ToolkitResult<Option<WlWireMessage>> {
    let mut header = [0u8; WL_HEADER_BYTES];
    let mut filled = 0usize;
    while filled < WL_HEADER_BYTES {
        match stream.read(&mut header[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(None);
                }
                return Err(ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    "wayland wire: unexpected EOF in header",
                ));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                if filled == 0 {
                    return Ok(None);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(ToolkitError::message(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    format!("wayland wire: read: {e}"),
                ));
            }
        }
    }
    let object_id = u32::from_ne_bytes(header[0..4].try_into().expect("4 bytes"));
    let word2 = u32::from_ne_bytes(header[4..8].try_into().expect("4 bytes"));
    let size = (word2 >> 16) as usize;
    let opcode = (word2 & 0xFFFF) as u16;
    if !(WL_HEADER_BYTES..=MAX_WL_MESSAGE_BYTES).contains(&size) {
        return Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::InvalidArgument,
            "wayland wire: invalid frame size",
        ));
    }
    let body_len = size - WL_HEADER_BYTES;
    let mut payload = vec![0u8; body_len];
    if body_len > 0 {
        stream.read_exact(&mut payload).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland wire: body: {e}"))
        })?;
    }
    Ok(Some(WlWireMessage {
        object_id,
        opcode,
        payload,
    }))
}

#[derive(Clone, Debug, Default)]
pub struct RegistryDiscovery {
    pub seat: Option<(u32, u32)>,
    pub ext_manager: Option<(u32, u32)>,
    pub zwlr_manager: Option<(u32, u32)>,
}

impl RegistryDiscovery {
    pub fn observe_global(&mut self, name: u32, interface: &str, version: u32) {
        match interface {
            WL_SEAT_INTERFACE if self.seat.is_none() => {
                self.seat = Some((name, version.max(WL_SEAT_MIN_VERSION)));
            }
            EXT_DATA_CONTROL_MANAGER_INTERFACE if self.ext_manager.is_none() => {
                self.ext_manager = Some((name, version.min(EXT_DATA_CONTROL_MAX_VERSION)));
            }
            ZWLR_DATA_CONTROL_MANAGER_INTERFACE if self.zwlr_manager.is_none() => {
                self.zwlr_manager = Some((name, version.min(ZWLR_DATA_CONTROL_MAX_VERSION)));
            }
            _ => {}
        }
    }

    /// Selects ext_data_control_manager_v1 first, falling back to zwlr_data_control_manager_v1 v2.
    pub fn select_protocol(&self) -> ToolkitResult<(DataControlProtocol, u32, u32)> {
        if let Some((name, version)) = self.ext_manager {
            return Ok((DataControlProtocol::ExtDataControlV1, name, version));
        }
        if let Some((name, version)) = self.zwlr_manager {
            return Ok((DataControlProtocol::ZwlrDataControlV1, name, version));
        }
        Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::Unsupported,
            "wayland: compositor advertises neither ext-data-control-v1 nor zwlr-data-control-v1",
        ))
    }
}

pub fn encode_registry_bind(
    registry_id: u32,
    global_name: u32,
    interface: &str,
    version: u32,
    new_id: u32,
) -> ToolkitResult<Vec<u8>> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&global_name.to_ne_bytes());
    payload.extend_from_slice(&encode_wl_string(interface)?);
    payload.extend_from_slice(&version.to_ne_bytes());
    payload.extend_from_slice(&new_id.to_ne_bytes());
    encode_wl_message(registry_id, WL_REGISTRY_BIND_OPCODE, &payload)
}

fn parse_registry_global(payload: &[u8]) -> ToolkitResult<(u32, String, u32)> {
    if payload.len() < WL_WORD_BYTES * 2 {
        return Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::InvalidArgument,
            "wayland wire: truncated global event",
        ));
    }
    let name = u32::from_ne_bytes(payload[0..4].try_into().expect("4 bytes"));
    let (iface, next) = decode_wl_string(payload, 4)?;
    let ver_slice = payload.get(next..next + WL_WORD_BYTES).ok_or_else(|| {
        ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "wayland wire: missing version")
    })?;
    let version = u32::from_ne_bytes(ver_slice.try_into().expect("4 bytes"));
    Ok((name, iface, version))
}

fn default_wayland_socket_path() -> Option<PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY")?;
    let path = PathBuf::from(&display);
    if path.is_absolute() {
        return Some(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join(display))
}

enum WorkerCommand {
    Publish(HostPublishedOffer),
    Withdraw(u64),
    SetObserving,
    Shutdown,
}

struct SharedControl {
    commands: Mutex<Vec<WorkerCommand>>,
    wake: Condvar,
    observing: AtomicBool,
    closed: AtomicBool,
    active_token: AtomicU64,
    active_source_id: AtomicU64,
    wake_count: AtomicU64,
    sink: Mutex<Option<HostEventSink>>,
}

/// Headless Wayland ext-data-control-v1 / zwlr-data-control-v1 HostSelectionBackend.
/// Parks completely with zero wakeups while observing is false and no offer is published.
pub struct WaylandDataControlBackend {
    protocol: DataControlProtocol,
    shared: Arc<SharedControl>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl WaylandDataControlBackend {
    pub fn connect_default() -> ToolkitResult<Self> {
        let path = default_wayland_socket_path().ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Native,
                ErrorKind::Unavailable,
                "wayland data-control: WAYLAND_DISPLAY unavailable",
            )
        })?;
        let stream = UnixStream::connect(&path).map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Native,
                ErrorKind::Io,
                format!("wayland data-control: connect {}: {e}", path.display()),
            )
        })?;
        Self::connect_stream(stream)
    }

    /// Connects over any UnixStream (live compositor socket or in-process mock compositor).
    pub fn connect_stream(mut stream: UnixStream) -> ToolkitResult<Self> {
        let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
        let _ = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT));

        let registry_id = 2u32;
        let sync_cb_id = 3u32;
        stream
            .write_all(&encode_wl_message(
                WL_DISPLAY_OBJECT_ID,
                WL_DISPLAY_GET_REGISTRY_OPCODE,
                &registry_id.to_ne_bytes(),
            )?)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;
        stream
            .write_all(&encode_wl_message(
                WL_DISPLAY_OBJECT_ID,
                WL_DISPLAY_SYNC_OPCODE,
                &sync_cb_id.to_ne_bytes(),
            )?)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;

        let mut discovery = RegistryDiscovery::default();
        loop {
            let Some(msg) = read_wl_message(&mut stream)? else {
                return Err(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Unavailable,
                    "wayland data-control: handshake closed before sync",
                ));
            };
            if msg.object_id == registry_id && msg.opcode == WL_REGISTRY_EVENT_GLOBAL {
                if let Ok((name, iface, ver)) = parse_registry_global(&msg.payload) {
                    discovery.observe_global(name, &iface, ver);
                }
            } else if msg.object_id == sync_cb_id && msg.opcode == WL_CALLBACK_EVENT_DONE {
                break;
            } else if msg.object_id == WL_DISPLAY_OBJECT_ID && msg.opcode == WL_DISPLAY_EVENT_ERROR {
                return Err(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Native,
                    "wayland data-control: compositor protocol error during handshake",
                ));
            }
        }

        let (protocol, mgr_global, mgr_ver) = discovery.select_protocol()?;
        let (seat_global, seat_ver) = discovery.seat.ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Native,
                ErrorKind::Unavailable,
                "wayland data-control: compositor advertised no wl_seat",
            )
        })?;

        let seat_id = 4u32;
        let mgr_id = 5u32;
        let device_id = 6u32;
        stream
            .write_all(&encode_registry_bind(
                registry_id,
                seat_global,
                WL_SEAT_INTERFACE,
                seat_ver.min(1),
                seat_id,
            )?)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;
        stream
            .write_all(&encode_registry_bind(
                registry_id,
                mgr_global,
                protocol.manager_interface(),
                mgr_ver,
                mgr_id,
            )?)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;

        let mut dev_payload = Vec::with_capacity(8);
        dev_payload.extend_from_slice(&device_id.to_ne_bytes());
        dev_payload.extend_from_slice(&seat_id.to_ne_bytes());
        stream
            .write_all(&encode_wl_message(
                mgr_id,
                DATA_CONTROL_MANAGER_GET_DEVICE,
                &dev_payload,
            )?)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;
        let _ = stream.set_read_timeout(Some(POLL_SLICE));

        let shared = Arc::new(SharedControl {
            commands: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            observing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            active_token: AtomicU64::new(0),
            active_source_id: AtomicU64::new(0),
            wake_count: AtomicU64::new(0),
            sink: Mutex::new(None),
        });
        let worker_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("hextk-wl-data-ctrl".into())
            .spawn(move || run_data_control_loop(stream, mgr_id, device_id, worker_shared))
            .map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Native,
                    ErrorKind::Io,
                    format!("wayland data-control: spawn worker: {e}"),
                )
            })?;

        Ok(Self {
            protocol,
            shared,
            worker: Mutex::new(Some(handle)),
        })
    }

    pub fn protocol(&self) -> DataControlProtocol {
        self.protocol
    }

    pub fn worker_wake_count(&self) -> u64 {
        self.shared.wake_count.load(Ordering::Acquire)
    }

    fn push_command(&self, cmd: WorkerCommand) {
        if let Ok(mut cmds) = self.shared.commands.lock() {
            cmds.push(cmd);
            self.shared.wake.notify_one();
        }
    }
}

impl Drop for WaylandDataControlBackend {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        self.push_command(WorkerCommand::Shutdown);
        if let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

impl HostSelectionBackend for WaylandDataControlBackend {
    fn backend_name(&self) -> &'static str {
        self.protocol.manager_interface()
    }

    fn is_observing(&self) -> bool {
        self.shared.observing.load(Ordering::Acquire)
    }

    fn set_observing(&self, active: bool) -> ToolkitResult<()> {
        let prev = self.shared.observing.swap(active, Ordering::AcqRel);
        if prev != active {
            self.push_command(WorkerCommand::SetObserving);
        }
        Ok(())
    }

    fn publish_offer(&self, offer: HostPublishedOffer) -> ToolkitResult<()> {
        if self.shared.closed.load(Ordering::Acquire) {
            return Err(ToolkitError::new(
                ErrorDomain::Native,
                ErrorKind::Unavailable,
                "wayland data-control: connection closed",
            ));
        }
        self.shared.active_token.store(offer.token, Ordering::Release);
        self.push_command(WorkerCommand::Publish(offer));
        Ok(())
    }

    fn withdraw_offer(&self, expected_token: u64) -> ToolkitResult<bool> {
        let swapped = self
            .shared
            .active_token
            .compare_exchange(expected_token, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        if swapped {
            self.push_command(WorkerCommand::Withdraw(expected_token));
        }
        Ok(swapped)
    }

    fn active_offer_token(&self) -> Option<u64> {
        let token = self.shared.active_token.load(Ordering::Acquire);
        (token != 0).then_some(token)
    }

    fn install_host_event_sink(&self, sink: HostEventSink) {
        if let Ok(mut guard) = self.shared.sink.lock() {
            *guard = Some(sink);
        }
    }
}

fn run_data_control_loop(
    mut stream: UnixStream,
    mgr_id: u32,
    device_id: u32,
    shared: Arc<SharedControl>,
) {
    let mut next_object_id = 10u32;
    let mut active_source: Option<(u32, u64)> = None;
    let mut offer_mimes: HashMap<u32, Vec<String>> = HashMap::new();

    loop {
        let pending = {
            let mut cmds = shared.commands.lock().unwrap_or_else(|e| e.into_inner());
            while cmds.is_empty()
                && !shared.closed.load(Ordering::Acquire)
                && !shared.observing.load(Ordering::Acquire)
                && active_source.is_none()
            {
                cmds = shared.wake.wait(cmds).unwrap_or_else(|e| e.into_inner());
            }
            std::mem::take(&mut *cmds)
        };
        shared.wake_count.fetch_add(1, Ordering::Relaxed);

        for cmd in pending {
            match cmd {
                WorkerCommand::Shutdown => {
                    if let Some((src_id, _)) = active_source.take() {
                        let _ = write_withdraw(&mut stream, device_id, src_id);
                    }
                    let _ = send_empty(&mut stream, device_id, DATA_CONTROL_DEVICE_DESTROY);
                    let _ = send_empty(&mut stream, mgr_id, DATA_CONTROL_MANAGER_DESTROY);
                    return;
                }
                WorkerCommand::SetObserving => {}
                WorkerCommand::Withdraw(expected) => {
                    if let Some((src_id, tok)) = active_source
                        && tok == expected
                    {
                        active_source = None;
                        shared.active_source_id.store(0, Ordering::Release);
                        let _ = write_withdraw(&mut stream, device_id, src_id);
                    }
                }
                WorkerCommand::Publish(offer) => {
                    if let Some((old_id, _)) = active_source.take() {
                        let _ = send_empty(&mut stream, old_id, DATA_CONTROL_SOURCE_DESTROY);
                    }
                    let src_id = next_object_id;
                    next_object_id = next_object_id.saturating_add(1);
                    if write_publish(&mut stream, mgr_id, device_id, src_id, &offer.mimes).is_ok() {
                        active_source = Some((src_id, offer.token));
                        shared
                            .active_source_id
                            .store(u64::from(src_id), Ordering::Release);
                    }
                }
            }
        }

        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        if !shared.observing.load(Ordering::Acquire) && active_source.is_none() {
            continue;
        }

        match read_wl_message(&mut stream) {
            Ok(Some(msg)) => {
                if msg.object_id == device_id {
                    match msg.opcode {
                        DATA_CONTROL_DEVICE_EVENT_DATA_OFFER if msg.payload.len() >= 4 => {
                            let id = u32::from_ne_bytes(msg.payload[0..4].try_into().expect("4"));
                            offer_mimes.insert(id, Vec::new());
                        }
                        DATA_CONTROL_DEVICE_EVENT_SELECTION if msg.payload.len() >= 4 => {
                            let id = u32::from_ne_bytes(msg.payload[0..4].try_into().expect("4"));
                            let mimes = if id == 0 {
                                Vec::new()
                            } else {
                                offer_mimes.remove(&id).unwrap_or_default()
                            };
                            let owner_token = active_source.map(|(_, tok)| tok);
                            emit_sink(
                                &shared,
                                HostSelectionEvent::HostChanged {
                                    mimes,
                                    owner_token,
                                    content_digest: None,
                                },
                            );
                        }
                        DATA_CONTROL_DEVICE_EVENT_FINISHED => {
                            shared.closed.store(true, Ordering::Release);
                            return;
                        }
                        _ => {}
                    }
                } else if let Some(mimes) = offer_mimes.get_mut(&msg.object_id)
                    && msg.opcode == DATA_CONTROL_OFFER_EVENT_OFFER
                    && let Ok((mime, _)) = decode_wl_string(&msg.payload, 0)
                    && !mimes.contains(&mime)
                {
                    mimes.push(mime);
                } else if let Some((src_id, tok)) = active_source
                    && msg.object_id == src_id
                    && msg.opcode == DATA_CONTROL_SOURCE_EVENT_CANCELLED
                {
                    active_source = None;
                    shared.active_source_id.store(0, Ordering::Release);
                    let _ = shared.active_token.compare_exchange(
                        tok,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    let _ = send_empty(&mut stream, src_id, DATA_CONTROL_SOURCE_DESTROY);
                    emit_sink(&shared, HostSelectionEvent::PublishedOfferLost { token: tok });
                }
            }
            Ok(None) => {}
            Err(_) => {
                shared.closed.store(true, Ordering::Release);
                return;
            }
        }
    }
}

fn emit_sink(shared: &SharedControl, event: HostSelectionEvent) {
    let sink = shared.sink.lock().ok().and_then(|g| g.clone());
    if let Some(sink) = sink {
        sink(event);
    }
}

fn send_empty(stream: &mut UnixStream, object_id: u32, opcode: u16) -> ToolkitResult<()> {
    let frame = encode_wl_message(object_id, opcode, &[])?;
    stream
        .write_all(&frame)
        .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))
}

fn write_withdraw(stream: &mut UnixStream, device_id: u32, src_id: u32) -> ToolkitResult<()> {
    let clear = encode_wl_message(device_id, DATA_CONTROL_DEVICE_SET_SELECTION, &0u32.to_ne_bytes())?;
    let destroy = encode_wl_message(src_id, DATA_CONTROL_SOURCE_DESTROY, &[])?;
    stream
        .write_all(&clear)
        .and_then(|()| stream.write_all(&destroy))
        .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))
}

fn write_publish(
    stream: &mut UnixStream,
    mgr_id: u32,
    device_id: u32,
    src_id: u32,
    mimes: &[String],
) -> ToolkitResult<()> {
    let create = encode_wl_message(mgr_id, DATA_CONTROL_MANAGER_CREATE_SOURCE, &src_id.to_ne_bytes())?;
    stream
        .write_all(&create)
        .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;
    for mime in mimes {
        let payload = encode_wl_string(mime)?;
        let offer = encode_wl_message(src_id, DATA_CONTROL_SOURCE_OFFER, &payload)?;
        stream
            .write_all(&offer)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))?;
    }
    let set_sel = encode_wl_message(device_id, DATA_CONTROL_DEVICE_SET_SELECTION, &src_id.to_ne_bytes())?;
    stream
        .write_all(&set_sel)
        .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("wayland: {e}")))
}
