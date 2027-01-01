use super::*;

#[test]
fn clip_upload_rect_handles_child_bounds_and_partial_overhang() {
    // 40x30 source placed at (-10, 5) clipped to child rect (0, 10, 20, 25) inside 100x100 window
    let clip = clip_upload_rect(-10, 5, 40, 30, (0, 10, 20, 25), 100, 100).unwrap();
    assert_eq!(
        clip,
        GdiUploadClip { src_x: 10, src_y: 5, dst_x: 0, dst_y: 10, width: 20, height: 15 }
    );
    // Fully outside returns None
    assert!(clip_upload_rect(50, 50, 10, 10, (0, 0, 20, 20), 100, 100).is_none());
}

#[test]
fn gdi_surface_preserves_partial_damage_and_premultiplies_layered_alpha() {
    let mut opaque = Win32GdiSurface::new(false);
    let red = vec![RgbaPixel::new(200, 40, 10, 255); 4 * 4];
    let blue = vec![RgbaPixel::new(10, 20, 240, 255); 2 * 2];

    let r1 = opaque
        .present_rect(
            #[cfg(target_os = "windows")]
            None,
            0, (0, 0), 4, 4, false, &red, 4, 4, 0, 0, (0, 0, 4, 4),
        )
        .unwrap();
    assert_eq!((r1.width, r1.height), (4, 4));
    // Partial 2x2 update at (2, 1) must leave (0, 0) red and update (2, 1) to blue
    let r2 = opaque
        .present_rect(
            #[cfg(target_os = "windows")]
            None,
            0, (0, 0), 4, 4, false, &blue, 2, 2, 2, 1, (0, 0, 4, 4),
        )
        .unwrap();
    assert_eq!((r2.dst_x, r2.dst_y, r2.width, r2.height), (2, 1, 2, 2));
    assert_eq!(opaque.present_count(), 2);

    let readback = opaque.read_rect_rgba(0, 0, 4, 4).unwrap();
    assert_eq!(readback.pixel(0, 0), Some(RgbaPixel::new(200, 40, 10, 255)));
    assert_eq!(readback.pixel(2, 1), Some(RgbaPixel::new(10, 20, 240, 255)));

    // Layered alpha premultiplies RGB by alpha (e.g., 50% alpha: 128/255)
    let mut layered = Win32GdiSurface::new(true);
    let semi = [RgbaPixel::new(200, 100, 50, 128)];
    layered
        .present_rect(
            #[cfg(target_os = "windows")]
            None,
            0, (10, 20), 1, 1, true, &semi, 1, 1, 0, 0, (0, 0, 1, 1),
        )
        .unwrap();
    let bgra = layered.backing_bgra();
    assert_eq!(bgra[0], premul_u8(50, 128));  // B
    assert_eq!(bgra[1], premul_u8(100, 128)); // G
    assert_eq!(bgra[2], premul_u8(200, 128)); // R
    assert_eq!(bgra[3], 128);                 // A
}
