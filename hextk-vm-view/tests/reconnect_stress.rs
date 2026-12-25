//! Integration test: VM10 20 GB Folder DnD + 30x Viewer Crash/Restart Stress & Untrusted IPC Defense.

#![deny(unsafe_code)]

use hex_toolkit::dmabuf::{DRM_FORMAT_MOD_LINEAR, DRM_FORMAT_XRGB8888, DmabufFrame, DmabufPlane};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::ToolkitResult;
use hextk_transfer::{
    ClipboardOffer, FusePortalConfig, HostRangeReader, MIME_TEXT_URI_LIST,
    MemoryXdgFileTransferPortal, OfferEpoch, RemoteStreamSource, SessionHub, SharingPolicy,
    TransferEntryId, TransferManifest, TransferPeer, TransferPortal, encode_uri_list,
    regular_file_entry,
};
use hextk_vm_view::{
    DisplayIpcClient, DisplayIpcServer, DndProtocolKind, HardwareCursorPlane, IncomingDragEnter,
    MemoryDndBackend, NativeSurfaceHandle, OutboundDragGhost, OutboundDragPayload,
    OutboundDragRequest, RemoteSurfaceView, ScanoutFrame, ScanoutSource, SurfaceDndBridge,
};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct StressStreamSource {
    read_calls: AtomicU64,
}

impl StressStreamSource {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            read_calls: AtomicU64::new(0),
        })
    }
    fn read_calls(&self) -> u64 {
        self.read_calls.load(Ordering::Acquire)
    }
}

impl RemoteStreamSource for StressStreamSource {
    fn manifest(&self, epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        Ok(TransferManifest::new(epoch, vec![regular_file_entry(1, "stub.bin", 64)]))
    }
    fn read_range(
        &self,
        _epoch: OfferEpoch,
        _entry: TransferEntryId,
        _offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        self.read_calls.fetch_add(1, Ordering::Relaxed);
        buf.fill(0x55);
        Ok(buf.len())
    }
}

struct StressPeer {
    source: Arc<StressStreamSource>,
    received_readers: Mutex<Vec<Arc<dyn HostRangeReader>>>,
}

impl TransferPeer for StressPeer {
    fn peer_name(&self) -> &str {
        "stress-vm"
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
    fn revoke_host_files(&self, _epoch: OfferEpoch) -> ToolkitResult<()> {
        Ok(())
    }
    fn remote_stream_source(&self) -> Option<Arc<dyn RemoteStreamSource>> {
        Some(self.source.clone())
    }
}

fn create_backing_fd(tag: &str) -> Arc<OwnedFd> {
    let path = std::env::temp_dir().join(format!("hextk_vm10_{tag}_{}.dmabuf", std::process::id()));
    let mut f = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    f.write_all(b"STRESS-DMABUF-FRAME-DATA-0123456789").unwrap();
    f.seek(SeekFrom::Start(0)).unwrap();
    let _ = fs::remove_file(&path);
    Arc::new(OwnedFd::from(f))
}

#[test]
fn twenty_gb_folder_dnd_plus_viewer_crash_restart_stress_on_wayland_and_x11() {
    let sock_path = std::env::temp_dir().join(format!(
        "hextk_vm10_stress_{}.sock",
        std::process::id()
    ));
    let server = Arc::new(DisplayIpcServer::bind(&sock_path).expect("bind stress server"));
    let fd0 = create_backing_fd("s0");
    let fd1 = create_backing_fd("s1");

    // Seed initial 4K scanout frame.
    let seed = DmabufFrame::new_single_plane(
        3840,
        2160,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::from_shared_fd(fd0.clone(), 0, 3840 * 4),
    )
    .unwrap()
    .with_buffer_id(5001);
    server.publish_scanout(ScanoutFrame::new(seed, 1)).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let producer_errors = Arc::new(AtomicU64::new(0));
    let stop_p = stop.clone();
    let srv_p = server.clone();
    let errs_p = producer_errors.clone();
    let producer = std::thread::spawn(move || {
        let mut seq = 1u64;
        while !stop_p.load(Ordering::Acquire) {
            seq += 1;
            let fd = if seq % 2 == 0 { fd0.clone() } else { fd1.clone() };
            let dmabuf = DmabufFrame::new_single_plane(
                3840,
                2160,
                DRM_FORMAT_XRGB8888,
                DRM_FORMAT_MOD_LINEAR,
                DmabufPlane::from_shared_fd(fd, 0, 3840 * 4),
            )
            .unwrap()
            .with_buffer_id(5001 + (seq % 2));
            if srv_p.publish_scanout(ScanoutFrame::new(dmabuf, seq)).is_err() {
                errs_p.fetch_add(1, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });

    // Build a 20 GiB folder manifest (2,000 files x 10 MiB = 20,000 MiB).
    let file_size = 10 * 1024 * 1024u64;
    let folder_manifest = TransferManifest::new(
        OfferEpoch(1),
        (0..2_000u64)
            .map(|i| regular_file_entry(i + 1, format!("project_20gb/dir_{:02}/f_{:04}.bin", i / 100, i), file_size))
            .collect(),
    );
    assert_eq!(folder_manifest.total_bytes, 2_000 * file_size);

    let source = StressStreamSource::new();
    let peer = Arc::new(StressPeer {
        source: source.clone(),
        received_readers: Mutex::new(Vec::new()),
    });
    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let session = hub.create_session("stress-vm", peer.clone(), SharingPolicy::bidirectional());
    let xdg = Arc::new(MemoryXdgFileTransferPortal::new());
    let portal = TransferPortal::with_mount_root(
        session.clone(),
        PathBuf::from("/run/user/1000/hextk-xfer/stress-vm"),
        xdg.clone(),
        FusePortalConfig::default(),
    );

    // Host drop fixture file.
    let drop_file = std::env::temp_dir().join(format!("hextk_vm10_drop_{}.bin", std::process::id()));
    fs::write(&drop_file, b"host-drop-payload").unwrap();
    let drop_uri_bytes = encode_uri_list(std::slice::from_ref(&drop_file));

    // 30 abrupt viewer crash/restart cycles alternating Wayland direct-scanout & X11 DRI3/EGL
    // while performing 20 GiB lazy folder DnD and incoming drops.
    let mut worst_reattach = Duration::ZERO;
    for cycle in 0..30u32 {
        let is_wayland = cycle % 2 == 0;
        let t0 = Instant::now();
        let client = Arc::new(DisplayIpcClient::connect(&sock_path).expect("reconnect viewer"));
        let frame = client
            .wait_next_frame(0, Duration::from_millis(250))
            .expect("wait frame")
            .expect("received frame");
        let reattach = t0.elapsed();
        worst_reattach = worst_reattach.max(reattach);
        assert!(
            reattach < Duration::from_millis(16),
            "cycle {cycle} reattach took {reattach:?}, expected < 16 ms"
        );

        let view = if is_wayland {
            RemoteSurfaceView::for_wayland()
        } else {
            RemoteSurfaceView::for_x11()
        };
        view.set_viewport_geometry(2560, 1440, 1500);
        let summary = view.present_scanout(&frame).expect("present scanout");
        assert_eq!(summary.vram_blits, 0);
        assert_eq!(summary.width, 3840);
        assert_eq!(summary.height, 2160);

        let cursor = HardwareCursorPlane::new(4, 4, 0, 0, vec![0xFFu8; 64], u64::from(cycle) + 1).unwrap();
        let _ = view.apply_cursor_update(cursor);

        let protocol = if is_wayland {
            DndProtocolKind::WaylandDataDevice
        } else {
            DndProtocolKind::X11XdndV5
        };
        let dnd_backend = Arc::new(MemoryDndBackend::new(protocol));
        let surface_handle = if is_wayland {
            NativeSurfaceHandle::WaylandSurface { wl_surface_id: 10 }
        } else {
            NativeSurfaceHandle::X11Window { window_id: 0x2000 }
        };
        let bridge = SurfaceDndBridge::new(
            surface_handle,
            session.clone(),
            portal.clone(),
            xdg.clone(),
            dnd_backend,
        )
        .expect("dnd bridge");
        view.set_dnd_bridge(Some(bridge.clone()));

        if cycle == 5 || cycle == 15 {
            // Outbound 20 GiB folder DnD with ghost thumbnail — 0 bytes read from peer!
            bridge.record_button_press_serial(100 + cycle);
            let ghost = OutboundDragGhost::new(8, 8, 1, 1, vec![0xAAu8; 8 * 8 * 4]).unwrap();
            let req = OutboundDragRequest {
                trigger_serial: Some(100 + cycle),
                payload: OutboundDragPayload::FileManifest {
                    manifest: folder_manifest.clone(),
                    source: source.clone(),
                },
                allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
                ghost: Some(ghost),
            };
            let res = bridge.start_outbound_drag(req).expect("20 GB folder DnD");
            assert_eq!(res.portal_offer.unwrap().total_bytes, 2_000 * file_size);
            assert_eq!(source.read_calls(), 0, "20 GB folder DnD must read 0 bytes on start");
        } else if cycle == 10 || cycle == 20 {
            // Incoming host file drop over Wayland or XDND v5 — 0 bytes read on drop!
            let fb = bridge
                .on_drag_enter(IncomingDragEnter {
                    protocol,
                    serial: 200 + cycle,
                    source_window: (!is_wayland).then_some(0x3000),
                    x: 100.0,
                    y: 100.0,
                    mimes: vec![MIME_TEXT_URI_LIST.into()],
                    allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
                    preferred_action: Some(GdkDragAction::Copy),
                })
                .unwrap();
            assert!(fb.accepted);
            let bytes_for_drop = drop_uri_bytes.clone();
            let _ = bridge
                .on_drag_drop(Arc::new(move |_mime| {
                    Ok(Box::new(Cursor::new(bytes_for_drop.clone())))
                }))
                .expect("host file drop");
        }
        // Drop viewer abruptly to simulate crash.
        drop(view);
        drop(client);
    }

    stop.store(true, Ordering::Release);
    producer.join().expect("producer join");
    let _ = fs::remove_file(&drop_file);

    eprintln!(
        "VM10 30x Wayland/X11 crash/restart + 20 GiB folder DnD: worst re-attach = {:.2} ms",
        worst_reattach.as_secs_f64() * 1000.0
    );
    assert_eq!(producer_errors.load(Ordering::Acquire), 0);
    assert_eq!(server.connections_accepted(), 30);
    assert_eq!(source.read_calls(), 0);
}

#[test]
fn untrusted_scanout_ipc_malformed_frames_yield_errors_without_panics() {
    let sock_path = std::env::temp_dir().join(format!(
        "hextk_vm10_malformed_{}.sock",
        std::process::id()
    ));
    let server = DisplayIpcServer::bind(&sock_path).expect("bind server");
    let fd = create_backing_fd("good");
    let dmabuf = DmabufFrame::new_single_plane(
        640,
        480,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::from_shared_fd(fd, 0, 640 * 4),
    )
    .unwrap();
    server.publish_scanout(ScanoutFrame::new(dmabuf, 1)).unwrap();

    // Blast malformed / garbage / bad-magic / oversized header packets from untrusted clients.
    let hostile_packets: &[&[u8]] = &[
        b"NOPE\x01\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        b"HXDP\x99\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        b"HXDP\x01\x00\x02\x00\xFF\xFF\xFF\xFF\x00\x00\x00\x00",
        b"HXDP\x01\x00\x04\x00\x01\x00\x00\x00\x00\x00\x00\x00\xFF",
        b"truncated",
    ];
    for pkt in hostile_packets {
        if let Ok(mut sock) = UnixStream::connect(&sock_path) {
            let _ = sock.write_all(pkt);
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
    }

    // Legitimate viewer still attaches cleanly after hostile traffic.
    let good_client = DisplayIpcClient::connect(&sock_path).expect("good viewer connects");
    let frame = good_client
        .wait_next_frame(0, Duration::from_secs(1))
        .expect("wait frame")
        .expect("good frame delivered");
    assert_eq!(frame.sequence, 1);
    assert_eq!(frame.frame.width(), 640);
}
