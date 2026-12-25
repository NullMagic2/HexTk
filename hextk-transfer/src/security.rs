//! Module: hextk_transfer.security
//! Purpose: Untrusted-peer sandbox hardening, quotas, device-node/symlink defense, and FUSE flags.
//! Created: 2026-12-25
//! Architecture: Validates remote TransferManifests, symlink resolution chains, file mode bits,
//! FUSE3 mount options (nosuid,nodev,noexec,ro), and enforces strict FD/entry/RAM quotas.

#![deny(unsafe_code)]

use crate::manifest::{ManifestTree, sanitize_relative_path};
use crate::peer::{TransferEntry, TransferEntryKind, TransferManifest};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::path::PathBuf;

const S_IFMT: u32 = 0o170_000;
const S_IFIFO: u32 = 0o010_000;
const S_IFCHR: u32 = 0o020_000;
const S_IFBLK: u32 = 0o060_000;
const S_IFSOCK: u32 = 0o140_000;
const SPECIAL_EXEC_BITS: u32 = 0o7000;

/// Resource caps enforced on untrusted peer manifests, FUSE3 handles, and RAM ring buffers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SandboxQuotas {
    pub max_manifest_entries: usize,
    pub max_path_bytes: usize,
    pub max_path_depth: usize,
    pub max_symlink_target_bytes: usize,
    pub max_open_fds: usize,
    pub max_ring_buffer_bytes: usize,
    pub max_total_manifest_bytes: u64,
}

impl Default for SandboxQuotas {
    fn default() -> Self {
        Self {
            max_manifest_entries: 50_000,
            max_path_bytes: 4096,
            max_path_depth: 64,
            max_symlink_target_bytes: 1024,
            max_open_fds: 256,
            max_ring_buffer_bytes: 64 * 1024 * 1024,
            max_total_manifest_bytes: 1024 * 1024 * 1024 * 1024, // 1 TiB logical cap
        }
    }
}

/// Hardened Linux FUSE3 mount options enforced for untrusted peer virtual filesystems.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FuseMountOptions {
    pub read_only: bool,
    pub nosuid: bool,
    pub nodev: bool,
    pub noexec: bool,
    pub default_permissions: bool,
    pub allow_other: bool,
}

impl Default for FuseMountOptions {
    fn default() -> Self {
        Self::hardened()
    }
}

impl FuseMountOptions {
    pub const fn hardened() -> Self {
        Self {
            read_only: true,
            nosuid: true,
            nodev: true,
            noexec: true,
            default_permissions: true,
            allow_other: false,
        }
    }

    /// Validates that no security-critical FUSE3 mount flag has been weakened.
    pub fn validate_hardened(&self) -> ToolkitResult<()> {
        if !self.read_only || !self.nosuid || !self.nodev || !self.noexec || self.allow_other {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::PermissionDenied,
                "security: FUSE3 mount must enforce ro,nosuid,nodev,noexec without allow_other",
            ));
        }
        Ok(())
    }

    /// Formats fusermount3 option arguments after confirming hardened invariants.
    pub fn to_mount_args(&self) -> ToolkitResult<Vec<String>> {
        self.validate_hardened()?;
        let mut opts = vec!["ro", "nosuid", "nodev", "noexec"];
        if self.default_permissions {
            opts.push("default_permissions");
        }
        Ok(vec!["-o".to_owned(), opts.join(",")])
    }
}

/// Summary produced by sanitize_and_validate_manifest for diagnostics and auditing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SanitizationReport {
    pub entry_count: usize,
    pub file_count: u64,
    pub total_bytes: u64,
    pub max_depth_observed: usize,
}

fn reject(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, msg)
}

fn overflow(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::Overflow, msg)
}

/// Rejects device nodes (char/block/FIFO/socket) and setuid/setgid/sticky bits from untrusted peers.
pub fn validate_entry_mode(mode: u32, _kind: &TransferEntryKind) -> ToolkitResult<()> {
    let ftype = mode & S_IFMT;
    if matches!(ftype, S_IFIFO | S_IFCHR | S_IFBLK | S_IFSOCK) {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::PermissionDenied,
            "security: special device/FIFO/socket node rejected",
        ));
    }
    if (mode & SPECIAL_EXEC_BITS) != 0 {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::PermissionDenied,
            "security: setuid/setgid/sticky mode bits rejected",
        ));
    }
    Ok(())
}

/// Resolves a symlink target relative to entry_rel_path and proves it cannot escape the transfer root.
pub fn validate_symlink_within_root(
    entry_rel_path: &str,
    target: &str,
    quotas: &SandboxQuotas,
) -> ToolkitResult<PathBuf> {
    if target.is_empty()
        || target.len() > quotas.max_symlink_target_bytes
        || target.starts_with('/')
        || target.starts_with('\\')
        || target.contains('\0')
        || target.contains('\\')
        || target.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(reject("security: invalid or absolute symlink target"));
    }
    let mut stack: Vec<&str> = sanitize_relative_path(entry_rel_path)?;
    // Pop the symlink's own filename so resolution starts from its parent directory.
    stack.pop();

    for comp in target.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            if stack.pop().is_none() {
                return Err(ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::PermissionDenied,
                    "security: symlink target escapes transfer root",
                ));
            }
        } else {
            if stack.len() >= quotas.max_path_depth {
                return Err(overflow("security: symlink resolution exceeds max path depth"));
            }
            stack.push(comp);
        }
    }
    if stack.is_empty() {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::PermissionDenied,
            "security: symlink target resolves outside or to root",
        ));
    }
    let mut resolved = PathBuf::new();
    for seg in stack {
        resolved.push(seg);
    }
    Ok(resolved)
}

/// Validates a single TransferEntry against all sandbox quotas and path/mode/symlink rules.
pub fn validate_manifest_entry(entry: &TransferEntry, quotas: &SandboxQuotas) -> ToolkitResult<usize> {
    if entry.relative_path.len() > quotas.max_path_bytes {
        return Err(overflow("security: manifest path exceeds max_path_bytes"));
    }
    let segs = sanitize_relative_path(&entry.relative_path)?;
    if segs.len() > quotas.max_path_depth {
        return Err(overflow("security: manifest path exceeds max_path_depth"));
    }
    validate_entry_mode(entry.mode, &entry.kind)?;
    if let TransferEntryKind::Symlink { target } = &entry.kind {
        validate_symlink_within_root(&entry.relative_path, target, quotas)?;
    }
    Ok(segs.len())
}

/// Full untrusted-peer manifest audit + RAM ManifestTree construction under strict SandboxQuotas.
pub fn sanitize_and_validate_manifest(
    manifest: &TransferManifest,
    quotas: &SandboxQuotas,
) -> ToolkitResult<(ManifestTree, SanitizationReport)> {
    if manifest.entries.is_empty() {
        return Err(reject("security: empty transfer manifest"));
    }
    if manifest.entries.len() > quotas.max_manifest_entries {
        return Err(overflow("security: manifest entry count exceeds sandbox quota"));
    }
    let mut max_depth = 0usize;
    let mut running_bytes = 0u64;
    for entry in &manifest.entries {
        let depth = validate_manifest_entry(entry, quotas)?;
        max_depth = max_depth.max(depth);
        if matches!(entry.kind, TransferEntryKind::RegularFile) {
            running_bytes = running_bytes
                .checked_add(entry.size_bytes)
                .ok_or_else(|| overflow("security: manifest total bytes overflow"))?;
            if running_bytes > quotas.max_total_manifest_bytes {
                return Err(overflow("security: manifest total bytes exceeds sandbox quota"));
            }
        }
    }
    let tree = ManifestTree::from_manifest(manifest)?;
    let report = SanitizationReport {
        entry_count: manifest.entries.len(),
        file_count: tree.file_count(),
        total_bytes: tree.total_bytes(),
        max_depth_observed: max_depth,
    };
    Ok((tree, report))
}
