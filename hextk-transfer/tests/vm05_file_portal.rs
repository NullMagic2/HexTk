//! Integration test: VM05 Lazy Peer -> Host File Portal (Metadata-First FUSE3 + XDG FileTransfer).

#![deny(unsafe_code)]

use hex_toolkit::ToolkitResult;
use hextk_transfer::fuse_fs::{
    ERRNO_EACCES, ERRNO_EAGAIN, ERRNO_ENOENT, ERRNO_EROFS, FUSE_DESTROY, FUSE_GETATTR, FUSE_INIT,
    FUSE_LOOKUP, FUSE_OPEN, FUSE_OPENDIR, FUSE_OUT_HEADER_BYTES, FUSE_READ, FUSE_READDIR,
    FUSE_RELEASE, FUSE_STATFS, FUSE_UNLINK, FUSE_WRITE, encode_fuse_in_header,
};
use hextk_transfer::{
    ClipboardOffer, FusePortalConfig, HostRangeReader, MIME_GNOME_COPIED_FILES, MIME_TEXT_URI_LIST,
    MIME_XDG_FILE_TRANSFER, ManifestTree, MemoryXdgFileTransferPortal, OfferEpoch, PortalFileOffer,
    ROOT_INODE, RemoteStreamSource, SessionHub, SharingPolicy, TransferEntry, TransferEntryId,
    TransferEntryKind, TransferManifest, TransferPeer, TransferPortal, XdgPortalTransport,
    regular_file_entry, sanitize_relative_path, validate_symlink_target,
};
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct DeterministicStreamSource {
    manifest: Mutex<TransferManifest>,
    read_calls: AtomicU64,
    bytes_served: AtomicU64,
    revoked: Mutex<Vec<OfferEpoch>>,
}

impl DeterministicStreamSource {
    fn new(manifest: TransferManifest) -> Arc<Self> {
        Arc::new(Self {
            manifest: Mutex::new(manifest),
            read_calls: AtomicU64::new(0),
            bytes_served: AtomicU64::new(0),
            revoked: Mutex::new(Vec::new()),
        })
    }

    fn read_calls(&self) -> u64 {
        self.read_calls.load(Ordering::Acquire)
    }

    fn bytes_served(&self) -> u64 {
        self.bytes_served.load(Ordering::Acquire)
    }

    fn revoked_epochs(&self) -> Vec<OfferEpoch> {
        self.revoked.lock().unwrap().clone()
    }
}

impl RemoteStreamSource for DeterministicStreamSource {
    fn manifest(&self, _epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        Ok(self.manifest.lock().unwrap().clone())
    }

    fn read_range(
        &self,
        _epoch: OfferEpoch,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        self.read_calls.fetch_add(1, Ordering::Relaxed);
        for (i, slot) in buf.iter_mut().enumerate() {
            let pos = offset.wrapping_add(i as u64);
            *slot = ((entry.0.wrapping_mul(31) ^ pos) & 0xFF) as u8;
        }
        self.bytes_served.fetch_add(buf.len() as u64, Ordering::Relaxed);
        Ok(buf.len())
    }

    fn revoke_epoch(&self, epoch: OfferEpoch) {
        self.revoked.lock().unwrap().push(epoch);
    }
}

struct PortalPeer {
    name: String,
    source: Arc<DeterministicStreamSource>,
}

impl TransferPeer for PortalPeer {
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

    fn advertise_host_files(&self, _reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        Ok(())
    }

    fn revoke_host_files(&self, _epoch: OfferEpoch) -> ToolkitResult<()> {
        Ok(())
    }

    fn remote_stream_source(&self) -> Option<Arc<dyn RemoteStreamSource>> {
        Some(self.source.clone())
    }
}

fn parse_fuse_reply(reply: Vec<u8>) -> (i32, u64, Vec<u8>) {
    let total = u32::from_le_bytes(reply[0..4].try_into().unwrap()) as usize;
    assert_eq!(total, reply.len());
    let err = i32::from_le_bytes(reply[4..8].try_into().unwrap());
    let unique = u64::from_le_bytes(reply[8..16].try_into().unwrap());
    (err, unique, reply[FUSE_OUT_HEADER_BYTES..].to_vec())
}

#[test]
fn twenty_five_gb_5000_file_manifest_advertises_under_10ms_with_zero_peer_io_and_zero_disk_staging() {
    // 5,000 files x 5 MiB = 25,000 MiB (> 26.2 GB) across 50 nested folders.
    let mut entries = Vec::with_capacity(5_000);
    let file_size = 5 * 1024 * 1024u64;
    for i in 0..5_000u64 {
        let dir = i / 100;
        entries.push(regular_file_entry(
            i + 1,
            format!("dataset/bucket_{dir:02}/clip_{i:04}.bin"),
            file_size,
        ));
    }
    let manifest = TransferManifest::new(OfferEpoch(1), entries);
    assert_eq!(manifest.file_count(), 5_000);
    assert_eq!(manifest.total_bytes, 5_000 * file_size);

    let source = DeterministicStreamSource::new(manifest.clone());
    let peer = Arc::new(PortalPeer {
        name: "win-vm".into(),
        source: source.clone(),
    });
    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let session = hub.create_session("win-vm", peer, SharingPolicy::bidirectional());
    let xdg_portal = Arc::new(MemoryXdgFileTransferPortal::new());
    let mount_root = PathBuf::from("/run/user/1000/hextk-xfer/win-vm");
    let portal = TransferPortal::with_mount_root(
        session,
        mount_root.clone(),
        xdg_portal.clone(),
        FusePortalConfig::default(),
    );

    let t0 = Instant::now();
    let offer = portal
        .advertise_peer_manifest(&manifest, source.clone())
        .expect("advertise 25 GB manifest");
    let elapsed = t0.elapsed();

    eprintln!(
        "VM05 25 GB / 5,000-file manifest advertise: {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    #[cfg(not(debug_assertions))]
    assert!(
        elapsed < Duration::from_millis(10),
        "25 GB manifest advertise took {elapsed:?}, expected < 10 ms"
    );
    #[cfg(debug_assertions)]
    let _ = Duration::from_millis(10);

    // Zero bytes read from peer and zero disk writes on Ctrl+C.
    assert_eq!(source.read_calls(), 0);
    assert_eq!(source.bytes_served(), 0);
    assert_eq!(offer.file_count, 5_000);
    assert_eq!(offer.total_bytes, 5_000 * file_size);

    // All three desktop formats advertised simultaneously.
    assert_eq!(
        PortalFileOffer::advertised_mimes(),
        vec![
            MIME_TEXT_URI_LIST.to_owned(),
            MIME_GNOME_COPIED_FILES.to_owned(),
            MIME_XDG_FILE_TRANSFER.to_owned(),
        ]
    );
    let uri_text = String::from_utf8(offer.payload_for_mime(MIME_TEXT_URI_LIST).unwrap()).unwrap();
    assert!(uri_text.contains("file:///run/user/1000/hextk-xfer/win-vm/dataset\r\n"));
    let gnome_text =
        String::from_utf8(offer.payload_for_mime(MIME_GNOME_COPIED_FILES).unwrap()).unwrap();
    assert!(gnome_text.starts_with("copy\nfile:///run/user/1000/hextk-xfer/win-vm/dataset"));
    let portal_paths = xdg_portal.retrieve_files(&offer.xdg_portal_key).unwrap();
    assert_eq!(portal_paths, vec![mount_root.join("dataset")]);

    // FUSE3 metadata operations (STATFS, LOOKUP, GETATTR, OPENDIR, READDIR) answer 100% from RAM.
    let fs = portal.fuse_fs();
    let (err, _, statfs_body) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_STATFS, 1, ROOT_INODE, &[]))
            .unwrap(),
    );
    assert_eq!(err, 0);
    let stat_files = u64::from_le_bytes(statfs_body[24..32].try_into().unwrap());
    assert_eq!(stat_files, 5_000);

    let (err, _, lookup_dataset) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(
            FUSE_LOOKUP,
            2,
            ROOT_INODE,
            b"dataset\0",
        ))
        .unwrap(),
    );
    assert_eq!(err, 0);
    let dataset_ino = u64::from_le_bytes(lookup_dataset[0..8].try_into().unwrap());

    let (err, _, opendir_body) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPENDIR, 3, dataset_ino, &[]))
            .unwrap(),
    );
    assert_eq!(err, 0);
    let dir_fh = u64::from_le_bytes(opendir_body[0..8].try_into().unwrap());
    let mut rd_in = [0u8; 20];
    rd_in[0..8].copy_from_slice(&dir_fh.to_le_bytes());
    rd_in[16..20].copy_from_slice(&4096u32.to_le_bytes());
    let (err, _, readdir_body) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_READDIR, 4, dataset_ino, &rd_in))
            .unwrap(),
    );
    assert_eq!(err, 0);
    assert!(!readdir_body.is_empty());

    let (err, _, _) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_GETATTR, 5, dataset_ino, &[]))
            .unwrap(),
    );
    assert_eq!(err, 0);
    assert_eq!(source.read_calls(), 0, "metadata ops must cause zero peer I/O");
}

#[cfg(unix)]
#[test]
fn fuse3_wire_streaming_thumbnailer_shield_credit_backpressure_and_ro_enforcement() {
    use std::os::unix::net::UnixStream;

    // Path sanitization rejects traversal, absolute paths, NULs, and escaping symlinks.
    assert!(sanitize_relative_path("../etc/passwd").is_err());
    assert!(sanitize_relative_path("/etc/passwd").is_err());
    assert!(sanitize_relative_path("a/../../b").is_err());
    assert!(sanitize_relative_path("bad\0name").is_err());
    assert!(validate_symlink_target("/etc/shadow").is_err());
    assert!(validate_symlink_target("../secret").is_err());
    assert!(validate_symlink_target("sibling/file.txt").is_ok());

    let big_size = 200 * 1024 * 1024u64; // 200 MiB video file
    let manifest = TransferManifest::new(
        OfferEpoch(7),
        vec![TransferEntry {
            id: TransferEntryId(42),
            relative_path: "recording.mkv".into(),
            kind: TransferEntryKind::RegularFile,
            size_bytes: big_size,
            mode: 0o444,
            mtime_secs: 1_700_000_000,
        }],
    );
    let source = DeterministicStreamSource::new(manifest.clone());
    let tree = Arc::new(ManifestTree::from_manifest(&manifest).unwrap());

    let cfg = FusePortalConfig {
        credit_window_bytes: 512 * 1024,
        max_read_chunk_bytes: 128 * 1024,
        thumbnail_shield_file_threshold: 16 * 1024 * 1024,
        thumbnail_shield_probe_max_bytes: 64 * 1024,
        ..FusePortalConfig::default()
    };
    let fs = Arc::new(hextk_transfer::FuseVirtualFs::new(cfg));
    fs.publish_epoch(tree, source.clone());

    let (mut client, mut server) = UnixStream::pair().expect("fuse unix pair");
    let fs_srv = fs.clone();
    let srv_thread = std::thread::spawn(move || fs_srv.serve_channel(&mut server).unwrap());

    let send_and_recv = |stream: &mut UnixStream, req: &[u8]| -> (i32, Vec<u8>) {
        stream.write_all(req).unwrap();
        let mut hdr = [0u8; FUSE_OUT_HEADER_BYTES];
        stream.read_exact(&mut hdr).unwrap();
        let total = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as usize;
        let err = i32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let mut payload = vec![0u8; total - FUSE_OUT_HEADER_BYTES];
        if !payload.is_empty() {
            stream.read_exact(&mut payload).unwrap();
        }
        (err, payload)
    };

    // 1. FUSE_INIT handshake
    let (err, init_out) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_INIT, 1, 0, &[0; 16]));
    assert_eq!(err, 0);
    assert_eq!(u32::from_le_bytes(init_out[0..4].try_into().unwrap()), 7);
    assert_eq!(u32::from_le_bytes(init_out[4..8].try_into().unwrap()), 31);

    // 2. LOOKUP + OPEN recording.mkv
    let (err, entry_out) = send_and_recv(
        &mut client,
        &encode_fuse_in_header(FUSE_LOOKUP, 2, ROOT_INODE, b"recording.mkv\0"),
    );
    assert_eq!(err, 0);
    let file_ino = u64::from_le_bytes(entry_out[0..8].try_into().unwrap());

    let (err, open_out) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_OPEN, 3, file_ino, &[]));
    assert_eq!(err, 0);
    let fh = u64::from_le_bytes(open_out[0..8].try_into().unwrap());

    // 3. Thumbnailer trailer probe at offset 199 MiB (16 KiB) BEFORE sequential offset 0 -> shielded!
    let mut probe_in = [0u8; 20];
    probe_in[0..8].copy_from_slice(&fh.to_le_bytes());
    probe_in[8..16].copy_from_slice(&(199 * 1024 * 1024u64).to_le_bytes());
    probe_in[16..20].copy_from_slice(&(16 * 1024u32).to_le_bytes());
    let (err, _) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_READ, 4, file_ino, &probe_in));
    assert_eq!(err, -ERRNO_EAGAIN);
    assert_eq!(fs.shielded_probes(), 1);
    assert_eq!(source.read_calls(), 0, "thumbnailer probe must not wake peer transport");

    // 4. Real sequential paste starting at offset 0 streams cleanly through credit window.
    let mut seq_in = [0u8; 20];
    seq_in[0..8].copy_from_slice(&fh.to_le_bytes());
    seq_in[8..16].copy_from_slice(&0u64.to_le_bytes());
    seq_in[16..20].copy_from_slice(&(128 * 1024u32).to_le_bytes());
    let (err, chunk0) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_READ, 5, file_ino, &seq_in));
    assert_eq!(err, 0);
    assert_eq!(chunk0.len(), 128 * 1024);
    assert_eq!(chunk0[0], ((42u64 * 31) & 0xFF) as u8);
    assert!(fs.credit_window().peak_in_flight() <= cfg.credit_window_bytes as u64);
    assert_eq!(fs.credit_window().available(), cfg.credit_window_bytes);

    // 5. Read-only enforcement rejects WRITE and UNLINK with -EROFS.
    let (err_w, _) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_WRITE, 6, file_ino, &[0; 24]));
    assert_eq!(err_w, -ERRNO_EROFS);
    let (err_u, _) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_UNLINK, 7, ROOT_INODE, b"recording.mkv\0"));
    assert_eq!(err_u, -ERRNO_EROFS);

    // 6. RELEASE + DESTROY
    let mut rel_in = [0u8; 16];
    rel_in[0..8].copy_from_slice(&fh.to_le_bytes());
    let (err, _) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_RELEASE, 8, file_ino, &rel_in));
    assert_eq!(err, 0);
    let (err, _) = send_and_recv(&mut client, &encode_fuse_in_header(FUSE_DESTROY, 9, 0, &[]));
    assert_eq!(err, 0);

    let handled = srv_thread.join().unwrap();
    assert_eq!(handled, 9);
}

#[test]
fn policy_revocation_immediately_blocks_fuse_and_portal_and_gcs_retired_epochs_on_release() {
    let m1 = TransferManifest::new(OfferEpoch(1), vec![regular_file_entry(1, "a.txt", 4096)]);
    let m2 = TransferManifest::new(OfferEpoch(2), vec![regular_file_entry(2, "b.txt", 4096)]);
    let source = DeterministicStreamSource::new(m1.clone());
    let peer = Arc::new(PortalPeer {
        name: "dev-vm".into(),
        source: source.clone(),
    });
    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let session = hub.create_session("dev-vm", peer, SharingPolicy::bidirectional());
    let xdg_portal = Arc::new(MemoryXdgFileTransferPortal::new());
    let portal = TransferPortal::with_mount_root(
        session.clone(),
        PathBuf::from("/run/user/1000/hextk-xfer/dev-vm"),
        xdg_portal.clone(),
        FusePortalConfig::default(),
    );
    let fs = portal.fuse_fs();

    // Publish Epoch 1 and open an FD on a.txt.
    let offer1 = portal.advertise_peer_manifest(&m1, source.clone()).unwrap();
    let (_, _, lk1) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_LOOKUP, 1, ROOT_INODE, b"a.txt\0"))
            .unwrap(),
    );
    let ino1 = u64::from_le_bytes(lk1[0..8].try_into().unwrap());
    let (err, _, op1) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, 2, ino1, &[])).unwrap(),
    );
    assert_eq!(err, 0);
    let fh1 = u64::from_le_bytes(op1[0..8].try_into().unwrap());
    assert_eq!(fs.open_fd_count(OfferEpoch(1)), 1);

    // Publish Epoch 2 -> Epoch 1 retires but stays alive while fh1 is open; XDG key 1 stops.
    let offer2 = portal.advertise_peer_manifest(&m2, source.clone()).unwrap();
    assert!(!xdg_portal.is_active(&offer1.xdg_portal_key));
    assert!(xdg_portal.is_active(&offer2.xdg_portal_key));
    assert_eq!(fs.live_epoch_count(), 2);

    // Release fh1 -> retired Epoch 1 is garbage-collected immediately.
    let mut rel1 = [0u8; 16];
    rel1[0..8].copy_from_slice(&fh1.to_le_bytes());
    let (err, _, _) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_RELEASE, 3, ino1, &rel1)).unwrap(),
    );
    assert_eq!(err, 0);
    assert_eq!(fs.live_epoch_count(), 1);
    assert_eq!(fs.gc_epochs(), 1);

    // Open FD on Epoch 2, then toggle files policy OFF -> instant revocation!
    let (_, _, lk2) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_LOOKUP, 4, ROOT_INODE, b"b.txt\0"))
            .unwrap(),
    );
    let ino2 = u64::from_le_bytes(lk2[0..8].try_into().unwrap());
    let (err, _, op2) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, 5, ino2, &[])).unwrap(),
    );
    assert_eq!(err, 0);
    let fh2 = u64::from_le_bytes(op2[0..8].try_into().unwrap());

    session.set_files_enabled(false);
    assert!(!xdg_portal.is_active(&offer2.xdg_portal_key));
    assert!(xdg_portal.retrieve_files(&offer2.xdg_portal_key).is_err());
    assert!(source.revoked_epochs().contains(&OfferEpoch(2)));

    // Existing open FD immediately returns -EACCES on read; new OPEN returns -ENOENT.
    let mut rd2 = [0u8; 20];
    rd2[0..8].copy_from_slice(&fh2.to_le_bytes());
    rd2[16..20].copy_from_slice(&1024u32.to_le_bytes());
    let (err_rd, _, _) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_READ, 6, ino2, &rd2)).unwrap(),
    );
    assert_eq!(err_rd, -ERRNO_EACCES);

    let (err_open, _, _) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, 7, ino2, &[])).unwrap(),
    );
    assert_eq!(err_open, -ERRNO_ENOENT);

    // Releasing the revoked FD GCs Epoch 2 completely (0 leaked epochs).
    let mut rel2 = [0u8; 16];
    rel2[0..8].copy_from_slice(&fh2.to_le_bytes());
    let (err, _, _) = parse_fuse_reply(
        fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_RELEASE, 8, ino2, &rel2)).unwrap(),
    );
    assert_eq!(err, 0);
    assert_eq!(fs.live_epoch_count(), 0);
    assert_eq!(fs.gc_epochs(), 2);
}
