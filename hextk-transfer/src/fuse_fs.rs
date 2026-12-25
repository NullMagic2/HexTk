//! Module: hextk_transfer.fuse_fs
//! Purpose: Pure-Rust FUSE3 wire-protocol (ABI 7.31+) read-only virtual filesystem backed by RemoteStreamSource.
//! Created: 2026-12-25
//! Architecture: Answers LOOKUP/GETATTR/READDIR/STATFS/READLINK purely from RAM ManifestTree,
//! pulls bytes lazily on FUSE_READ with thumbnailer shielding, credit backpressure, and epoch GC.

#![deny(unsafe_code)]

use crate::manifest::{ManifestNode, ManifestTree, ROOT_INODE};
use crate::peer::{OfferEpoch, RemoteStreamSource, TransferEntryId, TransferEntryKind};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};

pub const FUSE_KERNEL_VERSION: u32 = 7;
pub const FUSE_KERNEL_MINOR_VERSION: u32 = 31;

pub const FUSE_LOOKUP: u32 = 1;
pub const FUSE_FORGET: u32 = 2;
pub const FUSE_GETATTR: u32 = 3;
pub const FUSE_SETATTR: u32 = 4;
pub const FUSE_READLINK: u32 = 5;
pub const FUSE_MKDIR: u32 = 9;
pub const FUSE_UNLINK: u32 = 10;
pub const FUSE_OPEN: u32 = 14;
pub const FUSE_READ: u32 = 15;
pub const FUSE_WRITE: u32 = 16;
pub const FUSE_STATFS: u32 = 17;
pub const FUSE_RELEASE: u32 = 18;
pub const FUSE_INIT: u32 = 26;
pub const FUSE_OPENDIR: u32 = 27;
pub const FUSE_READDIR: u32 = 28;
pub const FUSE_RELEASEDIR: u32 = 29;
pub const FUSE_CREATE: u32 = 35;
pub const FUSE_DESTROY: u32 = 38;
pub const FUSE_BATCH_FORGET: u32 = 42;

pub const FUSE_IN_HEADER_BYTES: usize = 40;
pub const FUSE_OUT_HEADER_BYTES: usize = 16;

pub const ERRNO_ENOENT: i32 = 2;
pub const ERRNO_EIO: i32 = 5;
pub const ERRNO_EBADF: i32 = 9;
pub const ERRNO_EAGAIN: i32 = 11;
pub const ERRNO_EACCES: i32 = 13;
pub const ERRNO_ENOTDIR: i32 = 20;
pub const ERRNO_EISDIR: i32 = 21;
pub const ERRNO_EINVAL: i32 = 22;
pub const ERRNO_EMFILE: i32 = 24;
pub const ERRNO_EROFS: i32 = 30;
pub const ERRNO_ENOSYS: i32 = 38;

const S_IFDIR: u32 = 0o040_000;
const S_IFREG: u32 = 0o100_000;
const S_IFLNK: u32 = 0o120_000;
const DT_DIR: u32 = 4;
const DT_REG: u32 = 8;
const DT_LNK: u32 = 10;
const FUSE_FOPEN_KEEP_CACHE: u32 = 1 << 1;
const MAX_SINGLE_READ_BYTES: usize = 1024 * 1024;

/// Configuration for FUSE3 credit-window backpressure, FD quotas, and huge-file thumbnailer shield.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FusePortalConfig {
    pub credit_window_bytes: usize,
    pub max_read_chunk_bytes: usize,
    pub thumbnail_shield_file_threshold: u64,
    pub thumbnail_shield_probe_max_bytes: usize,
    pub max_open_fds: usize,
}

impl Default for FusePortalConfig {
    fn default() -> Self {
        Self {
            credit_window_bytes: 4 * 1024 * 1024,
            max_read_chunk_bytes: 256 * 1024,
            thumbnail_shield_file_threshold: 16 * 1024 * 1024,
            thumbnail_shield_probe_max_bytes: 64 * 1024,
            max_open_fds: 256,
        }
    }
}

/// Bounded in-flight byte credit pool enforcing backpressure across concurrent FUSE readers.
pub struct CreditWindow {
    capacity: usize,
    available: Mutex<usize>,
    cv: Condvar,
    peak_in_flight: AtomicU64,
    total_granted: AtomicU64,
}

impl CreditWindow {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(4096);
        Self {
            capacity: cap,
            available: Mutex::new(cap),
            cv: Condvar::new(),
            peak_in_flight: AtomicU64::new(0),
            total_granted: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn available(&self) -> usize {
        *self.available.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn peak_in_flight(&self) -> u64 {
        self.peak_in_flight.load(Ordering::Acquire)
    }

    pub fn total_granted(&self) -> u64 {
        self.total_granted.load(Ordering::Acquire)
    }

    pub fn acquire<'a>(&'a self, requested: usize) -> CreditLease<'a> {
        let want = requested.clamp(1, self.capacity);
        let mut avail = self.available.lock().unwrap_or_else(|e| e.into_inner());
        while *avail < want {
            avail = self.cv.wait(avail).unwrap_or_else(|e| e.into_inner());
        }
        *avail -= want;
        let in_flight = (self.capacity - *avail) as u64;
        self.peak_in_flight.fetch_max(in_flight, Ordering::AcqRel);
        self.total_granted.fetch_add(want as u64, Ordering::Relaxed);
        CreditLease {
            window: self,
            amount: want,
        }
    }
}

pub struct CreditLease<'a> {
    window: &'a CreditWindow,
    amount: usize,
}

impl Drop for CreditLease<'_> {
    fn drop(&mut self) {
        let mut avail = self.window.available.lock().unwrap_or_else(|e| e.into_inner());
        *avail = (*avail + self.amount).min(self.window.capacity);
        self.window.cv.notify_all();
    }
}

struct EpochSlot {
    epoch: OfferEpoch,
    tree: Arc<ManifestTree>,
    source: Arc<dyn RemoteStreamSource>,
    retired: bool,
    revoked: AtomicBool,
    open_fds: AtomicU64,
}

impl EpochSlot {
    fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }
}

struct OpenHandle {
    epoch: OfferEpoch,
    entry_id: TransferEntryId,
    file_size: u64,
    seen_sequential_start: bool,
    last_end_offset: u64,
}

struct FsState {
    active_epoch: Option<OfferEpoch>,
    epochs: HashMap<OfferEpoch, Arc<EpochSlot>>,
    handles: HashMap<u64, OpenHandle>,
    dir_handles: HashMap<u64, (OfferEpoch, u64)>,
    next_fh: u64,
}

/// Read-only RAM-indexed FUSE3 virtual filesystem with lazy RemoteStreamSource pulls & epoch GC.
pub struct FuseVirtualFs {
    config: FusePortalConfig,
    credits: CreditWindow,
    state: RwLock<FsState>,
    peer_read_calls: AtomicU64,
    shielded_probes: AtomicU64,
    gc_epochs: AtomicU64,
}

impl FuseVirtualFs {
    pub fn new(config: FusePortalConfig) -> Self {
        Self {
            credits: CreditWindow::new(config.credit_window_bytes),
            config,
            state: RwLock::new(FsState {
                active_epoch: None,
                epochs: HashMap::new(),
                handles: HashMap::new(),
                dir_handles: HashMap::new(),
                next_fh: 0,
            }),
            peer_read_calls: AtomicU64::new(0),
            shielded_probes: AtomicU64::new(0),
            gc_epochs: AtomicU64::new(0),
        }
    }

    pub fn config(&self) -> FusePortalConfig {
        self.config
    }

    pub fn credit_window(&self) -> &CreditWindow {
        &self.credits
    }

    pub fn peer_read_calls(&self) -> u64 {
        self.peer_read_calls.load(Ordering::Acquire)
    }

    pub fn shielded_probes(&self) -> u64 {
        self.shielded_probes.load(Ordering::Acquire)
    }

    pub fn gc_epochs(&self) -> u64 {
        self.gc_epochs.load(Ordering::Acquire)
    }

    pub fn live_epoch_count(&self) -> usize {
        self.state.read().unwrap_or_else(|e| e.into_inner()).epochs.len()
    }

    pub fn active_epoch(&self) -> Option<OfferEpoch> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).active_epoch
    }

    pub fn open_fd_count(&self, epoch: OfferEpoch) -> u64 {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .epochs
            .get(&epoch)
            .map_or(0, |slot| slot.open_fds.load(Ordering::Acquire))
    }

    /// Publishes a new RAM-indexed epoch; retires any prior epoch so it GCs once open FDs reach 0.
    pub fn publish_epoch(
        &self,
        tree: Arc<ManifestTree>,
        source: Arc<dyn RemoteStreamSource>,
    ) -> OfferEpoch {
        let epoch = tree.epoch();
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = state.active_epoch.replace(epoch)
            && prev != epoch
            && let Some(prev_slot) = state.epochs.get_mut(&prev)
        {
            if let Some(slot) = Arc::get_mut(prev_slot) {
                slot.retired = true;
            } else {
                let cloned = Arc::new(EpochSlot {
                    epoch: prev_slot.epoch,
                    tree: prev_slot.tree.clone(),
                    source: prev_slot.source.clone(),
                    retired: true,
                    revoked: AtomicBool::new(prev_slot.is_revoked()),
                    open_fds: AtomicU64::new(prev_slot.open_fds.load(Ordering::Acquire)),
                });
                *prev_slot = cloned;
            }
        }
        state.epochs.insert(
            epoch,
            Arc::new(EpochSlot {
                epoch,
                tree,
                source,
                retired: false,
                revoked: AtomicBool::new(false),
                open_fds: AtomicU64::new(0),
            }),
        );
        self.gc_retired_locked(&mut state);
        epoch
    }

    /// Immediately revokes an epoch (e.g. policy disabled); GCs right away if open FD count is 0.
    pub fn revoke_epoch(&self, epoch: OfferEpoch) -> bool {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if state.active_epoch == Some(epoch) {
            state.active_epoch = None;
        }
        let Some(slot) = state.epochs.get(&epoch).cloned() else {
            return false;
        };
        slot.revoked.store(true, Ordering::Release);
        slot.source.revoke_epoch(epoch);
        if slot.open_fds.load(Ordering::Acquire) == 0 {
            state.epochs.remove(&epoch);
            self.gc_epochs.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    /// Revokes every currently active or retired epoch (used on global or session disable).
    pub fn revoke_all(&self) {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        state.active_epoch = None;
        let to_remove: Vec<OfferEpoch> = state
            .epochs
            .iter()
            .filter_map(|(&ep, slot)| {
                slot.revoked.store(true, Ordering::Release);
                slot.source.revoke_epoch(ep);
                (slot.open_fds.load(Ordering::Acquire) == 0).then_some(ep)
            })
            .collect();
        for ep in to_remove {
            state.epochs.remove(&ep);
            self.gc_epochs.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn gc_retired_locked(&self, state: &mut FsState) {
        let dead: Vec<OfferEpoch> = state
            .epochs
            .iter()
            .filter_map(|(&ep, slot)| {
                let removable = (slot.retired || slot.is_revoked())
                    && state.active_epoch != Some(ep)
                    && slot.open_fds.load(Ordering::Acquire) == 0;
                removable.then_some(ep)
            })
            .collect();
        for ep in dead {
            state.epochs.remove(&ep);
            self.gc_epochs.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn active_slot(&self) -> Result<Arc<EpochSlot>, i32> {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        let ep = state.active_epoch.ok_or(ERRNO_ENOENT)?;
        let slot = state.epochs.get(&ep).cloned().ok_or(ERRNO_ENOENT)?;
        if slot.is_revoked() {
            return Err(ERRNO_EACCES);
        }
        Ok(slot)
    }

    /// Dispatches one binary Linux FUSE3 request frame and returns the complete response frame
    /// (or None for FUSE_FORGET / FUSE_BATCH_FORGET which expect no kernel reply).
    pub fn handle_fuse_packet(&self, packet: &[u8]) -> Option<Vec<u8>> {
        if packet.len() < FUSE_IN_HEADER_BYTES {
            return Some(encode_fuse_error(0, ERRNO_EINVAL));
        }
        let len = u32::from_le_bytes(packet[0..4].try_into().expect("4")) as usize;
        let opcode = u32::from_le_bytes(packet[4..8].try_into().expect("4"));
        let unique = u64::from_le_bytes(packet[8..16].try_into().expect("8"));
        let nodeid = u64::from_le_bytes(packet[16..24].try_into().expect("8"));
        if len > packet.len() || len < FUSE_IN_HEADER_BYTES {
            return Some(encode_fuse_error(unique, ERRNO_EINVAL));
        }
        let body = &packet[FUSE_IN_HEADER_BYTES..len];

        match opcode {
            FUSE_FORGET | FUSE_BATCH_FORGET => None,
            FUSE_INIT => Some(self.op_init(unique, body)),
            FUSE_DESTROY => Some(encode_fuse_ok(unique, &[])),
            FUSE_LOOKUP => Some(self.op_lookup(unique, nodeid, body)),
            FUSE_GETATTR => Some(self.op_getattr(unique, nodeid)),
            FUSE_READLINK => Some(self.op_readlink(unique, nodeid)),
            FUSE_STATFS => Some(self.op_statfs(unique)),
            FUSE_OPEN => Some(self.op_open(unique, nodeid)),
            FUSE_READ => Some(self.op_read(unique, body)),
            FUSE_RELEASE => Some(self.op_release(unique, body)),
            FUSE_OPENDIR => Some(self.op_opendir(unique, nodeid)),
            FUSE_READDIR => Some(self.op_readdir(unique, nodeid, body)),
            FUSE_RELEASEDIR => Some(self.op_releasedir(unique, body)),
            FUSE_WRITE | FUSE_SETATTR | FUSE_MKDIR | FUSE_UNLINK | FUSE_CREATE => {
                Some(encode_fuse_error(unique, ERRNO_EROFS))
            }
            _ => Some(encode_fuse_error(unique, ERRNO_ENOSYS)),
        }
    }

    /// Runs a FUSE3 wire loop over any Read+Write channel (/dev/fuse or UnixStream/pipe test pair).
    pub fn serve_channel(&self, channel: &mut (impl Read + Write)) -> ToolkitResult<u64> {
        let mut handled = 0u64;
        let mut hdr = [0u8; FUSE_IN_HEADER_BYTES];
        loop {
            match read_exact_or_eof(channel, &mut hdr)? {
                false => return Ok(handled),
                true => {}
            }
            let len = u32::from_le_bytes(hdr[0..4].try_into().expect("4")) as usize;
            if len < FUSE_IN_HEADER_BYTES || len > MAX_SINGLE_READ_BYTES + 4096 {
                return Err(ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::InvalidArgument,
                    "fuse3: invalid request frame length",
                ));
            }
            let mut packet = vec![0u8; len];
            packet[..FUSE_IN_HEADER_BYTES].copy_from_slice(&hdr);
            if len > FUSE_IN_HEADER_BYTES {
                channel
                    .read_exact(&mut packet[FUSE_IN_HEADER_BYTES..])
                    .map_err(|e| {
                        ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("fuse3: read: {e}"))
                    })?;
            }
            let opcode = u32::from_le_bytes(hdr[4..8].try_into().expect("4"));
            if let Some(reply) = self.handle_fuse_packet(&packet) {
                channel.write_all(&reply).map_err(|e| {
                    ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("fuse3: write: {e}"))
                })?;
            }
            handled += 1;
            if opcode == FUSE_DESTROY {
                return Ok(handled);
            }
        }
    }

    fn op_init(&self, unique: u64, _body: &[u8]) -> Vec<u8> {
        let mut out = [0u8; 64];
        out[0..4].copy_from_slice(&FUSE_KERNEL_VERSION.to_le_bytes());
        out[4..8].copy_from_slice(&FUSE_KERNEL_MINOR_VERSION.to_le_bytes());
        out[8..12].copy_from_slice(&(self.config.max_read_chunk_bytes as u32).to_le_bytes());
        out[24..28].copy_from_slice(&(self.config.max_read_chunk_bytes as u32).to_le_bytes());
        encode_fuse_ok(unique, &out)
    }

    fn op_lookup(&self, unique: u64, parent: u64, body: &[u8]) -> Vec<u8> {
        let slot = match self.active_slot() {
            Ok(s) => s,
            Err(errno) => return encode_fuse_error(unique, errno),
        };
        let nul = body.iter().position(|&b| b == 0).unwrap_or(body.len());
        let Ok(name) = std::str::from_utf8(&body[..nul]) else {
            return encode_fuse_error(unique, ERRNO_EINVAL);
        };
        let Some(node) = slot.tree.lookup(parent, name) else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        encode_fuse_ok(unique, &encode_entry_out(node, slot.epoch.0))
    }

    fn op_getattr(&self, unique: u64, nodeid: u64) -> Vec<u8> {
        let slot = match self.active_slot() {
            Ok(s) => s,
            Err(errno) => return encode_fuse_error(unique, errno),
        };
        let Some(node) = slot.tree.node(nodeid) else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        encode_fuse_ok(unique, &encode_attr_out(node))
    }

    fn op_readlink(&self, unique: u64, nodeid: u64) -> Vec<u8> {
        let slot = match self.active_slot() {
            Ok(s) => s,
            Err(errno) => return encode_fuse_error(unique, errno),
        };
        let Some(node) = slot.tree.node(nodeid) else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        match &node.kind {
            TransferEntryKind::Symlink { target } => encode_fuse_ok(unique, target.as_bytes()),
            _ => encode_fuse_error(unique, ERRNO_EINVAL),
        }
    }

    fn op_statfs(&self, unique: u64) -> Vec<u8> {
        let (total_bytes, file_count) = match self.active_slot() {
            Ok(s) => (s.tree.total_bytes(), s.tree.file_count()),
            Err(_) => (0, 0),
        };
        let bsize = 4096u32;
        let blocks = total_bytes.div_ceil(u64::from(bsize)).max(1);
        let mut out = [0u8; 80];
        out[0..8].copy_from_slice(&blocks.to_le_bytes());
        out[8..16].copy_from_slice(&0u64.to_le_bytes());
        out[16..24].copy_from_slice(&0u64.to_le_bytes());
        out[24..32].copy_from_slice(&file_count.to_le_bytes());
        out[32..40].copy_from_slice(&0u64.to_le_bytes());
        out[40..44].copy_from_slice(&bsize.to_le_bytes());
        out[44..48].copy_from_slice(&255u32.to_le_bytes());
        out[48..52].copy_from_slice(&bsize.to_le_bytes());
        encode_fuse_ok(unique, &out)
    }

    fn op_open(&self, unique: u64, nodeid: u64) -> Vec<u8> {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if state.handles.len() >= self.config.max_open_fds {
            return encode_fuse_error(unique, ERRNO_EMFILE);
        }
        let Some(ep) = state.active_epoch else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        let Some(slot) = state.epochs.get(&ep).cloned() else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        if slot.is_revoked() {
            return encode_fuse_error(unique, ERRNO_EACCES);
        }
        let Some(node) = slot.tree.node(nodeid) else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        if !matches!(node.kind, TransferEntryKind::RegularFile) {
            return encode_fuse_error(unique, ERRNO_EISDIR);
        }
        let Some(entry_id) = node.entry_id else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        state.next_fh = state.next_fh.saturating_add(1);
        let fh = state.next_fh;
        slot.open_fds.fetch_add(1, Ordering::AcqRel);
        state.handles.insert(
            fh,
            OpenHandle {
                epoch: ep,
                entry_id,
                file_size: node.size_bytes,
                seen_sequential_start: false,
                last_end_offset: 0,
            },
        );
        let mut out = [0u8; 16];
        out[0..8].copy_from_slice(&fh.to_le_bytes());
        out[8..12].copy_from_slice(&FUSE_FOPEN_KEEP_CACHE.to_le_bytes());
        encode_fuse_ok(unique, &out)
    }

    fn op_read(&self, unique: u64, body: &[u8]) -> Vec<u8> {
        if body.len() < 20 {
            return encode_fuse_error(unique, ERRNO_EINVAL);
        }
        let fh = u64::from_le_bytes(body[0..8].try_into().expect("8"));
        let offset = u64::from_le_bytes(body[8..16].try_into().expect("8"));
        let req_size = u32::from_le_bytes(body[16..20].try_into().expect("4")) as usize;

        let (slot, entry_id, file_size, shielded) = {
            let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
            let Some(handle) = state.handles.get_mut(&fh) else {
                return encode_fuse_error(unique, ERRNO_EBADF);
            };
            let ep = handle.epoch;
            let entry_id = handle.entry_id;
            let file_size = handle.file_size;

            let is_probe = file_size >= self.config.thumbnail_shield_file_threshold
                && offset > 0
                && !handle.seen_sequential_start
                && req_size <= self.config.thumbnail_shield_probe_max_bytes;

            if !is_probe && (offset == 0 || offset == handle.last_end_offset) {
                handle.seen_sequential_start = true;
            }
            let Some(slot) = state.epochs.get(&ep).cloned() else {
                return encode_fuse_error(unique, ERRNO_ENOENT);
            };
            (slot, entry_id, file_size, is_probe)
        };

        if slot.is_revoked() {
            return encode_fuse_error(unique, ERRNO_EACCES);
        }
        if shielded {
            self.shielded_probes.fetch_add(1, Ordering::Relaxed);
            return encode_fuse_error(unique, ERRNO_EAGAIN);
        }
        if offset >= file_size || req_size == 0 {
            return encode_fuse_ok(unique, &[]);
        }

        let remaining = usize::try_from(file_size - offset).unwrap_or(usize::MAX);
        let to_read = req_size
            .min(remaining)
            .min(self.config.max_read_chunk_bytes)
            .min(MAX_SINGLE_READ_BYTES);
        let _lease = self.credits.acquire(to_read);

        if slot.is_revoked() {
            return encode_fuse_error(unique, ERRNO_EACCES);
        }
        self.peer_read_calls.fetch_add(1, Ordering::Relaxed);
        let mut buf = vec![0u8; to_read];
        match slot.source.read_range(slot.epoch, entry_id, offset, &mut buf) {
            Ok(n) => {
                buf.truncate(n);
                if let Ok(mut state) = self.state.write()
                    && let Some(h) = state.handles.get_mut(&fh)
                {
                    h.last_end_offset = offset.saturating_add(n as u64);
                }
                encode_fuse_ok(unique, &buf)
            }
            Err(err) => {
                let errno = if err.kind() == ErrorKind::PermissionDenied {
                    ERRNO_EACCES
                } else {
                    ERRNO_EIO
                };
                encode_fuse_error(unique, errno)
            }
        }
    }

    fn op_release(&self, unique: u64, body: &[u8]) -> Vec<u8> {
        if body.len() < 8 {
            return encode_fuse_error(unique, ERRNO_EINVAL);
        }
        let fh = u64::from_le_bytes(body[0..8].try_into().expect("8"));
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = state.handles.remove(&fh)
            && let Some(slot) = state.epochs.get(&handle.epoch)
        {
            let prev = slot.open_fds.fetch_sub(1, Ordering::AcqRel);
            if prev <= 1 {
                self.gc_retired_locked(&mut state);
            }
        }
        encode_fuse_ok(unique, &[])
    }

    fn op_opendir(&self, unique: u64, nodeid: u64) -> Vec<u8> {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        let Some(ep) = state.active_epoch else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        let Some(slot) = state.epochs.get(&ep).cloned() else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        if slot.is_revoked() {
            return encode_fuse_error(unique, ERRNO_EACCES);
        }
        let Some(node) = slot.tree.node(nodeid) else {
            return encode_fuse_error(unique, ERRNO_ENOENT);
        };
        if !matches!(node.kind, TransferEntryKind::Directory) {
            return encode_fuse_error(unique, ERRNO_ENOTDIR);
        }
        state.next_fh = state.next_fh.saturating_add(1);
        let fh = state.next_fh;
        state.dir_handles.insert(fh, (ep, nodeid));
        let mut out = [0u8; 16];
        out[0..8].copy_from_slice(&fh.to_le_bytes());
        encode_fuse_ok(unique, &out)
    }

    fn op_readdir(&self, unique: u64, nodeid: u64, body: &[u8]) -> Vec<u8> {
        if body.len() < 20 {
            return encode_fuse_error(unique, ERRNO_EINVAL);
        }
        let offset = u64::from_le_bytes(body[8..16].try_into().expect("8")) as usize;
        let max_bytes = u32::from_le_bytes(body[16..20].try_into().expect("4")) as usize;
        let slot = match self.active_slot() {
            Ok(s) => s,
            Err(errno) => return encode_fuse_error(unique, errno),
        };
        let Some(children) = slot.tree.children(nodeid) else {
            return encode_fuse_error(unique, ERRNO_ENOTDIR);
        };
        let mut out = Vec::new();
        for (idx, child) in children.into_iter().enumerate().skip(offset) {
            let name_bytes = child.name.as_bytes();
            let entry_len = (24 + name_bytes.len() + 7) & !7;
            if out.len() + entry_len > max_bytes {
                break;
            }
            let next_off = (idx + 1) as u64;
            let dtype = match child.kind {
                TransferEntryKind::Directory => DT_DIR,
                TransferEntryKind::RegularFile => DT_REG,
                TransferEntryKind::Symlink { .. } => DT_LNK,
            };
            out.extend_from_slice(&child.inode.to_le_bytes());
            out.extend_from_slice(&next_off.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&dtype.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.resize(out.len() + (entry_len - (24 + name_bytes.len())), 0);
        }
        encode_fuse_ok(unique, &out)
    }

    fn op_releasedir(&self, unique: u64, body: &[u8]) -> Vec<u8> {
        if body.len() < 8 {
            return encode_fuse_error(unique, ERRNO_EINVAL);
        }
        let fh = u64::from_le_bytes(body[0..8].try_into().expect("8"));
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        state.dir_handles.remove(&fh);
        encode_fuse_ok(unique, &[])
    }
}

fn read_exact_or_eof(r: &mut impl Read, buf: &mut [u8]) -> ToolkitResult<bool> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    "fuse3: unexpected EOF mid-header",
                ));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(ToolkitError::message(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    format!("fuse3: read header: {e}"),
                ));
            }
        }
    }
    Ok(true)
}

pub fn encode_fuse_in_header(opcode: u32, unique: u64, nodeid: u64, body: &[u8]) -> Vec<u8> {
    let total = (FUSE_IN_HEADER_BYTES + body.len()) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&unique.to_le_bytes());
    out.extend_from_slice(&nodeid.to_le_bytes());
    out.resize(FUSE_IN_HEADER_BYTES, 0);
    out.extend_from_slice(body);
    out
}

fn encode_fuse_ok(unique: u64, payload: &[u8]) -> Vec<u8> {
    let total = (FUSE_OUT_HEADER_BYTES + payload.len()) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&unique.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn encode_fuse_error(unique: u64, errno: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(FUSE_OUT_HEADER_BYTES);
    out.extend_from_slice(&(FUSE_OUT_HEADER_BYTES as u32).to_le_bytes());
    out.extend_from_slice(&(-errno).to_le_bytes());
    out.extend_from_slice(&unique.to_le_bytes());
    out
}

fn encode_fuse_attr(node: &ManifestNode) -> [u8; 88] {
    let mut a = [0u8; 88];
    let file_type = match node.kind {
        TransferEntryKind::Directory => S_IFDIR,
        TransferEntryKind::RegularFile => S_IFREG,
        TransferEntryKind::Symlink { .. } => S_IFLNK,
    };
    let nlink = if matches!(node.kind, TransferEntryKind::Directory) {
        2u32
    } else {
        1u32
    };
    let blocks = node.size_bytes.div_ceil(512);
    a[0..8].copy_from_slice(&node.inode.to_le_bytes());
    a[8..16].copy_from_slice(&node.size_bytes.to_le_bytes());
    a[16..24].copy_from_slice(&blocks.to_le_bytes());
    a[24..32].copy_from_slice(&(node.mtime_secs as u64).to_le_bytes());
    a[32..40].copy_from_slice(&(node.mtime_secs as u64).to_le_bytes());
    a[40..48].copy_from_slice(&(node.mtime_secs as u64).to_le_bytes());
    a[60..64].copy_from_slice(&(file_type | (node.mode & 0o777)).to_le_bytes());
    a[64..68].copy_from_slice(&nlink.to_le_bytes());
    a[80..84].copy_from_slice(&4096u32.to_le_bytes());
    a
}

fn encode_attr_out(node: &ManifestNode) -> [u8; 104] {
    let mut out = [0u8; 104];
    out[0..8].copy_from_slice(&1u64.to_le_bytes());
    out[16..104].copy_from_slice(&encode_fuse_attr(node));
    out
}

fn encode_entry_out(node: &ManifestNode, generation: u64) -> [u8; 128] {
    let mut out = [0u8; 128];
    out[0..8].copy_from_slice(&node.inode.to_le_bytes());
    out[8..16].copy_from_slice(&generation.to_le_bytes());
    out[16..24].copy_from_slice(&1u64.to_le_bytes());
    out[24..32].copy_from_slice(&1u64.to_le_bytes());
    out[40..128].copy_from_slice(&encode_fuse_attr(node));
    out
}

/// Checks if a nodeid is the root inode.
pub const fn is_root_inode(inode: u64) -> bool {
    inode == ROOT_INODE
}
