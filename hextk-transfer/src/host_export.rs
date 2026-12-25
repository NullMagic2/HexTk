//! Module: hextk_transfer.host_export
//! Purpose: Symmetric Host -> Peer lazy HostRangeReader, URI/portal offer parser, and exporter.
//! Created: 2026-12-25
//! Architecture: Intercepts host text/uri-list, gnome-copied-files, and XDG FileTransfer offers,
//! collects metadata only on copy (0 bytes read, 0 FDs held), and pulls byte ranges lazily on paste.

#![deny(unsafe_code)]

use crate::mime::{MIME_GNOME_COPIED_FILES, MIME_TEXT_URI_LIST, MIME_XDG_FILE_TRANSFER};
use crate::peer::{
    HostRangeReader, OfferEpoch, TransferEntry, TransferEntryId, TransferEntryKind,
    TransferManifest,
};
use crate::policy::{ShareChannel, TransferDirection};
use crate::progress::TransferHandle;
use crate::session::{PolicyChangeEvent, TransferSession};
use crate::xdg_file_transfer::{XdgPortalTransport, XdgTransferKey};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const MAX_CACHED_OPEN_FDS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GnomeCopyAction {
    Copy,
    Cut,
}

fn bad_offer(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, msg)
}

fn denied(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::PermissionDenied, msg)
}

/// Percent-decodes a file:// URI into a host filesystem PathBuf, rejecting non-file schemes.
pub fn parse_file_uri(uri: &str) -> ToolkitResult<PathBuf> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .ok_or_else(|| bad_offer("host export: expected file:// URI"))?;
    if !rest.starts_with('/') {
        return Err(bad_offer("host export: file URI must have absolute path"));
    }
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(bad_offer("host export: truncated percent-escape in URI"));
            }
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            let b = (hi << 4) | lo;
            if b == 0 {
                return Err(bad_offer("host export: NUL byte in file URI"));
            }
            decoded.push(b);
            i += 3;
        } else if bytes[i] == 0 {
            return Err(bad_offer("host export: NUL byte in file URI"));
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(decoded).map_err(|_| {
        ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidText, "host export: non-utf8 path")
    })?;
    Ok(PathBuf::from(text))
}

fn hex_nibble(b: u8) -> ToolkitResult<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(bad_offer("host export: invalid hex escape in file URI")),
    }
}

/// Parses RFC 2483 text/uri-list bytes into host filesystem paths (ignoring comments and blanks).
pub fn parse_uri_list(bytes: &[u8]) -> ToolkitResult<Vec<PathBuf>> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidText, "host export: non-utf8 uri-list")
    })?;
    let mut paths = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        paths.push(parse_file_uri(trimmed)?);
    }
    Ok(paths)
}

/// Parses x-special/gnome-copied-files into (action, host paths).
pub fn parse_gnome_copied_files(bytes: &[u8]) -> ToolkitResult<(GnomeCopyAction, Vec<PathBuf>)> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidText, "host export: non-utf8 gnome list")
    })?;
    let mut lines = text.lines();
    let header = lines
        .next()
        .map(str::trim)
        .ok_or_else(|| bad_offer("host export: empty gnome-copied-files payload"))?;
    let action = match header {
        "copy" => GnomeCopyAction::Copy,
        "cut" => GnomeCopyAction::Cut,
        _ => return Err(bad_offer("host export: unknown gnome-copied-files action")),
    };
    let mut paths = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            paths.push(parse_file_uri(trimmed)?);
        }
    }
    Ok((action, paths))
}

/// Resolves host paths from text/uri-list, x-special/gnome-copied-files, or XDG FileTransfer.
pub fn resolve_host_file_offer(
    mime: &str,
    payload: &[u8],
    xdg_portal: Option<&dyn XdgPortalTransport>,
) -> ToolkitResult<Vec<PathBuf>> {
    match mime {
        MIME_TEXT_URI_LIST => parse_uri_list(payload),
        MIME_GNOME_COPIED_FILES => Ok(parse_gnome_copied_files(payload)?.1),
        MIME_XDG_FILE_TRANSFER => {
            let portal = xdg_portal.ok_or_else(|| {
                ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::Unavailable,
                    "host export: XDG FileTransfer portal transport unavailable",
                )
            })?;
            let key_str = std::str::from_utf8(payload)
                .map_err(|_| bad_offer("host export: invalid XDG transfer key"))?
                .trim_matches(|c| c == '\0' || c == '\r' || c == '\n' || c == ' ');
            if key_str.is_empty() {
                return Err(bad_offer("host export: empty XDG transfer key"));
            }
            portal.retrieve_files(&XdgTransferKey(key_str.to_owned()))
        }
        _ => Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::Unsupported,
            "host export: unsupported file offer MIME type",
        )),
    }
}

struct ExportEntry {
    host_path: PathBuf,
    size_bytes: u64,
}

struct FdCache {
    files: HashMap<TransferEntryId, File>,
    order: Vec<TransferEntryId>,
    completed_entries: HashSet<TransferEntryId>,
}

/// Lazy Host -> Peer byte-range reader holding 0 FDs and reading 0 bytes until peer calls read_range.
/// Automatically drops every cached FD on cancel, SharingPolicy revocation, or Drop.
pub struct LazyHostRangeReader {
    epoch: OfferEpoch,
    session: Option<TransferSession>,
    manifest: TransferManifest,
    entries: HashMap<TransferEntryId, ExportEntry>,
    handle: TransferHandle,
    revoked: AtomicBool,
    bytes_read_from_disk: AtomicU64,
    disk_read_calls: AtomicU64,
    fd_cache: Mutex<FdCache>,
    policy_sub_id: Mutex<Option<u64>>,
}

impl LazyHostRangeReader {
    /// Builds a stat-only TransferManifest for host paths with zero file opens or payload reads.
    pub fn from_host_paths(
        epoch: OfferEpoch,
        session: Option<TransferSession>,
        host_paths: &[PathBuf],
    ) -> ToolkitResult<(Arc<Self>, TransferHandle)> {
        if host_paths.is_empty() {
            return Err(bad_offer("host export: no host files offered"));
        }
        let mut manifest_entries = Vec::new();
        let mut entry_map = HashMap::new();
        let mut next_id = 1u64;

        for root in host_paths {
            let base_name = root
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| bad_offer("host export: path lacks valid UTF-8 file name"))?;
            collect_stat_entries(
                root,
                base_name,
                &mut next_id,
                &mut manifest_entries,
                &mut entry_map,
            )?;
        }

        let manifest = TransferManifest::new(epoch, manifest_entries);
        let session_id = session
            .as_ref()
            .map_or(crate::peer::SessionId(0), TransferSession::id);
        let handle = TransferHandle::new(
            session_id,
            epoch,
            TransferDirection::HostToGuest,
            manifest.file_count() as u64,
            manifest.total_bytes,
        );

        let reader = Arc::new(Self {
            epoch,
            session: session.clone(),
            manifest,
            entries: entry_map,
            handle: handle.clone(),
            revoked: AtomicBool::new(false),
            bytes_read_from_disk: AtomicU64::new(0),
            disk_read_calls: AtomicU64::new(0),
            fd_cache: Mutex::new(FdCache {
                files: HashMap::new(),
                order: Vec::new(),
                completed_entries: HashSet::new(),
            }),
            policy_sub_id: Mutex::new(None),
        });

        let weak_for_cancel = Arc::downgrade(&reader);
        handle.on_abort(move || {
            if let Some(r) = weak_for_cancel.upgrade() {
                r.close_all_fds();
            }
        });

        if let Some(sess) = session {
            let weak_for_policy = Arc::downgrade(&reader);
            let sub_id = sess.subscribe_policy(move |ev: PolicyChangeEvent| {
                if ev.revocation.files_host_to_guest
                    && let Some(r) = weak_for_policy.upgrade()
                {
                    r.revoke();
                }
            });
            if let Ok(mut guard) = reader.policy_sub_id.lock() {
                *guard = Some(sub_id);
            }
        }

        Ok((reader, handle))
    }

    pub fn transfer_handle(&self) -> TransferHandle {
        self.handle.clone()
    }

    pub fn epoch(&self) -> OfferEpoch {
        self.epoch
    }

    pub fn bytes_read_from_disk(&self) -> u64 {
        self.bytes_read_from_disk.load(Ordering::Acquire)
    }

    pub fn disk_read_calls(&self) -> u64 {
        self.disk_read_calls.load(Ordering::Acquire)
    }

    pub fn open_fd_count(&self) -> usize {
        self.fd_cache
            .lock()
            .map(|c| c.files.len())
            .unwrap_or(0)
    }

    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.handle.revoke();
        self.close_all_fds();
        if let Some(sess) = &self.session {
            let _ = sess.peer().revoke_host_files(self.epoch);
        }
    }

    fn close_all_fds(&self) {
        if let Ok(mut cache) = self.fd_cache.lock() {
            cache.files.clear();
            cache.order.clear();
        }
    }

    fn check_active(&self) -> ToolkitResult<()> {
        if self.revoked.load(Ordering::Acquire) || self.handle.is_cancelled() {
            self.close_all_fds();
            return Err(denied("host export: transfer cancelled or policy revoked"));
        }
        if let Some(sess) = &self.session
            && sess
                .check_allowed(ShareChannel::Files, TransferDirection::HostToGuest)
                .is_err()
        {
            self.revoke();
            return Err(denied("host export: HostToGuest file transfer revoked"));
        }
        Ok(())
    }
}

impl Drop for LazyHostRangeReader {
    fn drop(&mut self) {
        if let Some(sess) = &self.session
            && let Ok(mut guard) = self.policy_sub_id.lock()
            && let Some(sub_id) = guard.take()
        {
            sess.unsubscribe_policy(sub_id);
        }
        self.close_all_fds();
    }
}

impl HostRangeReader for LazyHostRangeReader {
    fn stat_manifest(&self) -> ToolkitResult<TransferManifest> {
        self.check_active()?;
        Ok(self.manifest.clone())
    }

    fn read_range(
        &self,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        self.check_active()?;
        let meta = self.entries.get(&entry).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Io, ErrorKind::NotFound, "host export: unknown entry id")
        })?;
        if offset >= meta.size_bytes || buf.is_empty() {
            return Ok(0);
        }
        let remaining = usize::try_from(meta.size_bytes - offset).unwrap_or(usize::MAX);
        let to_read = buf.len().min(remaining);

        let mut cache = self.fd_cache.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            cache.files.clear();
            cache.order.clear();
            return Err(denied("host export: transfer cancelled"));
        }
        if !cache.files.contains_key(&entry) {
            if cache.files.len() >= MAX_CACHED_OPEN_FDS
                && let Some(oldest) = cache.order.first().copied()
            {
                cache.order.remove(0);
                cache.files.remove(&oldest);
            }
            let file = File::open(&meta.host_path).map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    format!("host export: open {}: {e}", meta.host_path.display()),
                )
            })?;
            cache.files.insert(entry, file);
            cache.order.push(entry);
        }

        let file = cache.files.get_mut(&entry).expect("entry just inserted");
        file.seek(SeekFrom::Start(offset)).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("host export: seek: {e}"))
        })?;
        let n = file.read(&mut buf[..to_read]).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("host export: read: {e}"))
        })?;

        self.disk_read_calls.fetch_add(1, Ordering::Relaxed);
        self.bytes_read_from_disk.fetch_add(n as u64, Ordering::Relaxed);

        let end_offset = offset.saturating_add(n as u64);
        if end_offset >= meta.size_bytes {
            cache.completed_entries.insert(entry);
            // Close completed entry FD proactively so long transfers never accumulate FDs.
            cache.files.remove(&entry);
            cache.order.retain(|&id| id != entry);
        }
        let files_done = cache.completed_entries.len() as u64;
        drop(cache);

        self.handle.record_progress(n as u64, files_done);
        Ok(n)
    }

    fn cancel(&self) {
        self.handle.cancel();
        self.close_all_fds();
    }

    fn is_cancelled(&self) -> bool {
        self.revoked.load(Ordering::Acquire) || self.handle.is_cancelled()
    }
}

fn collect_stat_entries(
    path: &Path,
    rel_path: &str,
    next_id: &mut u64,
    out: &mut Vec<TransferEntry>,
    map: &mut HashMap<TransferEntryId, ExportEntry>,
) -> ToolkitResult<()> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| {
        ToolkitError::message(
            ErrorDomain::Io,
            ErrorKind::Io,
            format!("host export: stat {}: {e}", path.display()),
        )
    })?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);

    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    };
    #[cfg(not(unix))]
    let mode = if meta.is_dir() { 0o555 } else { 0o444 };

    let id = TransferEntryId(*next_id);
    *next_id = next_id.saturating_add(1);

    if meta.is_file() {
        out.push(TransferEntry {
            id,
            relative_path: rel_path.to_owned(),
            kind: TransferEntryKind::RegularFile,
            size_bytes: meta.len(),
            mode,
            mtime_secs,
        });
        map.insert(
            id,
            ExportEntry {
                host_path: path.to_path_buf(),
                size_bytes: meta.len(),
            },
        );
    } else if meta.is_dir() {
        out.push(TransferEntry {
            id,
            relative_path: rel_path.to_owned(),
            kind: TransferEntryKind::Directory,
            size_bytes: 0,
            mode,
            mtime_secs,
        });
        let read_dir = std::fs::read_dir(path).map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Io,
                ErrorKind::Io,
                format!("host export: readdir {}: {e}", path.display()),
            )
        })?;
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    format!("host export: dir entry: {e}"),
                )
            })?;
            children.push(entry.path());
        }
        children.sort();
        for child in children {
            let Some(name) = child.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let child_rel = format!("{rel_path}/{name}");
            collect_stat_entries(&child, &child_rel, next_id, out, map)?;
        }
    } else if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path)
            .map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Io,
                    ErrorKind::Io,
                    format!("host export: readlink {}: {e}", path.display()),
                )
            })?
            .to_string_lossy()
            .into_owned();
        out.push(TransferEntry {
            id,
            relative_path: rel_path.to_owned(),
            kind: TransferEntryKind::Symlink { target },
            size_bytes: 0,
            mode: 0o777,
            mtime_secs,
        });
    }
    Ok(())
}

/// Intercepts a host file clipboard offer and exports a lazy HostRangeReader to one TransferSession.
pub fn export_host_file_offer_to_session(
    session: &TransferSession,
    mime: &str,
    payload: &[u8],
    xdg_portal: Option<&dyn XdgPortalTransport>,
) -> ToolkitResult<(Arc<LazyHostRangeReader>, TransferHandle)> {
    session.check_allowed(ShareChannel::Files, TransferDirection::HostToGuest)?;
    let paths = resolve_host_file_offer(mime, payload, xdg_portal)?;
    let epoch = session.next_epoch();
    let (reader, handle) = LazyHostRangeReader::from_host_paths(epoch, Some(session.clone()), &paths)?;
    session.forward_host_files(reader.clone())?;
    Ok((reader, handle))
}
