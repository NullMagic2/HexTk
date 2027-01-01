use super::*;

#[test]
fn dcomp_swap_chain_desc1_defaults_and_validation() {
    let cfg = DcompSurfaceConfig::new(0, 0);
    let desc = cfg.to_swap_chain_desc1();
    assert_eq!(desc.width, 1);
    assert_eq!(desc.height, 1);
    assert_eq!(desc.format, DXGI_FORMAT_B8G8R8A8_UNORM);
    assert_eq!(desc.buffer_count, 2);
    assert_eq!(desc.buffer_usage, DXGI_USAGE_RENDER_TARGET_OUTPUT);
    assert_eq!(desc.swap_effect, DXGI_SWAP_EFFECT_FLIP_DISCARD);
    assert_eq!(desc.alpha_mode, DXGI_ALPHA_MODE_PREMULTIPLIED);
    assert_eq!(desc.sample_desc, DxgiSampleDesc { count: 1, quality: 0 });

    let custom = DcompSurfaceConfig {
        width: 1280,
        height: 720,
        buffer_count: 99,
        swap_effect: DcompSwapEffect::FlipSequential,
        alpha_mode: DcompAlphaMode::Ignore,
        vsync: true,
        topmost_visual: false,
    };
    let desc2 = custom.to_swap_chain_desc1();
    assert_eq!(desc2.width, 1280);
    assert_eq!(desc2.height, 720);
    assert_eq!(desc2.buffer_count, 16);
    assert_eq!(desc2.swap_effect, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL);
    assert_eq!(desc2.alpha_mode, DXGI_ALPHA_MODE_IGNORE);
}

#[test]
fn premultiplied_bgra_packing_prevents_black_fringes() {
    // Transparent pixel -> zeroed BGRA.
    assert_eq!(pack_premultiplied_bgra(RgbaPixel::new(200, 100, 50, 0), true), [0, 0, 0, 0]);
    // Opaque pixel -> exact channel swap R<->B.
    assert_eq!(
        pack_premultiplied_bgra(RgbaPixel::new(0x12, 0x34, 0x56, 0xFF), true),
        [0x56, 0x34, 0x12, 0xFF]
    );
    // Semi-transparent white (50% alpha) -> premultiplied ~128.
    let half = pack_premultiplied_bgra(RgbaPixel::new(255, 255, 255, 128), true);
    assert_eq!(half, [128, 128, 128, 128]);
    // Non-alpha mode forces opaque 255 alpha composited over black.
    let opaque = pack_premultiplied_bgra(RgbaPixel::new(200, 100, 50, 128), false);
    assert_eq!(opaque[3], 255);
    assert_eq!(opaque[2], 100);
    assert_eq!(opaque[1], 50);
    assert_eq!(opaque[0], 25);
}

#[test]
fn partial_region_encoding_and_dirty_box_clamping() {
    let pixels = vec![
        RgbaPixel::new(10, 20, 30, 255),
        RgbaPixel::new(40, 50, 60, 255),
        RgbaPixel::new(70, 80, 90, 255),
        RgbaPixel::new(100, 110, 120, 255),
    ];
    let mut buf = Vec::new();
    encode_premultiplied_bgra_region(&pixels, 2, (1, 0, 1, 2), true, &mut buf);
    assert_eq!(buf, vec![60, 50, 40, 255, 120, 110, 100, 255]);

    let sub = PixelRect::new(10, 20, 30, 40).unwrap();
    // FlipDiscard does not allow partial subresource dirty presents.
    assert_eq!(
        compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipDiscard, true),
        None
    );
    // Uninitialized FlipSequential requires full frame.
    assert_eq!(
        compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipSequential, false),
        None
    );
    // Initialized FlipSequential clamps partial rect accurately.
    let (region, d3d_box, rect) =
        compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipSequential, true)
            .unwrap();
    assert_eq!(region, (10, 20, 30, 40));
    assert_eq!(
        d3d_box,
        D3d11Box { left: 10, top: 20, front: 0, right: 40, bottom: 60, back: 1 }
    );
    assert_eq!(rect, Rect { left: 10, top: 20, right: 40, bottom: 60 });
}

#[cfg(not(target_os = "windows"))]
#[test]
fn non_windows_probe_returns_false_and_new_errors() {
    assert!(!probe_dcomp_available());
    assert!(Win32DcompSurface::new(1, DcompSurfaceConfig::new(64, 64)).is_err());
}
