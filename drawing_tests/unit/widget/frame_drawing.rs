use super::*;

#[test]
fn native_image_paint_leaves_gaps_between_damage_rectangles_untouched() {
    let size = PixelDimensions::new(8, 1).unwrap();
    let src = CpuSurface::new(size, RgbaPixel::WHITE).unwrap();
    let image = ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(src, RgbProfile::Srgb)));
    let dst = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::TRANSPARENT).unwrap()));
    let mut ctx = WidgetDrawContext::new(dst.clone(), size.bounds());
    ctx.native_damage = Some(Rc::new(GdkWindowRegion::new([
        PixelRect::new(0, 0, 2, 1).unwrap(), PixelRect::new(6, 0, 2, 1).unwrap(),
    ])));
    ctx.paint_image(&image, size.bounds()).unwrap();
    let pixels = dst.borrow();
    for x in 0..8 {
        let expected = if (2..6).contains(&x) { RgbaPixel::TRANSPARENT } else { RgbaPixel::WHITE };
        assert_eq!(pixels.pixel(x, 0), Some(expected));
    }
}
