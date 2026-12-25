//! Module: hextk_transfer.portal
//! Purpose: Lazy Peer -> Host TransferPortal combining FUSE3, XDG FileTransfer, and SharingPolicy.
//! Created: 2026-12-25
//! Architecture: Materializes only TransferManifest metadata on Ctrl+C (< 2 ms), advertises
//! text/uri-list + gnome-copied-files + XDG FileTransfer simultaneously, and revokes immediately.

#![deny(unsafe_code)]

use crate::fuse_fs::{FusePortalConfig, FuseVirtualFs};
use crate::manifest::{
    default_session_mount_root, encode_gnome_copied_files, encode_uri_list,
};
use crate::mime::{MIME_GNOME_COPIED_FILES, MIME_TEXT_URI_LIST, MIME_XDG_FILE_TRANSFER};
use crate::peer::{OfferEpoch, RemoteStreamSource, TransferManifest};
use crate::policy::{ShareChannel, TransferDirection};
use crate::security::{SandboxQuotas, sanitize_and_validate_manifest};
use crate::session::{PolicyChangeEvent, TransferSession};
use crate::xdg_file_transfer::{XdgPortalTransport, XdgTransferKey, XdgTransferOptions};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Multi-format clipboard/DnD advertisement produced on remote Ctrl+C with zero disk staging.
#[derive(Clone, Debug)]
pub struct PortalFileOffer {
    pub epoch: OfferEpoch,
    pub mount_root: PathBuf,
    pub host_paths: Vec<PathBuf>,
    pub uri_list: Vec<u8>,
    pub gnome_copied_files: Vec<u8>,
    pub xdg_portal_key: XdgTransferKey,
    pub file_count: u64,
    pub total_bytes: u64,
}

impl PortalFileOffer {
    pub fn advertised_mimes() -> Vec<String> {
        vec![
            MIME_TEXT_URI_LIST.to_owned(),
            MIME_GNOME_COPIED_FILES.to_owned(),
            MIME_XDG_FILE_TRANSFER.to_owned(),
        ]
    }

    pub fn payload_for_mime(&self, mime: &str) -> Option<Vec<u8>> {
        match mime {
            MIME_TEXT_URI_LIST => Some(self.uri_list.clone()),
            MIME_GNOME_COPIED_FILES => Some(self.gnome_copied_files.clone()),
            MIME_XDG_FILE_TRANSFER => Some(self.xdg_portal_key.as_mime_bytes()),
            _ => None,
        }
    }
}

struct PortalInner {
    session: TransferSession,
    mount_root: PathBuf,
    fs: Arc<FuseVirtualFs>,
    xdg_portal: Arc<dyn XdgPortalTransport>,
    active_key: Mutex<Option<(OfferEpoch, XdgTransferKey)>>,
    policy_sub_id: Mutex<Option<u64>>,
}

/// Metadata-first Peer -> Host file portal binding one TransferSession to FUSE3 + XDG FileTransfer.
#[derive(Clone)]
pub struct TransferPortal(Arc<PortalInner>);

impl TransferPortal {
    pub fn new(
        session: TransferSession,
        xdg_portal: Arc<dyn XdgPortalTransport>,
        config: FusePortalConfig,
    ) -> Self {
        let mount_root = default_session_mount_root(session.name());
        Self::with_mount_root(session, mount_root, xdg_portal, config)
    }

    pub fn with_mount_root(
        session: TransferSession,
        mount_root: PathBuf,
        xdg_portal: Arc<dyn XdgPortalTransport>,
        config: FusePortalConfig,
    ) -> Self {
        let portal = Self(Arc::new(PortalInner {
            session: session.clone(),
            mount_root,
            fs: Arc::new(FuseVirtualFs::new(config)),
            xdg_portal,
            active_key: Mutex::new(None),
            policy_sub_id: Mutex::new(None),
        }));
        let weak = Arc::downgrade(&portal.0);
        let sub_id = session.subscribe_policy(move |ev: PolicyChangeEvent| {
            if ev.revocation.files_guest_to_host
                && let Some(inner) = weak.upgrade()
            {
                TransferPortal(inner).revoke_active();
            }
        });
        if let Ok(mut guard) = portal.0.policy_sub_id.lock() {
            *guard = Some(sub_id);
        }
        portal
    }

    pub fn session(&self) -> &TransferSession {
        &self.0.session
    }

    pub fn mount_root(&self) -> &Path {
        &self.0.mount_root
    }

    pub fn fuse_fs(&self) -> &Arc<FuseVirtualFs> {
        &self.0.fs
    }

    pub fn active_portal_key(&self) -> Option<XdgTransferKey> {
        self.0
            .active_key
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(_, k)| k.clone()))
    }

    /// Advertises a peer TransferManifest with zero disk staging and zero payload I/O.
    pub fn advertise_peer_manifest(
        &self,
        manifest: &TransferManifest,
        source: Arc<dyn RemoteStreamSource>,
    ) -> ToolkitResult<PortalFileOffer> {
        self.0
            .session
            .check_allowed(ShareChannel::Files, TransferDirection::GuestToHost)?;
        if manifest.is_empty() {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::InvalidArgument,
                "transfer portal: empty manifest",
            ));
        }

        let (tree_val, _report) =
            sanitize_and_validate_manifest(manifest, &SandboxQuotas::default())?;
        let tree = Arc::new(tree_val);
        let host_paths = tree.top_level_host_paths(&self.0.mount_root);
        let uri_list = encode_uri_list(&host_paths);
        let gnome_copied_files = encode_gnome_copied_files(&host_paths);

        let key = self.0.xdg_portal.start_transfer(XdgTransferOptions::default())?;
        if let Err(err) = self.0.xdg_portal.add_files(&key, &host_paths) {
            let _ = self.0.xdg_portal.stop_transfer(&key);
            return Err(err);
        }

        let epoch = self.0.fs.publish_epoch(tree.clone(), source);
        let prev_key = {
            let mut guard = self.0.active_key.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace((epoch, key.clone()))
        };
        if let Some((_, old_key)) = prev_key {
            let _ = self.0.xdg_portal.stop_transfer(&old_key);
        }

        Ok(PortalFileOffer {
            epoch,
            mount_root: self.0.mount_root.clone(),
            host_paths,
            uri_list,
            gnome_copied_files,
            xdg_portal_key: key,
            file_count: tree.file_count(),
            total_bytes: tree.total_bytes(),
        })
    }

    /// Advertises directly from the TransferSession peer's RemoteStreamSource for a given epoch.
    pub fn advertise_from_session_peer(&self, epoch: OfferEpoch) -> ToolkitResult<PortalFileOffer> {
        self.0
            .session
            .check_allowed(ShareChannel::Files, TransferDirection::GuestToHost)?;
        let source = self.0.session.peer().remote_stream_source().ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Unavailable,
                "transfer portal: peer provides no RemoteStreamSource",
            )
        })?;
        let manifest = source.manifest(epoch)?;
        self.advertise_peer_manifest(&manifest, source)
    }

    /// Immediately revokes the active FUSE3 epoch and stops the active XDG FileTransfer offer.
    pub fn revoke_active(&self) {
        self.0.fs.revoke_all();
        let old = {
            let mut guard = self.0.active_key.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some((_, key)) = old {
            let _ = self.0.xdg_portal.stop_transfer(&key);
        }
    }
}

impl Drop for PortalInner {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.policy_sub_id.lock()
            && let Some(sub_id) = guard.take()
        {
            self.session.unsubscribe_policy(sub_id);
        }
        self.fs.revoke_all();
        if let Ok(mut guard) = self.active_key.lock()
            && let Some((_, key)) = guard.take()
        {
            let _ = self.xdg_portal.stop_transfer(&key);
        }
    }
}
