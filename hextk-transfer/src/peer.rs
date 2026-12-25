//! Module: hextk_transfer.peer
//! Purpose: Hypervisor- and transport-agnostic peer, lazy stream, and file manifest contracts.
//! Created: 2026-12-25
//! Architecture: Decouples hextk-transfer brokers and file portals from any specific VM monitor,
//! container sandbox, or wire protocol via pure safe Rust traits returning ToolkitResult.

#![deny(unsafe_code)]

use crate::policy::{PolicyRevocation, SharingPolicy};
use hex_toolkit::ToolkitResult;
use std::io::Read;
use std::sync::Arc;

/// Stable identifier assigned to one registered TransferSession inside a SessionHub.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct SessionId(pub u64);

/// Monotonic offer generation used for self-echo suppression and stale-transfer revocation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct OfferEpoch(pub u64);

/// Identifier for one file or directory entry inside a TransferManifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct TransferEntryId(pub u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransferEntryKind {
    RegularFile,
    Directory,
    Symlink { target: String },
}

/// Metadata-only descriptor for one offered file, directory, or symlink.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferEntry {
    pub id: TransferEntryId,
    pub relative_path: String,
    pub kind: TransferEntryKind,
    pub size_bytes: u64,
    pub mode: u32,
    pub mtime_secs: i64,
}

/// Metadata-only directory and file listing exchanged on copy with zero payload staging.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferManifest {
    pub epoch: OfferEpoch,
    pub entries: Vec<TransferEntry>,
    pub total_bytes: u64,
}

impl TransferManifest {
    pub fn new(epoch: OfferEpoch, entries: Vec<TransferEntry>) -> Self {
        let total_bytes = entries
            .iter()
            .filter(|e| matches!(e.kind, TransferEntryKind::RegularFile))
            .fold(0u64, |acc, e| acc.saturating_add(e.size_bytes));
        Self {
            epoch,
            entries,
            total_bytes,
        }
    }

    pub fn entry(&self, id: TransferEntryId) -> Option<&TransferEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn find_by_path(&self, relative_path: &str) -> Option<&TransferEntry> {
        self.entries.iter().find(|e| e.relative_path == relative_path)
    }

    pub fn file_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, TransferEntryKind::RegularFile))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Canonical MIME offer with origin epoch and optional content digest for echo suppression.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClipboardOffer {
    pub epoch: OfferEpoch,
    pub mimes: Vec<String>,
    pub content_digest: Option<[u8; 32]>,
}

impl ClipboardOffer {
    pub fn new(epoch: OfferEpoch, mimes: Vec<String>) -> Self {
        Self {
            epoch,
            mimes,
            content_digest: None,
        }
    }

    pub fn with_digest(mut self, digest: [u8; 32]) -> Self {
        self.content_digest = Some(digest);
        self
    }
}

/// Drag-and-drop offer advertised across the host/peer boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DragOffer {
    pub epoch: OfferEpoch,
    pub mimes: Vec<String>,
    pub allowed_actions: u32,
    pub manifest: Option<TransferManifest>,
}

/// Lazy byte-range source implemented by a remote peer for Peer -> Host file streaming.
/// Callers pull byte ranges only when a host app actually reads a pasted or dropped file.
pub trait RemoteStreamSource: Send + Sync {
    fn manifest(&self, epoch: OfferEpoch) -> ToolkitResult<TransferManifest>;

    fn read_range(
        &self,
        epoch: OfferEpoch,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize>;

    fn revoke_epoch(&self, _epoch: OfferEpoch) {}
}

/// Lazy byte-range reader exposed by the host to a peer for Host -> Peer file streaming.
/// Copying large host files performs zero disk I/O until the peer invokes read_range.
pub trait HostRangeReader: Send + Sync {
    fn stat_manifest(&self) -> ToolkitResult<TransferManifest>;

    fn read_range(
        &self,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize>;

    fn cancel(&self) {}

    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Hypervisor- and transport-agnostic peer endpoint plugged into SessionHub and SelectionBroker.
/// Implementations may bridge a VM agent, container socket, remote desktop client, or test mock.
pub trait TransferPeer: Send + Sync {
    fn peer_name(&self) -> &str;

    fn advertise_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()>;

    fn clear_host_clipboard(&self) -> ToolkitResult<()>;

    fn open_peer_clipboard_stream(
        &self,
        epoch: OfferEpoch,
        mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>>;

    fn advertise_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()>;

    fn revoke_host_files(&self, epoch: OfferEpoch) -> ToolkitResult<()>;

    fn remote_stream_source(&self) -> Option<Arc<dyn RemoteStreamSource>> {
        None
    }

    fn notify_policy_changed(&self, _effective: SharingPolicy) {}

    fn abort_active_transfers(&self, _revocation: PolicyRevocation) {}
}
