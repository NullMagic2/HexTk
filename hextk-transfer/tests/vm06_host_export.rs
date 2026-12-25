//! Integration test: VM06 Symmetric Host -> Peer Lazy Range Streamer & Native Transfer Progress.

#![deny(unsafe_code)]

use hex_toolkit::{ErrorKind, ToolkitResult};
use hextk_transfer::{
    ClipboardOffer, GnomeCopyAction, HostRangeReader, MIME_GNOME_COPIED_FILES, MIME_TEXT_URI_LIST,
    MIME_XDG_FILE_TRANSFER, MemorySelectionBackend, MemoryXdgFileTransferPortal, OfferEpoch,
    SelectionBroker, ShareDirection, SharingPolicy, TransferPeer, TransferProgress, TransferState,
    XdgPortalTransport, XdgTransferOptions, encode_gnome_copied_files, encode_uri_list,
    parse_file_uri, parse_gnome_copied_files,
};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct TempCleanup(PathBuf);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = fs::remove_file(&self.0);
        }
    }
}

struct HostExportPeer {
    name: String,
    received_readers: Mutex<Vec<Arc<dyn HostRangeReader>>>,
    revoked_epochs: Mutex<Vec<OfferEpoch>>,
}

impl HostExportPeer {
    fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            received_readers: Mutex::new(Vec::new()),
            revoked_epochs: Mutex::new(Vec::new()),
        })
    }

    fn reader_count(&self) -> usize {
        self.received_readers.lock().unwrap().len()
    }

    fn revoked_epochs(&self) -> Vec<OfferEpoch> {
        self.revoked_epochs.lock().unwrap().clone()
    }
}

impl TransferPeer for HostExportPeer {
    fn peer_name(&self) -> &str {
        &self.name
    }

    fn advertise_host_clipboard(&self, _offer: ClipboardOffer) -> ToolkitResult<()> {
        Ok(())
    }

    fn clear_host_clipboard(&self) -> ToolkitResult<()> {
        Ok(())
    }

    fn open_peer_clipboard_stream(
        &self,
        _epoch: OfferEpoch,
        _mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>> {
        Ok(Box::new(Cursor::new(Vec::new())))
    }

    fn advertise_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        self.received_readers.lock().unwrap().push(reader);
        Ok(())
    }

    fn revoke_host_files(&self, epoch: OfferEpoch) -> ToolkitResult<()> {
        self.revoked_epochs.lock().unwrap().push(epoch);
        Ok(())
    }
}

#[test]
fn twenty_gb_sparse_host_file_zero_bytes_read_on_copy_lazy_pull_with_progress_eta_and_revoke() {
    let sparse_path = std::env::temp_dir().join(format!(
        "hextk_vm06_20gb_{}.bin",
        std::process::id()
    ));
    let _cleanup = TempCleanup(sparse_path.clone());

    let twenty_gib: u64 = 20 * 1024 * 1024 * 1024;
    let ten_gib: u64 = 10 * 1024 * 1024 * 1024;
    {
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&sparse_path)
            .expect("create sparse file");
        f.write_all(b"HEXTK-START-MARKER").expect("write head");
        f.seek(SeekFrom::Start(ten_gib)).expect("seek 10 GiB");
        f.write_all(b"HEXTK-MID-10GIB-MARKER").expect("write mid");
        f.set_len(twenty_gib).expect("set 20 GiB logical size");
    }

    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend);

    let dev_peer = HostExportPeer::new("dev");
    let g2h_peer = HostExportPeer::new("guest-only");
    let dev = broker.create_session("dev", dev_peer.clone(), SharingPolicy::bidirectional());
    let mut g2h_policy = SharingPolicy::bidirectional();
    g2h_policy.files = ShareDirection::GuestToHost;
    let _g2h = broker.create_session("guest-only", g2h_peer.clone(), g2h_policy);

    let uri_payload = encode_uri_list(std::slice::from_ref(&sparse_path));
    let exported = broker
        .dispatch_host_file_offer(MIME_TEXT_URI_LIST, &uri_payload, None)
        .expect("dispatch host uri-list");

    // Only dev (allows HostToGuest files) receives the offer; guest-only gets 0 offers.
    assert_eq!(exported.len(), 1);
    assert_eq!(dev_peer.reader_count(), 1);
    assert_eq!(g2h_peer.reader_count(), 0);

    let (sess_id, reader, handle) = &exported[0];
    assert_eq!(*sess_id, dev.id());

    // Ctrl+C a 20 GB file -> 0 bytes read from disk and 0 open file descriptors!
    assert_eq!(reader.bytes_read_from_disk(), 0);
    assert_eq!(reader.disk_read_calls(), 0);
    assert_eq!(reader.open_fd_count(), 0);

    let manifest = reader.stat_manifest().expect("stat manifest");
    assert_eq!(manifest.file_count(), 1);
    assert_eq!(manifest.total_bytes, twenty_gib);
    assert_eq!(reader.bytes_read_from_disk(), 0);
    assert_eq!(reader.open_fd_count(), 0);

    // Track reactive progress snapshots via TransferHandle subscriber & Observable.
    let snapshots = Arc::new(Mutex::new(Vec::<TransferProgress>::new()));
    let snap_cb = snapshots.clone();
    handle.subscribe(move |p| snap_cb.lock().unwrap().push(p));
    let obs = handle.observable();
    assert_eq!(obs.get().state, TransferState::Pending);

    // Peer pulls two lazy byte ranges (offset 0 and offset 10 GiB).
    let entry_id = manifest.entries[0].id;
    let mut buf0 = vec![0u8; 4096];
    let n0 = reader.read_range(entry_id, 0, &mut buf0).expect("read head");
    assert_eq!(n0, 4096);
    assert_eq!(&buf0[..18], b"HEXTK-START-MARKER");
    assert_eq!(reader.open_fd_count(), 1);

    let mut buf_mid = vec![0u8; 4096];
    let n1 = reader.read_range(entry_id, ten_gib, &mut buf_mid).expect("read 10 GiB");
    assert_eq!(n1, 4096);
    assert_eq!(&buf_mid[..22], b"HEXTK-MID-10GIB-MARKER");

    let prog = handle.progress();
    assert_eq!(prog.state, TransferState::Active);
    assert_eq!(prog.bytes_transferred, 8192);
    assert_eq!(prog.total_bytes, twenty_gib);
    assert!(prog.throughput_bytes_per_sec > 0.0);
    assert!(prog.eta_seconds.is_some());
    assert_eq!(obs.get().bytes_transferred, 8192);
    assert_eq!(snapshots.lock().unwrap().len(), 2);

    // Toggling session.set_files_enabled(false) aborts cleanly with PermissionDenied and 0 FDs.
    dev.set_files_enabled(false);
    assert!(reader.is_cancelled());
    assert_eq!(handle.progress().state, TransferState::Revoked);
    assert_eq!(reader.open_fd_count(), 0, "policy revoke must close all cached FDs");
    assert!(dev_peer.revoked_epochs().contains(&reader.epoch()));

    let err = reader.read_range(entry_id, 8192, &mut buf0).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    assert_eq!(reader.open_fd_count(), 0);
}

#[test]
fn gnome_copied_files_xdg_portal_offer_and_user_cancel_zero_leaked_fds() {
    let dir = std::env::temp_dir().join(format!("hextk_vm06_dir_{}", std::process::id()));
    let _cleanup = TempCleanup(dir.clone());
    fs::create_dir_all(&dir).expect("mkdir");

    let file1 = dir.join("my notes 🚀.txt");
    let file2 = dir.join("archive.bin");
    fs::write(&file1, b"hello from linux host!").expect("write file1");
    fs::write(&file2, vec![0xABu8; 16_384]).expect("write file2");

    // Verify gnome-copied-files round-trip including spaces + UTF-8 percent encoding.
    let gnome_payload = encode_gnome_copied_files(&[file1.clone(), file2.clone()]);
    let (action, parsed_paths) = parse_gnome_copied_files(&gnome_payload).expect("parse gnome");
    assert_eq!(action, GnomeCopyAction::Copy);
    assert_eq!(parsed_paths, vec![file1.clone(), file2.clone()]);

    // Verify XDG FileTransfer portal offer interception via SelectionBroker.
    let xdg_portal = Arc::new(MemoryXdgFileTransferPortal::new());
    let key = xdg_portal.start_transfer(XdgTransferOptions::default()).unwrap();
    xdg_portal.add_files(&key, std::slice::from_ref(&dir)).unwrap();

    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend);
    let peer = HostExportPeer::new("sandbox");
    let _sess = broker.create_session("sandbox", peer, SharingPolicy::host_to_guest_only());

    let exported = broker
        .dispatch_host_file_offer(
            MIME_XDG_FILE_TRANSFER,
            &key.as_mime_bytes(),
            Some(xdg_portal.as_ref()),
        )
        .expect("dispatch xdg portal offer");
    assert_eq!(exported.len(), 1);
    let (_, reader, handle) = &exported[0];

    let manifest = reader.stat_manifest().expect("stat dir manifest");
    assert_eq!(manifest.file_count(), 2);
    assert_eq!(reader.open_fd_count(), 0);

    // Stream file1 to EOF -> proactively closes FD and marks 1 file completed.
    let e1 = manifest
        .entries
        .iter()
        .find(|e| e.relative_path.ends_with("my notes 🚀.txt"))
        .unwrap()
        .id;
    let e2 = manifest
        .entries
        .iter()
        .find(|e| e.relative_path.ends_with("archive.bin"))
        .unwrap()
        .id;

    let mut b1 = vec![0u8; 64];
    let n1 = reader.read_range(e1, 0, &mut b1).expect("read file1");
    assert_eq!(&b1[..n1], b"hello from linux host!");
    assert_eq!(reader.open_fd_count(), 0, "completed file FD closed immediately");
    assert_eq!(handle.progress().files_completed, 1);

    // Partially read file2, then user cancels via TransferHandle::cancel().
    let mut b2 = vec![0u8; 1024];
    let n2 = reader.read_range(e2, 0, &mut b2).expect("partial read file2");
    assert_eq!(n2, 1024);
    assert_eq!(reader.open_fd_count(), 1);

    handle.cancel();
    assert_eq!(handle.progress().state, TransferState::Cancelled);
    assert_eq!(reader.open_fd_count(), 0, "cancel closes all FDs with 0 leaks");

    let err = reader.read_range(e2, 1024, &mut b2).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);

    // Also test direct gnome-copied-files dispatch through SelectionBroker.
    let gnome_res = broker
        .dispatch_host_file_offer(MIME_GNOME_COPIED_FILES, &gnome_payload, None)
        .expect("dispatch gnome offer");
    assert_eq!(gnome_res.len(), 1);
    assert_eq!(gnome_res[0].1.stat_manifest().unwrap().file_count(), 2);
}

#[test]
fn uri_parser_rejects_malformed_and_non_file_schemes() {
    assert_eq!(
        parse_file_uri("file://localhost/tmp/hello%20world.txt").unwrap(),
        PathBuf::from("/tmp/hello world.txt")
    );
    assert!(parse_file_uri("https://example.com/a.bin").is_err());
    assert!(parse_file_uri("file://relative/path").is_err());
    assert!(parse_file_uri("file:///tmp/bad%00nul").is_err());
    assert!(parse_file_uri("file:///tmp/trunc%2").is_err());
}
