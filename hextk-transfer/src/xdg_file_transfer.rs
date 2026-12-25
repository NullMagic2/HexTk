//! Module: hextk_transfer.xdg_file_transfer
//! Purpose: Agnostic org.freedesktop.portal.FileTransfer offer registration and revocation bridge.
//! Created: 2026-12-25
//! Architecture: Models StartTransfer / AddFiles / RetrieveFiles / StopTransfer for sandboxed
//! Flatpak and Chromium consumers behind a pure safe Rust trait with an in-memory reference portal.

#![deny(unsafe_code)]

use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const XDG_PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Documents";
pub const XDG_PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/documents";
pub const XDG_FILE_TRANSFER_INTERFACE: &str = "org.freedesktop.portal.FileTransfer";

/// Options passed to org.freedesktop.portal.FileTransfer.StartTransfer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XdgTransferOptions {
    pub writable: bool,
    pub autostop: bool,
}

impl Default for XdgTransferOptions {
    fn default() -> Self {
        Self {
            writable: false,
            autostop: true,
        }
    }
}

/// Active org.freedesktop.portal.FileTransfer key issued for one clipboard/DnD epoch.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct XdgTransferKey(pub String);

impl XdgTransferKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_mime_bytes(&self) -> Vec<u8> {
        self.0.as_bytes().to_vec()
    }
}

/// Transport contract for org.freedesktop.portal.FileTransfer (session D-Bus or in-memory test).
pub trait XdgPortalTransport: Send + Sync {
    fn start_transfer(&self, options: XdgTransferOptions) -> ToolkitResult<XdgTransferKey>;

    fn add_files(&self, key: &XdgTransferKey, paths: &[PathBuf]) -> ToolkitResult<()>;

    fn retrieve_files(&self, key: &XdgTransferKey) -> ToolkitResult<Vec<PathBuf>>;

    fn stop_transfer(&self, key: &XdgTransferKey) -> ToolkitResult<bool>;
}

struct PortalRecord {
    options: XdgTransferOptions,
    files: Vec<PathBuf>,
}

/// Deterministic in-memory org.freedesktop.portal.FileTransfer implementation for headless tests.
#[derive(Default)]
pub struct MemoryXdgFileTransferPortal {
    next_id: AtomicU64,
    active: Mutex<HashMap<String, PortalRecord>>,
    stop_count: AtomicU64,
}

impl MemoryXdgFileTransferPortal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_transfer_count(&self) -> usize {
        self.active.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn stop_count(&self) -> u64 {
        self.stop_count.load(Ordering::Acquire)
    }

    pub fn is_active(&self, key: &XdgTransferKey) -> bool {
        self.active
            .lock()
            .map(|g| g.contains_key(key.as_str()))
            .unwrap_or(false)
    }

    pub fn options_for(&self, key: &XdgTransferKey) -> Option<XdgTransferOptions> {
        self.active
            .lock()
            .ok()
            .and_then(|g| g.get(key.as_str()).map(|r| r.options))
    }
}

impl XdgPortalTransport for MemoryXdgFileTransferPortal {
    fn start_transfer(&self, options: XdgTransferOptions) -> ToolkitResult<XdgTransferKey> {
        let id = self.next_id.fetch_add(1, Ordering::AcqRel) + 1;
        let key = format!("hextk-portal-xfer-{id}");
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            key.clone(),
            PortalRecord {
                options,
                files: Vec::new(),
            },
        );
        Ok(XdgTransferKey(key))
    }

    fn add_files(&self, key: &XdgTransferKey, paths: &[PathBuf]) -> ToolkitResult<()> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let record = guard.get_mut(key.as_str()).ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::NotFound,
                "xdg file transfer: unknown or stopped transfer key",
            )
        })?;
        record.files.extend(paths.iter().cloned());
        Ok(())
    }

    fn retrieve_files(&self, key: &XdgTransferKey) -> ToolkitResult<Vec<PathBuf>> {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let record = guard.get(key.as_str()).ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::NotFound,
                "xdg file transfer: unknown or revoked transfer key",
            )
        })?;
        Ok(record.files.clone())
    }

    fn stop_transfer(&self, key: &XdgTransferKey) -> ToolkitResult<bool> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let removed = guard.remove(key.as_str()).is_some();
        if removed {
            self.stop_count.fetch_add(1, Ordering::Relaxed);
        }
        Ok(removed)
    }
}

/// Discovers the current user's D-Bus session bus socket path from DBUS_SESSION_BUS_ADDRESS.
pub fn session_dbus_socket_path() -> Option<PathBuf> {
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
    for part in addr.split(';') {
        if let Some(rest) = part.strip_prefix("unix:path=") {
            let path = rest.split(',').next()?;
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
    }
    None
}
