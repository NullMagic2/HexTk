//! Module: hextk_vm_view.ipc
//! Purpose: Hypervisor-agnostic UNIX socket SCM_RIGHTS DMA-BUF & input IPC (hextk-display-ipc).
//! Created: 2026-12-25
//! Architecture: Passes multi-plane DMA-BUF FDs, FourCC, DRM modifiers, damage rects, explicit
//! sync fences, cursor planes, and input events with stateless 1-frame crash/restart reconnect.

#![deny(unsafe_code)]

use crate::scanout::{
    DamageRect, HardwareCursorPlane, InputSink, RemoteInputEvent, ScanoutFrame, ScanoutSource,
};
use crate::sync_fence::{ExplicitSyncFence, SyncFenceKind};
use hex_toolkit::dmabuf::{DmabufFrame, DmabufPlane};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::VecDeque;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const IPC_MAGIC: [u8; 4] = *b"HXDP";
pub const IPC_VERSION: u16 = 1;
const IPC_HEADER_BYTES: usize = 16;
const MAX_IPC_FDS: usize = 8;
const MAX_IPC_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
const MAX_DAMAGE_RECTS: usize = 256;

const MSG_HELLO: u16 = 1;
const MSG_SCANOUT_FRAME: u16 = 2;
const MSG_CURSOR_UPDATE: u16 = 3;
const MSG_INPUT_EVENT: u16 = 4;
const MSG_FRAME_RELEASE: u16 = 5;

const FENCE_KIND_NONE: u8 = 0;
const FENCE_KIND_SYNC_FILE: u8 = 1;
const FENCE_KIND_DRM_SYNCOBJ: u8 = 2;

const INPUT_KEY: u8 = 1;
const INPUT_PTR_ABS: u8 = 2;
const INPUT_PTR_REL: u8 = 3;
const INPUT_PTR_BTN: u8 = 4;
const INPUT_PTR_SCROLL: u8 = 5;
const INPUT_TABLET: u8 = 6;
const INPUT_RESIZE: u8 = 7;

fn ipc_err(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, kind, msg)
}

#[derive(Debug)]
struct RawIpcFrame {
    msg_type: u16,
    payload: Vec<u8>,
    fds: Vec<OwnedFd>,
}

fn send_ipc_frame(stream: &UnixStream, msg_type: u16, payload: &[u8], fds: &[RawFd]) -> ToolkitResult<()> {
    if payload.len() > MAX_IPC_PAYLOAD_BYTES || fds.len() > MAX_IPC_FDS {
        return Err(ipc_err(
            ErrorKind::InvalidArgument,
            "hextk-display-ipc: payload or FD count exceeds protocol cap",
        ));
    }
    let mut frame = Vec::with_capacity(IPC_HEADER_BYTES + payload.len());
    frame.extend_from_slice(&IPC_MAGIC);
    frame.extend_from_slice(&IPC_VERSION.to_le_bytes());
    frame.extend_from_slice(&msg_type.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(fds.len() as u16).to_le_bytes());
    frame.extend_from_slice(&0u16.to_le_bytes());
    frame.extend_from_slice(payload);

    let mut sent = 0usize;
    while sent < frame.len() {
        let attach = if sent == 0 { fds } else { &[] };
        let n = scm_rights::send_with_fds(stream.as_raw_fd(), &frame[sent..], attach)?;
        if n == 0 {
            return Err(ipc_err(ErrorKind::Io, "hextk-display-ipc: peer closed during write"));
        }
        sent += n;
    }
    Ok(())
}

fn recv_ipc_frame(stream: &UnixStream) -> ToolkitResult<Option<RawIpcFrame>> {
    let mut header = [0u8; IPC_HEADER_BYTES];
    let mut fds = Vec::new();
    let mut filled = 0usize;
    while filled < IPC_HEADER_BYTES {
        match scm_rights::recv_with_fds(stream.as_raw_fd(), &mut header[filled..], &mut fds)? {
            0 => {
                if filled == 0 {
                    return Ok(None);
                }
                return Err(ipc_err(ErrorKind::Io, "hextk-display-ipc: truncated header"));
            }
            n => filled += n,
        }
    }
    if header[0..4] != IPC_MAGIC {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: bad magic"));
    }
    let version = u16::from_le_bytes([header[4], header[5]]);
    if version != IPC_VERSION {
        return Err(ipc_err(ErrorKind::Unsupported, "hextk-display-ipc: unsupported version"));
    }
    let msg_type = u16::from_le_bytes([header[6], header[7]]);
    let payload_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    let expected_fds = u16::from_le_bytes([header[12], header[13]]) as usize;
    if payload_len > MAX_IPC_PAYLOAD_BYTES || expected_fds > MAX_IPC_FDS {
        return Err(ipc_err(ErrorKind::Overflow, "hextk-display-ipc: frame exceeds limits"));
    }
    let mut payload = vec![0u8; payload_len];
    let mut read_body = 0usize;
    while read_body < payload_len {
        let n = scm_rights::recv_with_fds(stream.as_raw_fd(), &mut payload[read_body..], &mut fds)?;
        if n == 0 {
            return Err(ipc_err(ErrorKind::Io, "hextk-display-ipc: unexpected EOF in body"));
        }
        read_body += n;
    }
    if fds.len() != expected_fds {
        return Err(ipc_err(
            ErrorKind::InvalidArgument,
            format!("hextk-display-ipc: expected {expected_fds} FDs, received {}", fds.len()),
        ));
    }
    Ok(Some(RawIpcFrame {
        msg_type,
        payload,
        fds,
    }))
}

fn encode_scanout_frame(scanout: &ScanoutFrame) -> ToolkitResult<(Vec<u8>, Vec<RawFd>)> {
    let dmabuf = &scanout.frame;
    let planes = dmabuf.planes();
    if planes.is_empty() || planes.len() > 4 {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: invalid plane count"));
    }
    let damage_count = scanout.damage.len().min(MAX_DAMAGE_RECTS);
    let mut payload = Vec::with_capacity(48 + planes.len() * 8 + damage_count * 16);
    payload.extend_from_slice(&scanout.sequence.to_le_bytes());
    payload.extend_from_slice(&dmabuf.width().to_le_bytes());
    payload.extend_from_slice(&dmabuf.height().to_le_bytes());
    payload.extend_from_slice(&dmabuf.fourcc().to_le_bytes());
    payload.extend_from_slice(&dmabuf.modifier().to_le_bytes());
    payload.push(u8::from(dmabuf.y_inverted()));
    payload.push(planes.len() as u8);
    let (fence_kind, timeline_point) = match &scanout.acquire_fence {
        None => (FENCE_KIND_NONE, 0u64),
        Some(f) => match f.kind() {
            SyncFenceKind::SyncFile => (FENCE_KIND_SYNC_FILE, 0u64),
            SyncFenceKind::DrmSyncobjTimeline { timeline_point } => {
                (FENCE_KIND_DRM_SYNCOBJ, timeline_point)
            }
        },
    };
    payload.push(fence_kind);
    payload.push(0u8);
    payload.extend_from_slice(&timeline_point.to_le_bytes());
    payload.extend_from_slice(&(damage_count as u32).to_le_bytes());

    let mut fds = Vec::with_capacity(planes.len() + usize::from(scanout.acquire_fence.is_some()));
    for p in planes {
        payload.extend_from_slice(&p.offset.to_le_bytes());
        payload.extend_from_slice(&p.stride.to_le_bytes());
        fds.push(p.fd.as_raw_fd());
    }
    for d in scanout.damage.iter().take(damage_count) {
        payload.extend_from_slice(&d.x.to_le_bytes());
        payload.extend_from_slice(&d.y.to_le_bytes());
        payload.extend_from_slice(&d.width.to_le_bytes());
        payload.extend_from_slice(&d.height.to_le_bytes());
    }
    if let Some(fence) = &scanout.acquire_fence {
        fds.push(fence.fd().as_raw_fd());
    }
    Ok((payload, fds))
}

fn decode_scanout_frame(payload: &[u8], mut fds: Vec<OwnedFd>) -> ToolkitResult<ScanoutFrame> {
    if payload.len() < 44 {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: short scanout payload"));
    }
    let sequence = u64::from_le_bytes(payload[0..8].try_into().expect("8"));
    let width = u32::from_le_bytes(payload[8..12].try_into().expect("4"));
    let height = u32::from_le_bytes(payload[12..16].try_into().expect("4"));
    let fourcc = u32::from_le_bytes(payload[16..20].try_into().expect("4"));
    let modifier = u64::from_le_bytes(payload[20..28].try_into().expect("8"));
    let y_inverted = payload[28] != 0;
    let plane_count = usize::from(payload[29]);
    let fence_kind = payload[30];
    let timeline_point = u64::from_le_bytes(payload[32..40].try_into().expect("8"));
    let damage_count = u32::from_le_bytes(payload[40..44].try_into().expect("4")) as usize;

    let has_fence = fence_kind != FENCE_KIND_NONE;
    if !(1..=4).contains(&plane_count) || damage_count > MAX_DAMAGE_RECTS {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: invalid scanout counts"));
    }
    if fds.len() != plane_count + usize::from(has_fence) {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: scanout FD mismatch"));
    }
    let expected_len = 44 + plane_count * 8 + damage_count * 16;
    if payload.len() < expected_len {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: truncated scanout body"));
    }

    let mut pos = 44usize;
    let mut fd_iter = fds.drain(..);
    let mut planes = Vec::with_capacity(plane_count);
    for _ in 0..plane_count {
        let offset = u32::from_le_bytes(payload[pos..pos + 4].try_into().expect("4"));
        let stride = u32::from_le_bytes(payload[pos + 4..pos + 8].try_into().expect("4"));
        pos += 8;
        let fd = fd_iter.next().expect("checked count");
        planes.push(DmabufPlane::new(fd, offset, stride));
    }
    let mut damage = Vec::with_capacity(damage_count);
    for _ in 0..damage_count {
        let x = u32::from_le_bytes(payload[pos..pos + 4].try_into().expect("4"));
        let y = u32::from_le_bytes(payload[pos + 4..pos + 8].try_into().expect("4"));
        let w = u32::from_le_bytes(payload[pos + 8..pos + 12].try_into().expect("4"));
        let h = u32::from_le_bytes(payload[pos + 12..pos + 16].try_into().expect("4"));
        pos += 16;
        damage.push(DamageRect::new(x, y, w, h));
    }

    let dmabuf = DmabufFrame::new(width, height, fourcc, modifier, planes)?
        .with_generation(sequence)
        .with_y_inverted(y_inverted);
    let mut scanout = ScanoutFrame::new(dmabuf, sequence).with_damage(damage);
    if has_fence {
        let fence_fd = fd_iter.next().expect("checked count");
        let fence = match fence_kind {
            FENCE_KIND_SYNC_FILE => ExplicitSyncFence::from_sync_file(fence_fd),
            FENCE_KIND_DRM_SYNCOBJ => ExplicitSyncFence::from_drm_syncobj(fence_fd, timeline_point),
            _ => return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: unknown fence kind")),
        };
        scanout = scanout.with_acquire_fence(fence);
    }
    Ok(scanout)
}

fn encode_cursor(cursor: &HardwareCursorPlane) -> Vec<u8> {
    let mut out = Vec::with_capacity(36 + cursor.rgba_pixels.len());
    out.push(u8::from(cursor.visible));
    out.extend_from_slice(&[0u8; 3]);
    out.extend_from_slice(&cursor.x.to_le_bytes());
    out.extend_from_slice(&cursor.y.to_le_bytes());
    out.extend_from_slice(&cursor.hotspot_x.to_le_bytes());
    out.extend_from_slice(&cursor.hotspot_y.to_le_bytes());
    out.extend_from_slice(&cursor.width.to_le_bytes());
    out.extend_from_slice(&cursor.height.to_le_bytes());
    out.extend_from_slice(&cursor.generation.to_le_bytes());
    out.extend_from_slice(&cursor.rgba_pixels);
    out
}

fn decode_cursor(payload: &[u8]) -> ToolkitResult<HardwareCursorPlane> {
    if payload.len() < 36 {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: short cursor payload"));
    }
    let visible = payload[0] != 0;
    let x = i32::from_le_bytes(payload[4..8].try_into().expect("4"));
    let y = i32::from_le_bytes(payload[8..12].try_into().expect("4"));
    let hotspot_x = u32::from_le_bytes(payload[12..16].try_into().expect("4"));
    let hotspot_y = u32::from_le_bytes(payload[16..20].try_into().expect("4"));
    let width = u32::from_le_bytes(payload[20..24].try_into().expect("4"));
    let height = u32::from_le_bytes(payload[24..28].try_into().expect("4"));
    let generation = u64::from_le_bytes(payload[28..36].try_into().expect("8"));
    let mut cursor = HardwareCursorPlane::new(
        width,
        height,
        hotspot_x,
        hotspot_y,
        payload[36..].to_vec(),
        generation,
    )?;
    cursor.visible = visible;
    cursor.x = x;
    cursor.y = y;
    Ok(cursor)
}

fn encode_input(event: RemoteInputEvent) -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    match event {
        RemoteInputEvent::Key {
            scancode,
            pressed,
            timestamp_ms,
        } => {
            out.push(INPUT_KEY);
            out.push(u8::from(pressed));
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&scancode.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::PointerAbsolute {
            x,
            y,
            timestamp_ms,
        } => {
            out.push(INPUT_PTR_ABS);
            out.extend_from_slice(&[0; 3]);
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::PointerRelative {
            dx,
            dy,
            timestamp_ms,
        } => {
            out.push(INPUT_PTR_REL);
            out.extend_from_slice(&[0; 3]);
            out.extend_from_slice(&dx.to_le_bytes());
            out.extend_from_slice(&dy.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::PointerButton {
            button,
            pressed,
            timestamp_ms,
        } => {
            out.push(INPUT_PTR_BTN);
            out.push(u8::from(pressed));
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&button.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::PointerScroll {
            dx,
            dy,
            timestamp_ms,
        } => {
            out.push(INPUT_PTR_SCROLL);
            out.extend_from_slice(&[0; 3]);
            out.extend_from_slice(&dx.to_le_bytes());
            out.extend_from_slice(&dy.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::TabletMotion {
            x,
            y,
            pressure,
            tilt_x,
            tilt_y,
            timestamp_ms,
        } => {
            out.push(INPUT_TABLET);
            out.extend_from_slice(&[0; 3]);
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
            out.extend_from_slice(&pressure.to_le_bytes());
            out.extend_from_slice(&tilt_x.to_le_bytes());
            out.extend_from_slice(&tilt_y.to_le_bytes());
            out.extend_from_slice(&timestamp_ms.to_le_bytes());
        }
        RemoteInputEvent::ResizeRequest {
            width,
            height,
            scale_milli,
        } => {
            out.push(INPUT_RESIZE);
            out.extend_from_slice(&[0; 3]);
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(&scale_milli.to_le_bytes());
        }
    }
    out
}

fn decode_input(payload: &[u8]) -> ToolkitResult<RemoteInputEvent> {
    if payload.is_empty() {
        return Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: empty input payload"));
    }
    match payload[0] {
        INPUT_KEY if payload.len() >= 12 => Ok(RemoteInputEvent::Key {
            pressed: payload[1] != 0,
            scancode: u32::from_le_bytes(payload[4..8].try_into().expect("4")),
            timestamp_ms: u32::from_le_bytes(payload[8..12].try_into().expect("4")),
        }),
        INPUT_PTR_ABS if payload.len() >= 24 => Ok(RemoteInputEvent::PointerAbsolute {
            x: f64::from_le_bytes(payload[4..12].try_into().expect("8")),
            y: f64::from_le_bytes(payload[12..20].try_into().expect("8")),
            timestamp_ms: u32::from_le_bytes(payload[20..24].try_into().expect("4")),
        }),
        INPUT_PTR_REL if payload.len() >= 24 => Ok(RemoteInputEvent::PointerRelative {
            dx: f64::from_le_bytes(payload[4..12].try_into().expect("8")),
            dy: f64::from_le_bytes(payload[12..20].try_into().expect("8")),
            timestamp_ms: u32::from_le_bytes(payload[20..24].try_into().expect("4")),
        }),
        INPUT_PTR_BTN if payload.len() >= 12 => Ok(RemoteInputEvent::PointerButton {
            pressed: payload[1] != 0,
            button: u32::from_le_bytes(payload[4..8].try_into().expect("4")),
            timestamp_ms: u32::from_le_bytes(payload[8..12].try_into().expect("4")),
        }),
        INPUT_PTR_SCROLL if payload.len() >= 24 => Ok(RemoteInputEvent::PointerScroll {
            dx: f64::from_le_bytes(payload[4..12].try_into().expect("8")),
            dy: f64::from_le_bytes(payload[12..20].try_into().expect("8")),
            timestamp_ms: u32::from_le_bytes(payload[20..24].try_into().expect("4")),
        }),
        INPUT_TABLET if payload.len() >= 36 => Ok(RemoteInputEvent::TabletMotion {
            x: f64::from_le_bytes(payload[4..12].try_into().expect("8")),
            y: f64::from_le_bytes(payload[12..20].try_into().expect("8")),
            pressure: f32::from_le_bytes(payload[20..24].try_into().expect("4")),
            tilt_x: f32::from_le_bytes(payload[24..28].try_into().expect("4")),
            tilt_y: f32::from_le_bytes(payload[28..32].try_into().expect("4")),
            timestamp_ms: u32::from_le_bytes(payload[32..36].try_into().expect("4")),
        }),
        INPUT_RESIZE if payload.len() >= 16 => Ok(RemoteInputEvent::ResizeRequest {
            width: u32::from_le_bytes(payload[4..8].try_into().expect("4")),
            height: u32::from_le_bytes(payload[8..12].try_into().expect("4")),
            scale_milli: u32::from_le_bytes(payload[12..16].try_into().expect("4")),
        }),
        _ => Err(ipc_err(ErrorKind::InvalidArgument, "hextk-display-ipc: unknown input event")),
    }
}

struct ServerShared {
    latest_frame: Mutex<Option<ScanoutFrame>>,
    latest_cursor: Mutex<Option<HardwareCursorPlane>>,
    clients: Mutex<Vec<Arc<Mutex<UnixStream>>>>,
    input_events: Mutex<VecDeque<RemoteInputEvent>>,
    released_sequences: Mutex<Vec<u64>>,
    closed: AtomicBool,
    connections_accepted: AtomicU64,
}

/// Stateless headless producer IPC server serving live DMA-BUF scanouts over SCM_RIGHTS.
/// Viewers may crash or reconnect freely without disrupting the producer frame cadence.
pub struct DisplayIpcServer {
    socket_path: PathBuf,
    shared: Arc<ServerShared>,
    accept_thread: Mutex<Option<hex_toolkit::concurrency::TaskHandle>>,
}

impl DisplayIpcServer {
    pub fn bind(socket_path: impl AsRef<Path>) -> ToolkitResult<Self> {
        let path = socket_path.as_ref().to_path_buf();
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        let listener = UnixListener::bind(&path).map_err(|e| {
            ipc_err(
                ErrorKind::Io,
                format!("hextk-display-ipc: bind {}: {e}", path.display()),
            )
        })?;
        let _ = listener.set_nonblocking(true);

        let shared = Arc::new(ServerShared {
            latest_frame: Mutex::new(None),
            latest_cursor: Mutex::new(None),
            clients: Mutex::new(Vec::new()),
            input_events: Mutex::new(VecDeque::new()),
            released_sequences: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            connections_accepted: AtomicU64::new(0),
        });
        let accept_shared = shared.clone();
        let handle = hex_toolkit::concurrency::thread("hextk-ipc-accept")
            .try_run(move |ctx| run_accept_loop(ctx, listener, accept_shared))
            .map_err(|e| ipc_err(ErrorKind::Io, format!("hextk-display-ipc: spawn accept: {e}")))?;

        Ok(Self {
            socket_path: path,
            shared,
            accept_thread: Mutex::new(Some(handle)),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn connections_accepted(&self) -> u64 {
        self.shared.connections_accepted.load(Ordering::Acquire)
    }

    /// Publishes a new DMA-BUF scanout frame to all connected viewers (never blocks producer on dead clients).
    pub fn publish_scanout(&self, scanout: ScanoutFrame) -> ToolkitResult<()> {
        if let Some(cursor) = scanout.cursor.clone() {
            self.publish_cursor(cursor);
        }
        let (payload, fds) = encode_scanout_frame(&scanout)?;
        {
            let mut latest = self.shared.latest_frame.lock().unwrap_or_else(|e| e.into_inner());
            *latest = Some(scanout);
        }
        let clients: Vec<Arc<Mutex<UnixStream>>> = self
            .shared
            .clients
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut dead_indices = Vec::new();
        for (idx, client) in clients.iter().enumerate() {
            if let Ok(stream) = client.lock()
                && send_ipc_frame(&stream, MSG_SCANOUT_FRAME, &payload, &fds).is_err()
            {
                dead_indices.push(idx);
            }
        }
        if !dead_indices.is_empty() {
            let mut guard = self.shared.clients.lock().unwrap_or_else(|e| e.into_inner());
            for &idx in dead_indices.iter().rev() {
                if idx < guard.len() {
                    guard.remove(idx);
                }
            }
        }
        Ok(())
    }

    pub fn publish_cursor(&self, cursor: HardwareCursorPlane) {
        let payload = encode_cursor(&cursor);
        {
            let mut latest = self.shared.latest_cursor.lock().unwrap_or_else(|e| e.into_inner());
            *latest = Some(cursor);
        }
        let clients: Vec<Arc<Mutex<UnixStream>>> = self
            .shared
            .clients
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for client in clients {
            if let Ok(stream) = client.lock() {
                let _ = send_ipc_frame(&stream, MSG_CURSOR_UPDATE, &payload, &[]);
            }
        }
    }

    pub fn drain_input_events(&self) -> Vec<RemoteInputEvent> {
        self.shared
            .input_events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }

    pub fn drain_released_sequences(&self) -> Vec<u64> {
        self.shared
            .released_sequences
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }
}

impl Drop for DisplayIpcServer {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Ok(mut guard) = self.accept_thread.lock()
            && let Some(handle) = guard.take()
        {
            handle.cancel_and_join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

fn run_accept_loop(
    ctx: hex_toolkit::concurrency::ThreadContext,
    listener: UnixListener,
    shared: Arc<ServerShared>,
) {
    while ctx.is_alive() && !shared.closed.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                shared.connections_accepted.fetch_add(1, Ordering::Relaxed);

                let Ok(read_clone) = stream.try_clone() else {
                    continue;
                };
                let client_write = Arc::new(Mutex::new(stream));

                // Push current cursor and scanout immediately so reconnecting viewers attach in < 1 frame.
                if let Ok(writer) = client_write.lock() {
                    if let Some(cursor) = shared
                        .latest_cursor
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                    {
                        let _ = send_ipc_frame(&writer, MSG_CURSOR_UPDATE, &encode_cursor(&cursor), &[]);
                    }
                    if let Some(frame) = shared
                        .latest_frame
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        && let Ok((payload, fds)) = encode_scanout_frame(&frame)
                    {
                        let _ = send_ipc_frame(&writer, MSG_SCANOUT_FRAME, &payload, &fds);
                    }
                }

                shared
                    .clients
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(client_write.clone());

                let reader_shared = shared.clone();
                if let Ok(handle) = hex_toolkit::concurrency::thread("hextk-ipc-peer")
                    .try_run(move |_ctx| run_client_reader(read_clone, client_write, reader_shared))
                {
                    handle.detach();
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if !ctx.sleep(Duration::from_millis(1)) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

fn run_client_reader(
    read_stream: UnixStream,
    write_handle: Arc<Mutex<UnixStream>>,
    shared: Arc<ServerShared>,
) {
    while !shared.closed.load(Ordering::Acquire) {
        match recv_ipc_frame(&read_stream) {
            Ok(Some(msg)) => match msg.msg_type {
                MSG_HELLO => {
                    if let Some(frame) = shared
                        .latest_frame
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        && let Ok((payload, fds)) = encode_scanout_frame(&frame)
                        && let Ok(writer) = write_handle.lock()
                    {
                        let _ = send_ipc_frame(&writer, MSG_SCANOUT_FRAME, &payload, &fds);
                    }
                }
                MSG_INPUT_EVENT => {
                    if let Ok(ev) = decode_input(&msg.payload) {
                        shared
                            .input_events
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push_back(ev);
                    }
                }
                MSG_FRAME_RELEASE if msg.payload.len() >= 8 => {
                    let seq = u64::from_le_bytes(msg.payload[0..8].try_into().expect("8"));
                    shared
                        .released_sequences
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(seq);
                }
                _ => {}
            },
            Ok(None) => break,
            Err(err) if err.kind() == ErrorKind::Busy => continue,
            Err(_) => break,
        }
    }
    let mut clients = shared.clients.lock().unwrap_or_else(|e| e.into_inner());
    clients.retain(|c| !Arc::ptr_eq(c, &write_handle));
}

struct ClientShared {
    latest_frame: Mutex<Option<ScanoutFrame>>,
    latest_cursor: Mutex<Option<HardwareCursorPlane>>,
    frame_cv: Condvar,
    closed: AtomicBool,
}

/// Viewer-side IPC client implementing both ScanoutSource and InputSink over SCM_RIGHTS.
pub struct DisplayIpcClient {
    name: String,
    write_stream: Mutex<UnixStream>,
    shared: Arc<ClientShared>,
    reader_thread: Mutex<Option<hex_toolkit::concurrency::TaskHandle>>,
}

impl DisplayIpcClient {
    pub fn connect(socket_path: impl AsRef<Path>) -> ToolkitResult<Self> {
        let path = socket_path.as_ref();
        let stream = UnixStream::connect(path).map_err(|e| {
            ipc_err(
                ErrorKind::Io,
                format!("hextk-display-ipc: connect {}: {e}", path.display()),
            )
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let read_stream = stream
            .try_clone()
            .map_err(|e| ipc_err(ErrorKind::Io, format!("hextk-display-ipc: clone: {e}")))?;

        let shared = Arc::new(ClientShared {
            latest_frame: Mutex::new(None),
            latest_cursor: Mutex::new(None),
            frame_cv: Condvar::new(),
            closed: AtomicBool::new(false),
        });
        let reader_shared = shared.clone();
        let reader = hex_toolkit::concurrency::thread("hextk-ipc-viewer")
            .try_run(move |ctx| {
                while ctx.is_alive() && !reader_shared.closed.load(Ordering::Acquire) {
                    match recv_ipc_frame(&read_stream) {
                        Ok(Some(msg)) => match msg.msg_type {
                            MSG_SCANOUT_FRAME => {
                                if let Ok(frame) = decode_scanout_frame(&msg.payload, msg.fds) {
                                    let mut guard = reader_shared
                                        .latest_frame
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    *guard = Some(frame);
                                    reader_shared.frame_cv.notify_all();
                                }
                            }
                            MSG_CURSOR_UPDATE => {
                                if let Ok(cursor) = decode_cursor(&msg.payload) {
                                    let mut guard = reader_shared
                                        .latest_cursor
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    *guard = Some(cursor);
                                }
                            }
                            _ => {}
                        },
                        Ok(None) => break,
                        Err(err) if err.kind() == ErrorKind::Busy => continue,
                        Err(_) => break,
                    }
                }
                reader_shared.closed.store(true, Ordering::Release);
                reader_shared.frame_cv.notify_all();
            })
            .map_err(|e| ipc_err(ErrorKind::Io, format!("hextk-display-ipc: spawn reader: {e}")))?;

        let _ = send_ipc_frame(&stream, MSG_HELLO, &[], &[]);
        Ok(Self {
            name: path.display().to_string(),
            write_stream: Mutex::new(stream),
            shared,
            reader_thread: Mutex::new(Some(reader)),
        })
    }
}

impl Drop for DisplayIpcClient {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Ok(stream) = self.write_stream.lock() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        self.shared.frame_cv.notify_all();
        if let Ok(mut guard) = self.reader_thread.lock()
            && let Some(handle) = guard.take()
        {
            handle.cancel_and_join();
        }
    }
}

impl ScanoutSource for DisplayIpcClient {
    fn source_name(&self) -> &str {
        &self.name
    }

    fn current_scanout(&self) -> ToolkitResult<Option<ScanoutFrame>> {
        Ok(self
            .shared
            .latest_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    fn wait_next_frame(
        &self,
        last_sequence: u64,
        timeout: Duration,
    ) -> ToolkitResult<Option<ScanoutFrame>> {
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .shared
            .latest_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(frame) = &*guard
                && frame.sequence > last_sequence
            {
                return Ok(Some(frame.clone()));
            }
            if self.shared.closed.load(Ordering::Acquire) {
                return Ok(None);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let (next_guard, res) = self
                .shared
                .frame_cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
            if res.timed_out() {
                return Ok(guard
                    .as_ref()
                    .filter(|f| f.sequence > last_sequence)
                    .cloned());
            }
        }
    }

    fn current_cursor(&self) -> Option<HardwareCursorPlane> {
        self.shared
            .latest_cursor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn release_frame(
        &self,
        sequence: u64,
        release_fence: Option<ExplicitSyncFence>,
    ) -> ToolkitResult<()> {
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&sequence.to_le_bytes());
        let mut fds = Vec::new();
        if let Some(fence) = &release_fence {
            payload.push(1);
            fds.push(fence.fd().as_raw_fd());
        } else {
            payload.push(0);
        }
        let stream = self.write_stream.lock().unwrap_or_else(|e| e.into_inner());
        send_ipc_frame(&stream, MSG_FRAME_RELEASE, &payload, &fds)
    }
}

impl InputSink for DisplayIpcClient {
    fn send_input(&self, event: RemoteInputEvent) -> ToolkitResult<()> {
        let payload = encode_input(event);
        let stream = self.write_stream.lock().unwrap_or_else(|e| e.into_inner());
        send_ipc_frame(&stream, MSG_INPUT_EVENT, &payload, &[])
    }
}

#[allow(unsafe_code)]
mod scm_rights {
    use super::{MAX_IPC_FDS, ipc_err};
    use hex_toolkit::{ErrorKind, ToolkitResult};
    use std::ffi::{c_int, c_void};
    use std::os::fd::{FromRawFd, OwnedFd, RawFd};
    use std::ptr;

    const SOL_SOCKET: c_int = 1;
    const SCM_RIGHTS: c_int = 1;
    const MSG_NOSIGNAL: c_int = 0x4000;
    #[cfg(target_os = "linux")]
    const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
    #[cfg(not(target_os = "linux"))]
    const MSG_CMSG_CLOEXEC: c_int = 0;

    #[repr(C)]
    struct IoVec {
        iov_base: *mut c_void,
        iov_len: usize,
    }

    #[repr(C)]
    struct MsgHdr {
        msg_name: *mut c_void,
        msg_namelen: u32,
        msg_iov: *mut IoVec,
        msg_iovlen: usize,
        msg_control: *mut c_void,
        msg_controllen: usize,
        msg_flags: c_int,
    }

    #[repr(C)]
    struct CMsgHdr {
        cmsg_len: usize,
        cmsg_level: c_int,
        cmsg_type: c_int,
    }

    unsafe extern "C" {
        fn sendmsg(sockfd: c_int, msg: *const MsgHdr, flags: c_int) -> isize;
        fn recvmsg(sockfd: c_int, msg: *mut MsgHdr, flags: c_int) -> isize;
    }

    const fn cmsg_align(len: usize) -> usize {
        let align = std::mem::size_of::<usize>();
        (len + align - 1) & !(align - 1)
    }

    const fn cmsg_space(data_len: usize) -> usize {
        cmsg_align(std::mem::size_of::<CMsgHdr>()) + cmsg_align(data_len)
    }

    const fn cmsg_len(data_len: usize) -> usize {
        cmsg_align(std::mem::size_of::<CMsgHdr>()) + data_len
    }

    pub(super) fn send_with_fds(sock: RawFd, data: &[u8], fds: &[RawFd]) -> ToolkitResult<usize> {
        let mut iov = IoVec {
            iov_base: data.as_ptr().cast_mut().cast::<c_void>(),
            iov_len: data.len(),
        };
        let mut ctrl = [0usize; 32];
        let mut msg = MsgHdr {
            msg_name: ptr::null_mut(),
            msg_namelen: 0,
            msg_iov: &mut iov,
            msg_iovlen: 1,
            msg_control: ptr::null_mut(),
            msg_controllen: 0,
            msg_flags: 0,
        };
        if !fds.is_empty() {
            let fd_bytes = std::mem::size_of_val(fds);
            let space = cmsg_space(fd_bytes);
            assert!(space <= std::mem::size_of_val(&ctrl));
            msg.msg_control = ctrl.as_mut_ptr().cast::<c_void>();
            msg.msg_controllen = space;
            unsafe {
                let cmsg = msg.msg_control.cast::<CMsgHdr>();
                (*cmsg).cmsg_level = SOL_SOCKET;
                (*cmsg).cmsg_type = SCM_RIGHTS;
                (*cmsg).cmsg_len = cmsg_len(fd_bytes);
                let data_ptr = msg
                    .msg_control
                    .cast::<u8>()
                    .add(cmsg_align(std::mem::size_of::<CMsgHdr>()))
                    .cast::<RawFd>();
                ptr::copy_nonoverlapping(fds.as_ptr(), data_ptr, fds.len());
            }
        }
        loop {
            let rc = unsafe { sendmsg(sock, &msg, MSG_NOSIGNAL) };
            if rc >= 0 {
                return Ok(rc as usize);
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(ipc_err(ErrorKind::Io, format!("scm_rights sendmsg: {err}")));
        }
    }

    pub(super) fn recv_with_fds(
        sock: RawFd,
        buf: &mut [u8],
        out_fds: &mut Vec<OwnedFd>,
    ) -> ToolkitResult<usize> {
        let mut iov = IoVec {
            iov_base: buf.as_mut_ptr().cast::<c_void>(),
            iov_len: buf.len(),
        };
        let mut ctrl = [0usize; 32];
        let mut msg = MsgHdr {
            msg_name: ptr::null_mut(),
            msg_namelen: 0,
            msg_iov: &mut iov,
            msg_iovlen: 1,
            msg_control: ctrl.as_mut_ptr().cast::<c_void>(),
            msg_controllen: cmsg_space(MAX_IPC_FDS * std::mem::size_of::<RawFd>()),
            msg_flags: 0,
        };
        loop {
            let rc = unsafe { recvmsg(sock, &mut msg, MSG_CMSG_CLOEXEC) };
            if rc >= 0 {
                let mut offset = 0usize;
                let hdr_size = cmsg_align(std::mem::size_of::<CMsgHdr>());
                while offset + std::mem::size_of::<CMsgHdr>() <= msg.msg_controllen {
                    unsafe {
                        let base = msg.msg_control.cast::<u8>().add(offset);
                        let cmsg = &*(base.cast::<CMsgHdr>());
                        if cmsg.cmsg_len < hdr_size || offset + cmsg.cmsg_len > msg.msg_controllen {
                            break;
                        }
                        if cmsg.cmsg_level == SOL_SOCKET && cmsg.cmsg_type == SCM_RIGHTS {
                            let fd_bytes = cmsg.cmsg_len - hdr_size;
                            let count = fd_bytes / std::mem::size_of::<RawFd>();
                            let fd_ptr = base.add(hdr_size).cast::<RawFd>();
                            for i in 0..count {
                                let raw = ptr::read_unaligned(fd_ptr.add(i));
                                if raw >= 0 {
                                    out_fds.push(OwnedFd::from_raw_fd(raw));
                                }
                            }
                        }
                        let step = cmsg_align(cmsg.cmsg_len);
                        if step == 0 {
                            break;
                        }
                        offset += step;
                    }
                }
                return Ok(rc as usize);
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::TimedOut
            {
                return Err(ipc_err(ErrorKind::Busy, "scm_rights recvmsg timeout"));
            }
            return Err(ipc_err(ErrorKind::Io, format!("scm_rights recvmsg: {err}")));
        }
    }
}
