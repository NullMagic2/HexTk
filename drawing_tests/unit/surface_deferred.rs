use super::*;

#[test]
fn gpu_clear_keeps_backing_lazy_until_software_access() {
    let size = PixelDimensions::new(2000, 1400).unwrap();
    let bg = RgbaPixel::new(34, 45, 56, 255);
    let mut s = CpuSurface::deferred(size, bg).unwrap();
    assert_eq!(s.fill_rect(size.bounds(), bg), 2_800_000);
    assert!(s.pixels.get().is_none());
    s.set_pixel(3, 2, RgbaPixel::TRANSPARENT).unwrap();
    assert_eq!(s.pixel(3, 2), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(s.pixel(2, 2), Some(bg));
}
