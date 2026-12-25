//! Integration test: VM07 Agnostic ScanoutSource Trait & Reference SCM_RIGHTS DMABUF IPC.

#![deny(unsafe_code)]

use hex_toolkit::dmabuf::{
    DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_LINEAR, DRM_FORMAT_XRGB8888, DmabufFrame, DmabufPlane,
};
use hextk_vm_view::{
    DamageRect, DisplayIpcClient, DisplayIpcServer, ExplicitSyncFence, HardwareCursorPlane,
    InProcessScanoutHub, InputSink, RemoteInputEvent, ScanoutFrame, ScanoutSource, SyncFenceKind,
};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn create_backing_fd(tag: &str, bytes: &[u8]) -> OwnedFd {
    let path = std::env::temp_dir().join(format!(
        "hextk_vm07_{tag}_{}_{:?}.dmabuf",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&path)
        .expect("create dmabuf backing file");
    file.write_all(bytes).expect("write backing bytes");
    file.seek(SeekFrom::Start(0)).expect("rewind");
    let _ = std::fs::remove_file(&path);
    OwnedFd::from(file)
}

fn read_fd_prefix(fd: &OwnedFd, len: usize) -> Vec<u8> {
    let dup = fd.try_clone().expect("dup received fd");
    let mut file = std::fs::File::from(dup);
    file.seek(SeekFrom::Start(0)).expect("seek 0");
    let mut out = vec![0u8; len];
    file.read_exact(&mut out).expect("read backing");
    out
}

#[test]
fn multi_plane_dmabuf_explicit_sync_cursor_and_input_roundtrip_over_scm_rights() {
    let sock_path = std::env::temp_dir().join(format!(
        "hextk_vm07_roundtrip_{}.sock",
        std::process::id()
    ));
    let server = DisplayIpcServer::bind(&sock_path).expect("bind ipc server");

    // 2-plane DMA-BUF (color + auxiliary CCS modifier plane) + explicit drm-syncobj timeline fence.
    let plane0_fd = create_backing_fd("plane0", b"HEXTK-PLANE-0-PIXELS-ARGB8888");
    let plane1_fd = create_backing_fd("plane1", b"HEXTK-PLANE-1-AUX-CCS-METADATA");
    let (fence_rx, mut fence_tx) = UnixStream::pair().expect("fence pair");
    let acquire_fence = ExplicitSyncFence::from_drm_syncobj(OwnedFd::from(fence_rx), 42);

    let custom_mod: u64 = 0x0100_0000_0000_0001;
    let dmabuf = DmabufFrame::new(
        1920,
        1080,
        DRM_FORMAT_ARGB8888,
        custom_mod,
        [
            DmabufPlane::new(plane0_fd, 0, 1920 * 4),
            DmabufPlane::new(plane1_fd, 64, 1920),
        ],
    )
    .expect("build 2-plane dmabuf");
    let cursor = HardwareCursorPlane::new(2, 2, 1, 1, vec![0xFFu8; 16], 9).expect("cursor");
    let scanout = ScanoutFrame::new(dmabuf, 7)
        .with_damage(vec![DamageRect::new(10, 20, 300, 200)])
        .with_acquire_fence(acquire_fence)
        .with_cursor(cursor.clone());
    server.publish_scanout(scanout).expect("publish scanout");

    let client = DisplayIpcClient::connect(&sock_path).expect("connect viewer");
    let received = client
        .wait_next_frame(0, Duration::from_secs(1))
        .expect("wait frame")
        .expect("received frame");

    assert_eq!(received.sequence, 7);
    assert_eq!(received.frame.width(), 1920);
    assert_eq!(received.frame.height(), 1080);
    assert_eq!(received.frame.fourcc(), DRM_FORMAT_ARGB8888);
    assert_eq!(received.frame.modifier(), custom_mod);
    assert_eq!(received.frame.planes().len(), 2);
    assert_eq!(received.frame.planes()[1].offset, 64);
    assert_eq!(received.damage, vec![DamageRect::new(10, 20, 300, 200)]);

    // Verify kernel FDs transferred intact over SCM_RIGHTS.
    assert_eq!(
        read_fd_prefix(&received.frame.planes()[0].fd, 29),
        b"HEXTK-PLANE-0-PIXELS-ARGB8888"
    );
    assert_eq!(
        read_fd_prefix(&received.frame.planes()[1].fd, 30),
        b"HEXTK-PLANE-1-AUX-CCS-METADATA"
    );

    // Verify explicit sync fence transferred via SCM_RIGHTS starts unsignaled, then signals cleanly.
    let rx_fence = received.acquire_fence.expect("acquire fence");
    assert_eq!(
        rx_fence.kind(),
        SyncFenceKind::DrmSyncobjTimeline { timeline_point: 42 }
    );
    assert!(!rx_fence.is_signaled().expect("poll unsignaled"));
    fence_tx.write_all(&[1u8]).expect("signal fence");
    assert!(rx_fence.wait(Duration::from_millis(100)).expect("wait signaled"));

    // Verify hardware cursor plane received.
    let rx_cursor = client.current_cursor().expect("cursor plane");
    assert_eq!(rx_cursor, cursor);

    // Forward all input event types + frame release back to producer.
    let events = vec![
        RemoteInputEvent::Key {
            scancode: 30,
            pressed: true,
            timestamp_ms: 100,
        },
        RemoteInputEvent::PointerAbsolute {
            x: 640.5,
            y: 360.25,
            timestamp_ms: 101,
        },
        RemoteInputEvent::PointerRelative {
            dx: -12.5,
            dy: 4.0,
            timestamp_ms: 102,
        },
        RemoteInputEvent::PointerButton {
            button: 272,
            pressed: true,
            timestamp_ms: 103,
        },
        RemoteInputEvent::PointerScroll {
            dx: 0.0,
            dy: -15.0,
            timestamp_ms: 104,
        },
        RemoteInputEvent::TabletMotion {
            x: 100.0,
            y: 200.0,
            pressure: 0.75,
            tilt_x: 10.0,
            tilt_y: -5.0,
            timestamp_ms: 105,
        },
        RemoteInputEvent::ResizeRequest {
            width: 2560,
            height: 1440,
            scale_milli: 1500,
        },
    ];
    for &ev in &events {
        client.send_input(ev).expect("send input");
    }
    client.release_frame(7, None).expect("release frame");

    let deadline = Instant::now() + Duration::from_secs(1);
    let mut got_events = Vec::new();
    let mut got_releases = Vec::new();
    while (got_events.len() < events.len() || got_releases.is_empty()) && Instant::now() < deadline {
        got_events.extend(server.drain_input_events());
        got_releases.extend(server.drain_released_sequences());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(got_events, events);
    assert_eq!(got_releases, vec![7]);
}

#[test]
fn twenty_reconnect_cycles_against_60fps_producer_reattach_within_one_frame() {
    let sock_path = std::env::temp_dir().join(format!(
        "hextk_vm07_reconnect20_{}.sock",
        std::process::id()
    ));
    let server = Arc::new(DisplayIpcServer::bind(&sock_path).expect("bind 60fps server"));

    // Backing FD shared by the headless 60 FPS producer (e.g. swapchain buffer 0/1).
    let buf0 = Arc::new(create_backing_fd("swap0", b"FRAME-SWAP-BUFFER-0"));
    let buf1 = Arc::new(create_backing_fd("swap1", b"FRAME-SWAP-BUFFER-1"));

    // Seed initial scanout before starting 60 FPS loop.
    let seed_dmabuf = DmabufFrame::new_single_plane(
        1280,
        720,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::from_shared_fd(buf0.clone(), 0, 1280 * 4),
    )
    .unwrap();
    server
        .publish_scanout(ScanoutFrame::new(seed_dmabuf, 1))
        .unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicU64::new(1));
    let producer_errors = Arc::new(AtomicU64::new(0));

    let stop_p = stop.clone();
    let srv_p = server.clone();
    let prod_p = produced.clone();
    let errs_p = producer_errors.clone();
    let producer = std::thread::spawn(move || {
        let mut seq = 1u64;
        while !stop_p.load(Ordering::Acquire) {
            seq += 1;
            let fd = if seq % 2 == 0 { buf0.clone() } else { buf1.clone() };
            let frame = DmabufFrame::new_single_plane(
                1280,
                720,
                DRM_FORMAT_XRGB8888,
                DRM_FORMAT_MOD_LINEAR,
                DmabufPlane::from_shared_fd(fd, 0, 1280 * 4),
            )
            .unwrap();
            if srv_p.publish_scanout(ScanoutFrame::new(frame, seq)).is_err() {
                errs_p.fetch_add(1, Ordering::Relaxed);
            }
            prod_p.store(seq, Ordering::Release);
            std::thread::sleep(Duration::from_millis(16));
        }
    });

    // Simulate 20 abrupt viewer kill + relaunch cycles against the live 60 FPS producer.
    let mut worst_reattach = Duration::ZERO;
    for cycle in 0..20u32 {
        let t0 = Instant::now();
        let viewer = DisplayIpcClient::connect(&sock_path).expect("viewer connect");
        let frame = viewer
            .wait_next_frame(0, Duration::from_millis(250))
            .expect("wait frame")
            .expect("must receive scanout on reconnect");
        let reattach = t0.elapsed();
        worst_reattach = worst_reattach.max(reattach);

        assert!(
            reattach < Duration::from_millis(16),
            "reconnect cycle {cycle} took {reattach:?}, expected < 16 ms (1 frame)"
        );
        assert_eq!(frame.frame.width(), 1280);
        assert_eq!(frame.frame.height(), 720);
        let magic = read_fd_prefix(&frame.frame.planes()[0].fd, 17);
        assert_eq!(&magic, b"FRAME-SWAP-BUFFER");
        // Drop viewer abruptly (models kill -9 / crash without graceful teardown).
        drop(viewer);
    }

    stop.store(true, Ordering::Release);
    producer.join().expect("producer join");

    eprintln!(
        "VM07 20x viewer crash/relaunch vs 60 FPS producer: worst re-attach = {:.2} ms, frames produced = {}",
        worst_reattach.as_secs_f64() * 1000.0,
        produced.load(Ordering::Acquire)
    );
    assert_eq!(producer_errors.load(Ordering::Acquire), 0);
    assert_eq!(server.connections_accepted(), 20);
}

#[test]
fn in_process_scanout_hub_works_without_ipc_overhead() {
    let hub = InProcessScanoutHub::new("embedded-vm");
    let fd = create_backing_fd("inproc", b"INPROC-DMABUF");
    let dmabuf = DmabufFrame::new_single_plane(
        640,
        480,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::new(fd, 0, 640 * 4),
    )
    .unwrap();
    hub.publish_frame(ScanoutFrame::new(dmabuf, 1));
    assert_eq!(hub.source_name(), "embedded-vm");
    assert_eq!(hub.current_scanout().unwrap().unwrap().sequence, 1);

    hub.send_input(RemoteInputEvent::Key {
        scancode: 1,
        pressed: true,
        timestamp_ms: 5,
    })
    .unwrap();
    assert_eq!(hub.drain_input_events().len(), 1);
    hub.release_frame(1, None).unwrap();
    assert_eq!(hub.released_frames(), vec![1]);
}
