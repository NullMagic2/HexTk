//! Integration test: VM08 Zero-Copy RemoteSurfaceView Widget (Wayland linux-dmabuf-v1 + X11 EGLImage).

#![deny(unsafe_code)]

use hex_toolkit::dmabuf::{
    DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_LINEAR, DRM_FORMAT_XRGB8888, DmabufFrame, DmabufPlane,
};
use hextk_vm_view::x11_egl_import::{
    EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, EGL_NONE,
};
use hextk_vm_view::{
    DamageRect, ExplicitSyncFence, FractionalViewport, HardwareCursorPlane, InProcessScanoutHub,
    KEY_LEFTALT, KEY_LEFTCTRL, PointerCaptureMode, RemoteInputEvent, RemoteSurfaceView,
    ScanoutBackendMode, ScanoutFrame, VmSurfaceView, build_egl_dmabuf_attribs,
    encode_wl_get_relative_pointer, encode_wl_lock_pointer, encode_wl_set_cursor,
    encode_wl_surface_damage_buffer, encode_wp_viewport_set_destination,
};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

fn dummy_dmabuf_fd(tag: &str) -> Arc<OwnedFd> {
    let path = std::env::temp_dir().join(format!(
        "hextk_vm08_{tag}_{}.dmabuf",
        std::process::id()
    ));
    let mut f = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&path)
        .expect("create backing");
    f.write_all(&[0u8; 64]).expect("write");
    let _ = std::fs::remove_file(&path);
    Arc::new(OwnedFd::from(f))
}

fn signaled_fence(point: u64) -> ExplicitSyncFence {
    let (rx, mut tx) = UnixStream::pair().expect("fence pair");
    tx.write_all(&[1u8]).expect("signal");
    ExplicitSyncFence::from_drm_syncobj(OwnedFd::from(rx), point)
}

#[test]
fn wayland_4k_60hz_direct_scanout_zero_vram_blits_and_fractional_scaling() {
    let view = VmSurfaceView::for_wayland();
    let hub = InProcessScanoutHub::new("4k-vm");
    view.set_scanout_source(Some(hub.clone()));

    let fd0 = dummy_dmabuf_fd("wl0");
    let fd1 = dummy_dmabuf_fd("wl1");
    let buf0 = DmabufFrame::new_single_plane(
        3840,
        2160,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::from_shared_fd(fd0, 0, 3840 * 4),
    )
    .unwrap()
    .with_buffer_id(1001);
    let buf1 = DmabufFrame::new_single_plane(
        3840,
        2160,
        DRM_FORMAT_XRGB8888,
        DRM_FORMAT_MOD_LINEAR,
        DmabufPlane::from_shared_fd(fd1, 0, 3840 * 4),
    )
    .unwrap()
    .with_buffer_id(1002);

    // Verify crisp 100%-200% fractional scaling viewports.
    let vp150 = FractionalViewport::compute(3840, 2160, 2560, 1440, 1500).unwrap();
    assert!(vp150.is_pixel_exact(3840, 2160));
    let vp200 = FractionalViewport::compute(3840, 2160, 1920, 1080, 2000).unwrap();
    assert!(vp200.is_pixel_exact(3840, 2160));
    let vp125 = FractionalViewport::compute(3840, 2160, 3072, 1728, 1250).unwrap();
    assert!(vp125.is_pixel_exact(3840, 2160));

    // Present 120 consecutive 4K@60Hz frames at 150% fractional scale with explicit sync.
    view.set_viewport_geometry(2560, 1440, 1500);
    for seq in 1..=120u64 {
        let base = if seq % 2 == 0 { buf0.clone() } else { buf1.clone() };
        let scanout = ScanoutFrame::new(base, seq)
            .with_damage(vec![DamageRect::new(0, 0, 640, 360)])
            .with_acquire_fence(signaled_fence(seq));
        hub.publish_frame(scanout);
        let summary = view
            .poll_and_present(Duration::ZERO)
            .expect("present")
            .expect("frame presented");
        assert_eq!(summary.backend, ScanoutBackendMode::WaylandDirectSubsurface);
        assert!(summary.zero_copy_direct_scanout);
        assert_eq!(summary.vram_blits, 0);
        assert_eq!(summary.width, 3840);
        assert_eq!(summary.height, 2160);
    }

    let trace = view.wayland_trace();
    assert_eq!(trace.frames_committed, 120);
    assert_eq!(trace.vram_blits, 0, "Wayland direct scanout must perform 0 VRAM blits");
    assert_eq!(trace.buffers_imported, 2, "double-buffered swapchain imported once per buffer");
    assert_eq!(trace.buffer_cache_hits, 118);
    assert_eq!(trace.explicit_sync_commits, 120);
    assert_eq!(trace.last_viewport, Some(vp150));

    // Sub-frame hardware cursor update decoupled from scanout cadence.
    let cursor = HardwareCursorPlane::new(16, 16, 2, 2, vec![0xFFu8; 16 * 16 * 4], 1).unwrap();
    let sample = view.apply_cursor_update(cursor);
    assert!(
        sample.apply_duration < Duration::from_millis(1),
        "hardware cursor took {:?}, expected sub-frame (< 1 ms)",
        sample.apply_duration
    );
    assert_eq!(view.wayland_trace().cursor_updates, 1);

    // Wire encoders produce valid 4-byte-aligned Wayland requests.
    assert_eq!(encode_wp_viewport_set_destination(12, 2560, 1440).len(), 16);
    assert_eq!(encode_wl_surface_damage_buffer(10, DamageRect::new(0, 0, 100, 100)).len(), 24);
    assert_eq!(encode_wl_lock_pointer(20, 21, 10, 30, 0, 1).len(), 28);
    assert_eq!(encode_wl_get_relative_pointer(22, 23, 30).len(), 16);
    assert_eq!(encode_wl_set_cursor(30, 99, 40, 2, 2).len(), 24);
}

#[test]
fn x11_dri3_egl_image_import_caching_modifiers_and_zero_blits() {
    let view = RemoteSurfaceView::for_x11();
    let fd0 = dummy_dmabuf_fd("x11_0");
    let fd1 = dummy_dmabuf_fd("x11_1");
    let tiled_mod: u64 = 0x0200_0000_0000_0005;

    let frame0 = DmabufFrame::new_single_plane(
        2560,
        1440,
        DRM_FORMAT_ARGB8888,
        tiled_mod,
        DmabufPlane::from_shared_fd(fd0, 0, 2560 * 4),
    )
    .unwrap()
    .with_buffer_id(2001);
    let frame1 = DmabufFrame::new_single_plane(
        2560,
        1440,
        DRM_FORMAT_ARGB8888,
        tiled_mod,
        DmabufPlane::from_shared_fd(fd1, 0, 2560 * 4),
    )
    .unwrap()
    .with_buffer_id(2002);

    let attribs = build_egl_dmabuf_attribs(&frame0, true).expect("build egl attribs");
    assert_eq!(*attribs.last().unwrap(), EGL_NONE);
    assert!(attribs.contains(&EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT));
    assert!(attribs.contains(&EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT));
    assert!(
        build_egl_dmabuf_attribs(&frame0, false).is_err(),
        "non-linear modifier must fail when modifiers extension is absent"
    );

    for seq in 1..=60u64 {
        let f = if seq % 2 == 0 { frame0.clone() } else { frame1.clone() };
        let scanout = ScanoutFrame::new(f, seq).with_acquire_fence(signaled_fence(seq));
        let summary = view.present_scanout(&scanout).expect("x11 present");
        assert_eq!(summary.backend, ScanoutBackendMode::X11Dri3Egl);
        assert_eq!(summary.vram_blits, 0);
    }

    let stats = view.x11_stats();
    assert_eq!(stats.frames_presented, 60);
    assert_eq!(stats.images_created, 2);
    assert_eq!(stats.cache_hits, 58);
    assert_eq!(stats.vram_blits, 0);
}

#[test]
fn pointer_capture_relative_motion_escape_combo_and_button_serial_tracking() {
    let view = RemoteSurfaceView::for_wayland();
    let hub = InProcessScanoutHub::new("input-vm");
    view.set_input_sink(Some(hub.clone()));
    view.set_viewport_geometry(2560, 1440, 1500);
    view.capture().update_geometry(2560, 1440, 3840, 2160, 1500);

    // Absolute pointer at logical center (1280, 720) maps cleanly to guest center (1920, 1080).
    view.capture().on_pointer_motion(1280.0, 720.0, 0.0, 0.0, 10).unwrap();
    view.capture().on_pointer_button(272, true, 555, 11).unwrap();
    assert_eq!(view.capture().last_button_serial(), 555);

    // Locking pointer switches motion events to relative deltas.
    view.capture().lock_pointer(1280, 720);
    assert!(matches!(view.capture().mode(), PointerCaptureMode::Locked { .. }));
    view.capture().on_pointer_motion(1280.0, 720.0, -14.5, 8.25, 12).unwrap();

    // Pressing default Ctrl + Alt escape combo releases lock immediately.
    assert!(!view.capture().on_key(KEY_LEFTCTRL, true, 13).unwrap());
    assert!(view.capture().on_key(KEY_LEFTALT, true, 14).unwrap());
    assert_eq!(view.capture().mode(), PointerCaptureMode::Released);

    let events = hub.drain_input_events();
    assert_eq!(
        events[0],
        RemoteInputEvent::PointerAbsolute {
            x: 1920.0,
            y: 1080.0,
            timestamp_ms: 10,
        }
    );
    assert_eq!(
        events[1],
        RemoteInputEvent::PointerButton {
            button: 272,
            pressed: true,
            timestamp_ms: 11,
        }
    );
    assert_eq!(
        events[2],
        RemoteInputEvent::PointerRelative {
            dx: -14.5,
            dy: 8.25,
            timestamp_ms: 12,
        }
    );
}

#[test]
fn remote_surface_view_toggles_per_vm_clipboard_sharing() {
    use hextk_transfer::{
        ClipboardOffer, HostRangeReader, OfferEpoch, PolicyRevocation, SessionHub, ShareDirection,
        SharingPolicy, TransferPeer,
    };
    use std::io::Read;

    struct DummyPeer;
    impl TransferPeer for DummyPeer {
        fn peer_name(&self) -> &str {
            "dummy"
        }
        fn advertise_host_clipboard(&self, _offer: ClipboardOffer) -> hex_toolkit::ToolkitResult<()> {
            Ok(())
        }
        fn clear_host_clipboard(&self) -> hex_toolkit::ToolkitResult<()> {
            Ok(())
        }
        fn open_peer_clipboard_stream(
            &self,
            _epoch: OfferEpoch,
            _mime: &str,
        ) -> hex_toolkit::ToolkitResult<Box<dyn Read + Send>> {
            Ok(Box::new(std::io::Cursor::new(Vec::new())))
        }
        fn advertise_host_files(&self, _reader: Arc<dyn HostRangeReader>) -> hex_toolkit::ToolkitResult<()> {
            Ok(())
        }
        fn revoke_host_files(&self, _epoch: OfferEpoch) -> hex_toolkit::ToolkitResult<()> {
            Ok(())
        }
        fn abort_active_transfers(&self, _revocation: PolicyRevocation) {}
        fn notify_policy_changed(&self, _effective: SharingPolicy) {}
    }

    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let s1 = hub.create_session("win11", Arc::new(DummyPeer), SharingPolicy::bidirectional());
    let s2 = hub.create_session(
        "fedora",
        Arc::new(DummyPeer),
        SharingPolicy::bidirectional().with_clipboard(ShareDirection::GuestToHost),
    );

    let view1 = RemoteSurfaceView::for_wayland();
    let view2 = RemoteSurfaceView::for_wayland();
    assert!(!view1.is_clipboard_sharing_enabled());
    assert_eq!(view1.toggle_clipboard_sharing(), None);

    view1.set_transfer_session(Some(s1));
    view2.set_transfer_session(Some(s2));
    assert!(view1.is_clipboard_sharing_enabled());
    assert_eq!(view1.clipboard_sharing_direction(), ShareDirection::Bidirectional);
    assert_eq!(view2.clipboard_sharing_direction(), ShareDirection::GuestToHost);

    // Disable clipboard on view1 without affecting view2.
    assert_eq!(view1.toggle_clipboard_sharing(), Some(false));
    assert!(!view1.is_clipboard_sharing_enabled());
    assert!(view2.is_clipboard_sharing_enabled());

    // Change direction on view2 and toggle off/on; remembers HostToGuest.
    assert!(view2.set_clipboard_sharing_direction(ShareDirection::HostToGuest));
    assert!(view2.set_clipboard_sharing_enabled(false));
    assert!(!view2.is_clipboard_sharing_enabled());
    assert_eq!(view2.toggle_clipboard_sharing(), Some(true));
    assert_eq!(view2.clipboard_sharing_direction(), ShareDirection::HostToGuest);
}
