//! Module: hextk_transfer.manifest
//! Purpose: RAM-indexed directory tree, strict path sanitizer, and URI-list encoders for TransferManifest.
//! Created: 2026-12-25
//! Architecture: Materializes TransferManifest metadata into an immutable O(1)-lookup inode tree
//! in RAM with zero disk I/O so FUSE3 getattr/readdir/statfs never touch the peer transport.

#![deny(unsafe_code)]

use crate::peer::{OfferEpoch, TransferEntry, TransferEntryId, TransferEntryKind, TransferManifest};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const ROOT_INODE: u64 = 1;
const DEFAULT_DIR_MODE: u32 = 0o555;
const DEFAULT_FILE_MODE: u32 = 0o444;
const DEFAULT_SYMLINK_MODE: u32 = 0o777;

fn bad_manifest(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, msg)
}

/// One node in the RAM-backed virtual directory tree exposed over FUSE3.
#[derive(Clone, Debug)]
pub struct ManifestNode {
    pub inode: u64,
    pub parent: u64,
    pub name: String,
    pub relative_path: String,
    pub entry_id: Option<TransferEntryId>,
    pub kind: TransferEntryKind,
    pub size_bytes: u64,
    pub mode: u32,
    pub mtime_secs: i64,
    pub children: Vec<u64>,
}

/// Immutable RAM-indexed inode tree constructed from one TransferManifest with zero disk I/O.
#[derive(Debug)]
pub struct ManifestTree {
    epoch: OfferEpoch,
    nodes: Vec<ManifestNode>,
    child_lookup: HashMap<(u64, String), u64>,
    top_level_paths: Vec<String>,
    total_bytes: u64,
    file_count: u64,
}

impl ManifestTree {
    /// Builds a sanitized RAM inode tree from a peer TransferManifest.
    pub fn from_manifest(manifest: &TransferManifest) -> ToolkitResult<Self> {
        let mut nodes = Vec::with_capacity(manifest.entries.len().saturating_add(16));
        nodes.push(ManifestNode {
            inode: ROOT_INODE,
            parent: ROOT_INODE,
            name: String::new(),
            relative_path: String::new(),
            entry_id: None,
            kind: TransferEntryKind::Directory,
            size_bytes: 0,
            mode: DEFAULT_DIR_MODE,
            mtime_secs: 0,
            children: Vec::new(),
        });

        let mut child_lookup: HashMap<(u64, String), u64> =
            HashMap::with_capacity(manifest.entries.len().saturating_mul(2));
        let mut top_level_paths: Vec<String> = Vec::new();
        let mut total_bytes = 0u64;
        let mut file_count = 0u64;

        for entry in &manifest.entries {
            let segments = sanitize_relative_path(&entry.relative_path)?;
            if let TransferEntryKind::Symlink { target } = &entry.kind {
                validate_symlink_target(target)?;
            }

            let mut parent_ino = ROOT_INODE;
            let mut prefix = String::new();
            for (idx, seg) in segments.iter().enumerate() {
                let is_leaf = idx + 1 == segments.len();
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(seg);

                if let Some(&existing_ino) = child_lookup.get(&(parent_ino, (*seg).to_owned())) {
                    if is_leaf {
                        let existing = &mut nodes[(existing_ino - 1) as usize];
                        if !matches!(existing.kind, TransferEntryKind::Directory)
                            || !matches!(entry.kind, TransferEntryKind::Directory)
                        {
                            return Err(bad_manifest("manifest: duplicate entry path"));
                        }
                        existing.entry_id = Some(entry.id);
                        existing.mode = sanitize_mode(entry.mode, &entry.kind);
                        existing.mtime_secs = entry.mtime_secs;
                    }
                    parent_ino = existing_ino;
                    continue;
                }

                let new_ino = (nodes.len() as u64) + 1;
                let node = if is_leaf {
                    if matches!(entry.kind, TransferEntryKind::RegularFile) {
                        total_bytes = total_bytes.saturating_add(entry.size_bytes);
                        file_count = file_count.saturating_add(1);
                    }
                    ManifestNode {
                        inode: new_ino,
                        parent: parent_ino,
                        name: (*seg).to_owned(),
                        relative_path: prefix.clone(),
                        entry_id: Some(entry.id),
                        kind: entry.kind.clone(),
                        size_bytes: entry.size_bytes,
                        mode: sanitize_mode(entry.mode, &entry.kind),
                        mtime_secs: entry.mtime_secs,
                        children: Vec::new(),
                    }
                } else {
                    ManifestNode {
                        inode: new_ino,
                        parent: parent_ino,
                        name: (*seg).to_owned(),
                        relative_path: prefix.clone(),
                        entry_id: None,
                        kind: TransferEntryKind::Directory,
                        size_bytes: 0,
                        mode: DEFAULT_DIR_MODE,
                        mtime_secs: entry.mtime_secs,
                        children: Vec::new(),
                    }
                };

                nodes.push(node);
                nodes[(parent_ino - 1) as usize].children.push(new_ino);
                child_lookup.insert((parent_ino, (*seg).to_owned()), new_ino);
                if parent_ino == ROOT_INODE {
                    top_level_paths.push(prefix.clone());
                }
                parent_ino = new_ino;
            }
        }

        Ok(Self {
            epoch: manifest.epoch,
            nodes,
            child_lookup,
            top_level_paths,
            total_bytes,
            file_count,
        })
    }

    pub const fn epoch(&self) -> OfferEpoch {
        self.epoch
    }

    pub const fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub const fn file_count(&self) -> u64 {
        self.file_count
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn top_level_paths(&self) -> &[String] {
        &self.top_level_paths
    }

    pub fn node(&self, inode: u64) -> Option<&ManifestNode> {
        let idx = usize::try_from(inode.checked_sub(1)?).ok()?;
        self.nodes.get(idx)
    }

    pub fn lookup(&self, parent: u64, name: &str) -> Option<&ManifestNode> {
        if name == "." {
            return self.node(parent);
        }
        if name == ".." {
            return self.node(parent).and_then(|n| self.node(n.parent));
        }
        let &ino = self.child_lookup.get(&(parent, name.to_owned()))?;
        self.node(ino)
    }

    pub fn children(&self, parent: u64) -> Option<Vec<&ManifestNode>> {
        let dir = self.node(parent)?;
        if !matches!(dir.kind, TransferEntryKind::Directory) {
            return None;
        }
        let mut out = Vec::with_capacity(dir.children.len());
        for &child_ino in &dir.children {
            if let Some(child) = self.node(child_ino) {
                out.push(child);
            }
        }
        Some(out)
    }

    /// Resolves host-visible paths for top-level entries under mount_root.
    pub fn top_level_host_paths(&self, mount_root: &Path) -> Vec<PathBuf> {
        self.top_level_paths
            .iter()
            .map(|rel| mount_root.join(rel))
            .collect()
    }
}

/// Validates and splits a manifest relative path, rejecting escapes, NULs, and absolute paths.
pub fn sanitize_relative_path(raw: &str) -> ToolkitResult<Vec<&str>> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains('\0')
        || raw.contains('\\')
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(bad_manifest("manifest: invalid or unsafe entry path"));
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(bad_manifest("manifest: path traversal or empty segment rejected"));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(bad_manifest("manifest: empty entry path"));
    }
    Ok(parts)
}

/// Rejects absolute or parent-escaping symlink targets from untrusted remote peers.
pub fn validate_symlink_target(target: &str) -> ToolkitResult<()> {
    if target.is_empty()
        || target.starts_with('/')
        || target.contains('\0')
        || target.split('/').any(|s| s == "..")
    {
        return Err(bad_manifest("manifest: unsafe symlink target rejected"));
    }
    Ok(())
}

fn sanitize_mode(raw: u32, kind: &TransferEntryKind) -> u32 {
    let perms = raw & 0o555;
    match kind {
        TransferEntryKind::Directory => {
            if perms == 0 {
                DEFAULT_DIR_MODE
            } else {
                perms | 0o500
            }
        }
        TransferEntryKind::RegularFile => {
            if perms == 0 {
                DEFAULT_FILE_MODE
            } else {
                perms | 0o400
            }
        }
        TransferEntryKind::Symlink { .. } => DEFAULT_SYMLINK_MODE,
    }
}

/// Percent-encodes an absolute POSIX path into a canonical RFC 3986 file:// URI.
pub fn encode_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(7 + raw.len() + 16);
    out.push_str("file://");
    for byte in raw.as_bytes() {
        let safe = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(*byte as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// Formats paths as canonical CRLF-delimited text/uri-list bytes.
pub fn encode_uri_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = String::with_capacity(paths.len() * 64);
    for p in paths {
        out.push_str(&encode_file_uri(p));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

/// Formats paths as canonical x-special/gnome-copied-files copy payload.
pub fn encode_gnome_copied_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = String::with_capacity(5 + paths.len() * 64);
    out.push_str("copy");
    for p in paths {
        out.push('\n');
        out.push_str(&encode_file_uri(p));
    }
    out.into_bytes()
}

/// Computes the per-user session FUSE3 mount root: /run/user/$UID/hextk-xfer/<session>/.
pub fn default_session_mount_root(session_name: &str) -> PathBuf {
    let sanitized: String = session_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir_name = if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "session".to_owned()
    } else {
        sanitized
    };
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/user/1000"));
    runtime_dir.join("hextk-xfer").join(dir_name)
}

/// Helper building a synthetic TransferEntry for tests and adapters.
pub fn regular_file_entry(id: u64, relative_path: impl Into<String>, size_bytes: u64) -> TransferEntry {
    TransferEntry {
        id: TransferEntryId(id),
        relative_path: relative_path.into(),
        kind: TransferEntryKind::RegularFile,
        size_bytes,
        mode: 0o444,
        mtime_secs: 0,
    }
}
