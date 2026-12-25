//! Integration test: VM10 Untrusted-Peer Sandbox Hardening, 100k Fuzz & 6-App Wayland/X11 Matrix.

#![deny(unsafe_code)]

use hex_toolkit::{ErrorKind, ToolkitResult};
use hextk_transfer::fuse_fs::{
    ERRNO_EAGAIN, ERRNO_EMFILE, FUSE_LOOKUP, FUSE_OPEN, FUSE_OUT_HEADER_BYTES, FUSE_READ,
    FUSE_RELEASE, encode_fuse_in_header,
};
use hextk_transfer::{
    ClipboardOffer, FuseMountOptions, FusePortalConfig, FuseVirtualFs, HostRangeReader,
    MIME_GNOME_COPIED_FILES, MIME_HTML_FRAGMENT, MIME_IMAGE_BMP, MIME_IMAGE_DIB, MIME_IMAGE_PNG,
    MIME_TEXT_HTML, MIME_TEXT_PLAIN_UTF8, MIME_TEXT_URI_LIST, MIME_TEXT_UTF16_LE, MIME_UTF8_STRING,
    MIME_XDG_FILE_TRANSFER, ManifestTree, MemorySelectionBackend, MemoryXdgFileTransferPortal,
    MimeRegistry, OfferEpoch, ROOT_INODE, RemoteStreamSource, SandboxQuotas, SelectionBroker,
    ShareDirection, SharingPolicy, TranscodeBudget, TransferEntry, TransferEntryId,
    TransferEntryKind, TransferManifest, TransferPeer, TransferPortal, XdgPortalTransport,
    cf_html_to_utf8_html, dib_to_png, encode_uri_list, parse_file_uri, parse_gnome_copied_files,
    parse_uri_list, png_to_dib, regular_file_entry, sanitize_and_validate_manifest,
    utf8_html_to_cf_html, utf8_lf_to_utf16le_crlf, utf16le_crlf_to_utf8_lf,
    validate_symlink_within_root,
};
use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct DummySource;
impl RemoteStreamSource for DummySource {
    fn manifest(&self, epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        Ok(TransferManifest::new(epoch, vec![regular_file_entry(1, "ok.txt", 32)]))
    }
    fn read_range(
        &self,
        _epoch: OfferEpoch,
        _entry: TransferEntryId,
        _offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        buf.fill(b'X');
        Ok(buf.len())
    }
}

struct AuditPeer {
    name: String,
    received_clips: Mutex<Vec<ClipboardOffer>>,
    received_files: Mutex<Vec<Arc<dyn HostRangeReader>>>,
}

impl AuditPeer {
    fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            received_clips: Mutex::new(Vec::new()),
            received_files: Mutex::new(Vec::new()),
        })
    }
}

impl TransferPeer for AuditPeer {
    fn peer_name(&self) -> &str {
        &self.name
    }
    fn advertise_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()> {
        self.received_clips.lock().unwrap().push(offer);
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
        Ok(Box::new(Cursor::new(b"secret-payload".to_vec())))
    }
    fn advertise_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        self.received_files.lock().unwrap().push(reader);
        Ok(())
    }
    fn revoke_host_files(&self, _epoch: OfferEpoch) -> ToolkitResult<()> {
        Ok(())
    }
    fn remote_stream_source(&self) -> Option<Arc<dyn RemoteStreamSource>> {
        Some(Arc::new(DummySource))
    }
}

fn build_seed_dib() -> Vec<u8> {
    let mut out = vec![0u8; 124 + 16];
    out[0..4].copy_from_slice(&124u32.to_le_bytes());
    out[4..8].copy_from_slice(&2i32.to_le_bytes());
    out[8..12].copy_from_slice(&2i32.to_le_bytes());
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&32u16.to_le_bytes());
    out[16..20].copy_from_slice(&3u32.to_le_bytes());
    out[20..24].copy_from_slice(&16u32.to_le_bytes());
    out[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
    out[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
    out[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
    out[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
    for b in &mut out[124..] {
        *b = 0xCC;
    }
    out
}

#[test]
fn adversarial_fuzz_100k_mutated_manifests_bitmaps_uris_html_and_fuse_zero_panics_escapes_leaks() {
    let mut rng = 0xA5A5_1337_DEAD_BEEFu64;
    let mut next_u64 = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };

    let quotas = SandboxQuotas::default();
    let tight_budget = TranscodeBudget {
        max_input_bytes: 32 * 1024,
        max_output_bytes: 64 * 1024,
    };

    // 1. 25,000 mutated manifests / paths / symlinks / device-node modes -> 0 panics, 0 escapes.
    let hostile_paths = [
        "../etc/passwd",
        "a/../../etc/shadow",
        "/abs/path/file.txt",
        "dir/\0evil.txt",
        "dir/./file.txt",
        "a//b",
        "safe/sub/ok.bin",
        "nested/deep/file.dat",
        "\\windows\\system32",
        "ctrl\x07char",
    ];
    let hostile_modes: [u32; 7] = [
        0o444,
        0o010_644, // FIFO
        0o020_666, // char device
        0o060_660, // block device
        0o140_755, // socket
        0o4755,    // setuid
        0o2755,    // setgid
    ];
    let mut total_mutations = 0usize;
    for i in 0..25_000usize {
        let base_path = hostile_paths[(next_u64() as usize) % hostile_paths.len()];
        let mut path = base_path.to_owned();
        if i % 3 == 0 {
            let suffix = (next_u64() % 1000).to_string();
            path.push_str(&suffix);
        }
        let mode = hostile_modes[(next_u64() as usize) % hostile_modes.len()];
        let kind = if i % 4 == 0 {
            let tgt = hostile_paths[(next_u64() as usize) % hostile_paths.len()];
            TransferEntryKind::Symlink {
                target: tgt.to_owned(),
            }
        } else {
            TransferEntryKind::RegularFile
        };
        let manifest = TransferManifest::new(
            OfferEpoch(i as u64 + 1),
            vec![TransferEntry {
                id: TransferEntryId(1),
                relative_path: path.clone(),
                kind: kind.clone(),
                size_bytes: next_u64() % (1024 * 1024),
                mode,
                mtime_secs: 0,
            }],
        );
        if let Ok((tree, _)) = sanitize_and_validate_manifest(&manifest, &quotas) {
            // Prove no escape, no device node, and no special exec bit ever slipped through.
            assert_eq!(mode & 0o170_000, 0);
            assert_eq!(mode & 0o7000, 0);
            for top in tree.top_level_paths() {
                assert!(!top.starts_with('/') && !top.contains("..") && !top.contains('\0'));
            }
        }
        total_mutations += 1;
    }

    // 2. 25,000 mutated DIB/PNG bitmaps -> 0 panics.
    let seed_dib = build_seed_dib();
    let seed_png = dib_to_png(&seed_dib, tight_budget).unwrap();
    for i in 0..25_000usize {
        let mut buf = if i % 2 == 0 {
            seed_dib.clone()
        } else {
            seed_png.clone()
        };
        let flips = (next_u64() % 4) + 1;
        for _ in 0..flips {
            let idx = (next_u64() as usize) % buf.len();
            buf[idx] = (next_u64() & 0xFF) as u8;
        }
        if i % 7 == 0 {
            buf.truncate((next_u64() as usize) % buf.len());
        }
        if i % 2 == 0 {
            let _ = dib_to_png(&buf, tight_budget);
        } else {
            let _ = png_to_dib(&buf, i % 4 == 1, tight_budget);
        }
        total_mutations += 1;
    }

    // 3. 25,000 mutated file:// URIs and GNOME copied-file payloads -> 0 panics.
    let seed_uri = b"copy\nfile:///tmp/demo%20file.txt\nfile://localhost/var/data.bin\r\n";
    for i in 0..25_000usize {
        let mut buf = seed_uri.to_vec();
        let flips = (next_u64() % 4) + 1;
        for _ in 0..flips {
            let idx = (next_u64() as usize) % buf.len();
            buf[idx] = (next_u64() & 0xFF) as u8;
        }
        if i % 3 == 0 {
            let _ = parse_uri_list(&buf);
        } else if i % 3 == 1 {
            let _ = parse_gnome_copied_files(&buf);
        } else if let Ok(s) = std::str::from_utf8(&buf) {
            let _ = parse_file_uri(s);
        }
        total_mutations += 1;
    }

    // 4. 15,000 mutated HTML fragment headers & UTF-16LE streams -> 0 panics.
    let seed_html = utf8_html_to_cf_html(b"<b>hi</b>", None, 4096).unwrap();
    let seed_u16 = utf8_lf_to_utf16le_crlf(b"hello\nworld", true, 4096).unwrap();
    for i in 0..15_000usize {
        if i % 2 == 0 {
            let mut h = seed_html.clone();
            let idx = (next_u64() as usize) % h.len();
            h[idx] = (next_u64() & 0xFF) as u8;
            let _ = cf_html_to_utf8_html(&h, 4096);
        } else {
            let mut u = seed_u16.clone();
            let idx = (next_u64() as usize) % u.len();
            u[idx] = (next_u64() & 0xFF) as u8;
            let _ = utf16le_crlf_to_utf8_lf(&u, 4096);
        }
        total_mutations += 1;
    }

    // 5. 10,000 mutated raw FUSE3 binary packets -> 0 panics, 0 FD leaks.
    let manifest = TransferManifest::new(OfferEpoch(1), vec![regular_file_entry(1, "f.bin", 64)]);
    let tree = Arc::new(ManifestTree::from_manifest(&manifest).unwrap());
    let fs = FuseVirtualFs::new(FusePortalConfig::default());
    fs.publish_epoch(tree, Arc::new(DummySource));
    for i in 0..10_000usize {
        let len = ((next_u64() as usize) % 72) + 8;
        let mut pkt = vec![0u8; len];
        for b in &mut pkt {
            *b = (next_u64() & 0xFF) as u8;
        }
        if i % 3 == 0 && len >= 40 {
            pkt[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        }
        let _ = fs.handle_fuse_packet(&pkt);
        total_mutations += 1;
    }
    fs.revoke_all();
    assert_eq!(total_mutations, 100_000);
    assert_eq!(fs.open_fd_count(OfferEpoch(1)), 0);
}

#[test]
fn zero_exfiltration_policy_isolation_audit_and_fd_quota_enforcement() {
    // 1. Hardened FUSE3 mount options reject any weakened flag.
    let hardened = FuseMountOptions::hardened();
    let args = hardened.to_mount_args().expect("hardened mount args");
    assert_eq!(args, vec!["-o", "ro,nosuid,nodev,noexec,default_permissions"]);
    let mut weak = hardened;
    weak.noexec = false;
    assert_eq!(weak.validate_hardened().unwrap_err().kind(), ErrorKind::PermissionDenied);
    let mut allow_other = hardened;
    allow_other.allow_other = true;
    assert_eq!(allow_other.validate_hardened().unwrap_err().kind(), ErrorKind::PermissionDenied);

    // 2. Symlink escape chain detection.
    let quotas = SandboxQuotas::default();
    assert!(validate_symlink_within_root("a/b/link", "../ok.txt", &quotas).is_ok());
    assert_eq!(
        validate_symlink_within_root("a/b/link", "../../../etc/passwd", &quotas)
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );

    // 3. Zip-bomb manifest entry quota rejection.
    let small_quotas = SandboxQuotas {
        max_manifest_entries: 10,
        ..SandboxQuotas::default()
    };
    let bomb = TransferManifest::new(
        OfferEpoch(1),
        (1..=20).map(|i| regular_file_entry(i, format!("f{i}.bin"), 16)).collect(),
    );
    assert_eq!(
        sanitize_and_validate_manifest(&bomb, &small_quotas).unwrap_err().kind(),
        ErrorKind::Overflow
    );

    // 4. FUSE3 open FD quota returns -EMFILE when saturated, and releases cleanly.
    let fs = FuseVirtualFs::new(FusePortalConfig {
        max_open_fds: 2,
        ..FusePortalConfig::default()
    });
    let m = TransferManifest::new(OfferEpoch(1), vec![regular_file_entry(1, "x.bin", 64)]);
    fs.publish_epoch(Arc::new(ManifestTree::from_manifest(&m).unwrap()), Arc::new(DummySource));
    let lk = fs
        .handle_fuse_packet(&encode_fuse_in_header(FUSE_LOOKUP, 1, ROOT_INODE, b"x.bin\0"))
        .unwrap();
    let ino = u64::from_le_bytes(lk[FUSE_OUT_HEADER_BYTES..FUSE_OUT_HEADER_BYTES + 8].try_into().unwrap());

    let mut fhs = Vec::new();
    for u in 2..=3u64 {
        let rep = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, u, ino, &[])).unwrap();
        assert_eq!(i32::from_le_bytes(rep[4..8].try_into().unwrap()), 0);
        fhs.push(u64::from_le_bytes(rep[FUSE_OUT_HEADER_BYTES..FUSE_OUT_HEADER_BYTES + 8].try_into().unwrap()));
    }
    let capped = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, 4, ino, &[])).unwrap();
    assert_eq!(i32::from_le_bytes(capped[4..8].try_into().unwrap()), -ERRNO_EMFILE);

    for (idx, fh) in fhs.into_iter().enumerate() {
        let mut rel = [0u8; 16];
        rel[0..8].copy_from_slice(&fh.to_le_bytes());
        let _ = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_RELEASE, 10 + idx as u64, ino, &rel));
    }
    assert_eq!(fs.open_fd_count(OfferEpoch(1)), 0);

    // 5. Strict zero-exfiltration policy audit on HostToGuest-only and Disabled sessions.
    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend.clone());
    let sandbox_peer = AuditPeer::new("untrusted-sandbox");
    let sandbox = broker.create_session(
        "untrusted-sandbox",
        sandbox_peer,
        SharingPolicy::host_to_guest_only(),
    );
    assert_eq!(
        broker
            .publish_peer_offer(
                sandbox.id(),
                ClipboardOffer::new(OfferEpoch(1), vec![MIME_TEXT_PLAIN_UTF8.into()]),
            )
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );
    let xdg = Arc::new(MemoryXdgFileTransferPortal::new());
    let portal = TransferPortal::new(sandbox.clone(), xdg, FusePortalConfig::default());
    assert_eq!(
        portal
            .advertise_peer_manifest(&m, Arc::new(DummySource))
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(backend.publish_count(), 0);
}

#[test]
fn six_app_wayland_and_x11_interop_matrix() {
    let registry = MimeRegistry::with_defaults();
    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend.clone());
    let peer = AuditPeer::new("interop-vm");
    let session = broker.create_session("interop-vm", peer.clone(), SharingPolicy::bidirectional());
    let xdg = Arc::new(MemoryXdgFileTransferPortal::new());
    let portal = TransferPortal::with_mount_root(
        session.clone(),
        PathBuf::from("/run/user/1000/hextk-xfer/interop-vm"),
        xdg.clone(),
        FusePortalConfig::default(),
    );

    let big_manifest = TransferManifest::new(
        OfferEpoch(1),
        vec![
            regular_file_entry(1, "export/movie.mkv", 128 * 1024 * 1024),
            regular_file_entry(2, "export/readme.txt", 128),
        ],
    );
    let offer = portal
        .advertise_peer_manifest(&big_manifest, Arc::new(DummySource))
        .expect("advertise interop manifest");

    // App 1: Thunar — consumes text/uri-list + FUSE3 read, thumbnailer trailer probe shielded.
    let thunar_uris = parse_uri_list(&offer.uri_list).unwrap();
    assert_eq!(thunar_uris, vec![PathBuf::from("/run/user/1000/hextk-xfer/interop-vm/export")]);
    let fs = portal.fuse_fs();
    let lk_dir = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_LOOKUP, 1, ROOT_INODE, b"export\0")).unwrap();
    let dir_ino = u64::from_le_bytes(lk_dir[FUSE_OUT_HEADER_BYTES..FUSE_OUT_HEADER_BYTES + 8].try_into().unwrap());
    let lk_mkv = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_LOOKUP, 2, dir_ino, b"movie.mkv\0")).unwrap();
    let mkv_ino = u64::from_le_bytes(lk_mkv[FUSE_OUT_HEADER_BYTES..FUSE_OUT_HEADER_BYTES + 8].try_into().unwrap());
    let op_mkv = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_OPEN, 3, mkv_ino, &[])).unwrap();
    let mkv_fh = u64::from_le_bytes(op_mkv[FUSE_OUT_HEADER_BYTES..FUSE_OUT_HEADER_BYTES + 8].try_into().unwrap());
    let mut probe = [0u8; 20];
    probe[0..8].copy_from_slice(&mkv_fh.to_le_bytes());
    probe[8..16].copy_from_slice(&(120 * 1024 * 1024u64).to_le_bytes());
    probe[16..20].copy_from_slice(&(16 * 1024u32).to_le_bytes());
    let probe_rep = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_READ, 4, mkv_ino, &probe)).unwrap();
    assert_eq!(i32::from_le_bytes(probe_rep[4..8].try_into().unwrap()), -ERRNO_EAGAIN);

    // App 2: Chromium / Electron Flatpak — XDG FileTransfer + CF-HTML + BGRA->PNG.
    assert_eq!(xdg.retrieve_files(&offer.xdg_portal_key).unwrap(), thunar_uris);
    let cf_html = registry
        .transcode_bytes(MIME_TEXT_HTML, MIME_HTML_FRAGMENT, "<b>Chromium 🚀</b>".as_bytes())
        .unwrap();
    assert_eq!(
        registry.transcode_bytes(MIME_HTML_FRAGMENT, MIME_TEXT_HTML, &cf_html).unwrap(),
        b"<b>Chromium \xF0\x9F\x9A\x80</b>"
    );
    let png = registry
        .transcode_bytes(MIME_IMAGE_DIB, MIME_IMAGE_PNG, &build_seed_dib())
        .unwrap();
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    // App 3: GNOME Files / Nautilus — x-special/gnome-copied-files.
    let (_act, gnome_paths) = parse_gnome_copied_files(&offer.gnome_copied_files).unwrap();
    assert_eq!(gnome_paths, thunar_uris);

    // App 4: Terminal (wl-paste / cp) — UTF-16LE emoji -> UTF8_STRING + sequential FUSE_READ.
    let u16_bytes = registry
        .transcode_bytes(MIME_TEXT_PLAIN_UTF8, MIME_TEXT_UTF16_LE, "cp ok 🚀\n".as_bytes())
        .unwrap();
    let utf8_back = registry
        .transcode_bytes(MIME_TEXT_UTF16_LE, MIME_UTF8_STRING, &u16_bytes)
        .unwrap();
    assert_eq!(utf8_back, "cp ok 🚀\n".as_bytes());
    let mut seq = [0u8; 20];
    seq[0..8].copy_from_slice(&mkv_fh.to_le_bytes());
    seq[16..20].copy_from_slice(&4096u32.to_le_bytes());
    let seq_rep = fs.handle_fuse_packet(&encode_fuse_in_header(FUSE_READ, 5, mkv_ino, &seq)).unwrap();
    assert_eq!(i32::from_le_bytes(seq_rep[4..8].try_into().unwrap()), 0);
    assert_eq!(seq_rep.len() - FUSE_OUT_HEADER_BYTES, 4096);

    // App 5: X11 Legacy Client — BMP <-> PNG round-trip + echo suppression.
    let bmp = registry.transcode_bytes(MIME_IMAGE_PNG, MIME_IMAGE_BMP, &png).unwrap();
    assert_eq!(&bmp[0..2], b"BM");
    let tok = broker
        .publish_peer_offer(session.id(), ClipboardOffer::new(OfferEpoch(9), vec![MIME_UTF8_STRING.into()]))
        .unwrap();
    assert_eq!(broker.active_offer_token(), Some(tok));
    backend.simulate_host_copy(vec![MIME_UTF8_STRING.into()], None);
    assert_eq!(broker.echo_suppressed_count(), 1);
    assert_eq!(peer.received_clips.lock().unwrap().len(), 0);

    // App 6: Hexface Desktop — Host -> Peer lazy file export + immediate global kill-switch.
    let host_file = std::env::temp_dir().join(format!("hextk_vm10_hexface_{}.txt", std::process::id()));
    fs::write(&host_file, b"hexface-desktop-drop").unwrap();
    let host_uris = encode_uri_list(std::slice::from_ref(&host_file));
    let exported = broker
        .dispatch_host_file_offer(MIME_TEXT_URI_LIST, &host_uris, Some(xdg.as_ref()))
        .unwrap();
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].1.bytes_read_from_disk(), 0);

    // Global kill-switch revokes clipboard, portal, and host reader cleanly.
    broker.set_enabled(false);
    assert!(broker.active_offer_token().is_none());
    assert!(!xdg.is_active(&offer.xdg_portal_key));
    assert!(exported[0].1.is_cancelled());
    let _ = fs::remove_file(&host_file);

    // Ensure session policy toggle keeps ShareDirection::Bidirectional intact after global off/on.
    broker.set_enabled(true);
    assert_eq!(session.effective_policy().clipboard, ShareDirection::Bidirectional);
    assert_eq!(
        OfferEpoch(1),
        offer.epoch,
        "offer metadata remains inspectable even after revocation"
    );
    let _ = MIME_TEXT_URI_LIST;
    let _ = MIME_GNOME_COPIED_FILES;
    let _ = MIME_XDG_FILE_TRANSFER;
}
