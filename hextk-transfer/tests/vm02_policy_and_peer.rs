//! Module: hextk_transfer.tests.vm02_policy_and_peer
//! Purpose: Verify SharingPolicy global x session intersection matrix, retained Off->On toggles,
//! reactive Observable/subscriber notifications, and mock in-memory TransferPeer sessions.
//! Created: 2026-12-25
//! Architecture: Exercises all public VM02 contracts with zero unsafe code and zero hypervisor deps.

#![deny(unsafe_code)]

use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{
    ClipboardOffer, HostRangeReader, OfferEpoch, PolicyChangeEvent, PolicyRevocation,
    RemoteStreamSource, SessionHub, ShareChannel, ShareDirection, SharingPolicy, TransferDirection,
    TransferEntry, TransferEntryId, TransferEntryKind, TransferManifest, TransferPeer,
};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct InMemoryRemoteSource {
    manifest: TransferManifest,
    files: HashMap<TransferEntryId, Vec<u8>>,
    range_reads: AtomicUsize,
}

impl RemoteStreamSource for InMemoryRemoteSource {
    fn manifest(&self, epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        if self.manifest.epoch != epoch {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Stale,
                "mock: stale manifest epoch",
            ));
        }
        Ok(self.manifest.clone())
    }

    fn read_range(
        &self,
        epoch: OfferEpoch,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        if self.manifest.epoch != epoch {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Stale,
                "mock: stale read epoch",
            ));
        }
        let data = self.files.get(&entry).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Io, ErrorKind::NotFound, "mock: missing entry")
        })?;
        self.range_reads.fetch_add(1, Ordering::Relaxed);
        let start = usize::try_from(offset).unwrap_or(data.len()).min(data.len());
        let n = (data.len() - start).min(buf.len());
        buf[..n].copy_from_slice(&data[start..start + n]);
        Ok(n)
    }
}

struct InMemoryHostReader {
    manifest: TransferManifest,
    files: HashMap<TransferEntryId, Vec<u8>>,
    cancelled: AtomicBool,
}

impl HostRangeReader for InMemoryHostReader {
    fn stat_manifest(&self) -> ToolkitResult<TransferManifest> {
        Ok(self.manifest.clone())
    }

    fn read_range(
        &self,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        if self.is_cancelled() {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::PermissionDenied,
                "mock: reader cancelled",
            ));
        }
        let data = self.files.get(&entry).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Io, ErrorKind::NotFound, "mock: missing host file")
        })?;
        let start = usize::try_from(offset).unwrap_or(data.len()).min(data.len());
        let n = (data.len() - start).min(buf.len());
        buf[..n].copy_from_slice(&data[start..start + n]);
        Ok(n)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

struct MockTransferPeer {
    name: String,
    peer_clipboard: HashMap<String, Vec<u8>>,
    remote_source: Option<Arc<InMemoryRemoteSource>>,
    host_offers: Mutex<Vec<ClipboardOffer>>,
    host_file_offers: Mutex<Vec<Arc<dyn HostRangeReader>>>,
    cleared_count: AtomicUsize,
    revocations: Mutex<Vec<PolicyRevocation>>,
    observed_policies: Mutex<Vec<SharingPolicy>>,
}

impl MockTransferPeer {
    fn new(name: &str, remote_source: Option<Arc<InMemoryRemoteSource>>) -> Self {
        let mut peer_clipboard = HashMap::new();
        peer_clipboard.insert(
            "text/plain;charset=utf-8".to_owned(),
            format!("from-{name}").into_bytes(),
        );
        Self {
            name: name.to_owned(),
            peer_clipboard,
            remote_source,
            host_offers: Mutex::new(Vec::new()),
            host_file_offers: Mutex::new(Vec::new()),
            cleared_count: AtomicUsize::new(0),
            revocations: Mutex::new(Vec::new()),
            observed_policies: Mutex::new(Vec::new()),
        }
    }
}

impl TransferPeer for MockTransferPeer {
    fn peer_name(&self) -> &str {
        &self.name
    }

    fn advertise_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()> {
        self.host_offers.lock().unwrap().push(offer);
        Ok(())
    }

    fn clear_host_clipboard(&self) -> ToolkitResult<()> {
        self.cleared_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn open_peer_clipboard_stream(
        &self,
        _epoch: OfferEpoch,
        mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>> {
        let bytes = self.peer_clipboard.get(mime).cloned().ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Io, ErrorKind::NotFound, "mock: mime absent")
        })?;
        Ok(Box::new(Cursor::new(bytes)))
    }

    fn advertise_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        self.host_file_offers.lock().unwrap().push(reader);
        Ok(())
    }

    fn revoke_host_files(&self, _epoch: OfferEpoch) -> ToolkitResult<()> {
        Ok(())
    }

    fn remote_stream_source(&self) -> Option<Arc<dyn RemoteStreamSource>> {
        self.remote_source
            .clone()
            .map(|s| s as Arc<dyn RemoteStreamSource>)
    }

    fn notify_policy_changed(&self, effective: SharingPolicy) {
        self.observed_policies.lock().unwrap().push(effective);
    }

    fn abort_active_transfers(&self, revocation: PolicyRevocation) {
        self.revocations.lock().unwrap().push(revocation);
    }
}

#[test]
fn full_global_by_session_sharing_policy_intersection_matrix() {
    for &g_en in &[false, true] {
        for &s_en in &[false, true] {
            for &g_dir in &ShareDirection::ALL {
                for &s_dir in &ShareDirection::ALL {
                    let global = SharingPolicy {
                        enabled: g_en,
                        clipboard: g_dir,
                        files: g_dir,
                        drag_and_drop: g_dir,
                    };
                    let session = SharingPolicy {
                        enabled: s_en,
                        clipboard: s_dir,
                        files: s_dir,
                        drag_and_drop: s_dir,
                    };
                    let eff = global.intersect(session);
                    assert_eq!(eff, session.intersect(global), "intersect must be commutative");
                    assert_eq!(eff, eff.intersect(eff), "intersect must be idempotent");

                    if !g_en || !s_en {
                        assert!(!eff.enabled);
                        assert_eq!(eff.clipboard, ShareDirection::Disabled);
                        assert_eq!(eff.files, ShareDirection::Disabled);
                        assert_eq!(eff.drag_and_drop, ShareDirection::Disabled);
                    } else {
                        assert!(eff.enabled);
                        let expected_h2g =
                            g_dir.allows_host_to_guest() && s_dir.allows_host_to_guest();
                        let expected_g2h =
                            g_dir.allows_guest_to_host() && s_dir.allows_guest_to_host();
                        assert_eq!(
                            eff.allows(ShareChannel::Clipboard, TransferDirection::HostToGuest),
                            expected_h2g
                        );
                        assert_eq!(
                            eff.allows(ShareChannel::Clipboard, TransferDirection::GuestToHost),
                            expected_g2h
                        );
                        assert_eq!(
                            eff.allows(ShareChannel::Files, TransferDirection::HostToGuest),
                            expected_h2g
                        );
                        assert_eq!(
                            eff.allows(ShareChannel::DragAndDrop, TransferDirection::GuestToHost),
                            expected_g2h
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn per_session_and_global_toggles_retain_configured_directions_and_notify_subscribers() {
    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let peer = Arc::new(MockTransferPeer::new("sandbox-01", None));
    let initial = SharingPolicy::host_to_guest_only()
        .with_files(ShareDirection::Disabled)
        .with_drag_and_drop(ShareDirection::GuestToHost);
    let session = hub.create_session("sandbox-01", peer.clone(), initial);

    let events: Arc<Mutex<Vec<PolicyChangeEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_ref = events.clone();
    let sub_id = session.subscribe_policy(move |ev| {
        events_ref.lock().unwrap().push(ev);
    });
    let obs = session.effective_policy_observable();
    assert_eq!(obs.get(), initial);

    // Toggle clipboard Off -> On: retains HostToGuest (not overwritten with Bidirectional).
    session.set_clipboard_enabled(false);
    assert_eq!(session.effective_policy().clipboard, ShareDirection::Disabled);
    assert_eq!(peer.cleared_count.load(Ordering::Relaxed), 1);
    session.set_clipboard_enabled(true);
    assert_eq!(session.effective_policy().clipboard, ShareDirection::HostToGuest);

    // Toggle master session enabled Off -> On: restores exact directional policy.
    session.set_enabled(false);
    assert_eq!(session.effective_policy(), SharingPolicy::disabled());
    assert_eq!(obs.get(), SharingPolicy::disabled());
    session.set_enabled(true);
    assert_eq!(session.effective_policy(), initial);
    assert_eq!(obs.get(), initial);

    // Toggle global hub Off -> On: global Off always wins, global On restores session policy.
    hub.set_enabled(false);
    assert_eq!(session.effective_policy(), SharingPolicy::disabled());
    assert!(!hub.any_session_allows(ShareChannel::Clipboard, TransferDirection::HostToGuest));
    hub.set_enabled(true);
    assert_eq!(session.effective_policy(), initial);
    assert!(hub.any_session_allows(ShareChannel::Clipboard, TransferDirection::HostToGuest));

    assert!(session.unsubscribe_policy(sub_id));
    let recorded = events.lock().unwrap();
    assert_eq!(recorded.len(), 6);
    assert!(recorded[0].revocation.clipboard_host_to_guest);
    assert!(!recorded[1].revocation.any());
    assert!(recorded[2].revocation.clipboard_host_to_guest);
    assert!(recorded[2].revocation.drag_and_drop_guest_to_host);
}

#[test]
fn isolated_mock_transfer_peer_sessions_enforce_zero_leak_policy_and_lazy_ranges() {
    let epoch = OfferEpoch(1);
    let entry_id = TransferEntryId(7);
    let entry = TransferEntry {
        id: entry_id,
        relative_path: "docs/report.bin".to_owned(),
        kind: TransferEntryKind::RegularFile,
        size_bytes: 16,
        mode: 0o644,
        mtime_secs: 1_700_000_000,
    };
    let manifest = TransferManifest::new(epoch, vec![entry]);
    assert_eq!(manifest.file_count(), 1);
    assert_eq!(manifest.total_bytes, 16);
    assert!(manifest.find_by_path("docs/report.bin").is_some());

    let mut remote_files = HashMap::new();
    remote_files.insert(entry_id, b"0123456789ABCDEF".to_vec());
    let remote_source = Arc::new(InMemoryRemoteSource {
        manifest: manifest.clone(),
        files: remote_files,
        range_reads: AtomicUsize::new(0),
    });

    let dev_peer = Arc::new(MockTransferPeer::new("dev", Some(remote_source.clone())));
    let sandbox_peer = Arc::new(MockTransferPeer::new("sandbox", None));

    let hub = SessionHub::default();
    let dev = hub.create_session("dev", dev_peer.clone(), SharingPolicy::bidirectional());
    let sandbox = hub.create_session(
        "sandbox",
        sandbox_peer.clone(),
        SharingPolicy::host_to_guest_only().with_files(ShareDirection::Disabled),
    );
    assert_eq!(hub.session_count(), 2);

    // Dev session streams clipboard bidirectionally and pulls lazy byte range.
    let host_offer = ClipboardOffer::new(dev.next_epoch(), vec!["text/plain;charset=utf-8".into()]);
    dev.forward_host_clipboard(host_offer.clone()).expect("dev h2g clipboard");
    let mut stream = dev
        .open_peer_clipboard_stream(epoch, "text/plain;charset=utf-8")
        .expect("dev g2h clipboard");
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    assert_eq!(text, "from-dev");

    // Zero bytes read on manifest exchange; byte range pulled lazily on read_remote_range.
    let m = dev.remote_manifest(epoch).expect("dev remote manifest");
    assert_eq!(m.total_bytes, 16);
    assert_eq!(remote_source.range_reads.load(Ordering::Relaxed), 0);
    let mut slice = [0u8; 6];
    let n = dev
        .read_remote_range(epoch, entry_id, 10, &mut slice)
        .expect("dev range pull");
    assert_eq!(&slice[..n], b"ABCDEF");
    assert_eq!(remote_source.range_reads.load(Ordering::Relaxed), 1);

    // Host -> Peer lazy file reader works on dev, denied on sandbox.
    let mut host_files = HashMap::new();
    host_files.insert(entry_id, b"host-file-payload".to_vec());
    let host_reader: Arc<dyn HostRangeReader> = Arc::new(InMemoryHostReader {
        manifest,
        files: host_files,
        cancelled: AtomicBool::new(false),
    });
    dev.forward_host_files(host_reader.clone()).expect("dev h2g files");
    let err = sandbox
        .forward_host_files(host_reader)
        .expect_err("sandbox files must be denied");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);

    // Sandbox allows Host->Guest clipboard, denies Guest->Host clipboard.
    sandbox
        .forward_host_clipboard(host_offer.clone())
        .expect("sandbox h2g clipboard");
    let g2h_err = sandbox
        .open_peer_clipboard_stream(epoch, "text/plain;charset=utf-8")
        .err()
        .expect("sandbox g2h clipboard must be denied");
    assert_eq!(g2h_err.kind(), ErrorKind::PermissionDenied);

    // Pausing dev does NOT disturb sandbox; global Off gates both immediately.
    dev.set_enabled(false);
    assert_eq!(
        dev.forward_host_clipboard(host_offer.clone()).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    sandbox
        .forward_host_clipboard(host_offer.clone())
        .expect("sandbox unaffected by dev pause");

    hub.set_enabled(false);
    assert_eq!(
        sandbox.forward_host_clipboard(host_offer).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert!(hub.remove_session(dev.id()));
    assert_eq!(hub.session_count(), 1);
}
