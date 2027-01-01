use super::*;
use crate::geometry::PixelDimensions;
use crate::image::ImagePixels;
use crate::surface::{CpuSurface, RgbaPixel};

#[test]
fn standard_sizes_aspect_fit_transparency_and_cache_reuse() {
    assert_eq!(CellRendererPixbuf::STANDARD_ICON_SIZES, [16, 24, 32, 48]);
    assert_eq!(aspect_fit_dimensions(48, 24, 24), (24, 12));
    assert_eq!(aspect_fit_dimensions(24, 48, 32), (16, 32));
    assert_eq!(aspect_fit_dimensions(48, 48, 16), (16, 16));

    let mut surface = CpuSurface::new(
        PixelDimensions::new(48, 24).unwrap(),
        RgbaPixel::TRANSPARENT,
    )
    .unwrap();
    for y in 4..20 {
        for x in 8..40 {
            surface.set_pixel(x, y, RgbaPixel::new(40, 120, 220, 255)).unwrap();
        }
    }
    let img = Arc::new(ImagePixels::new(surface, RgbProfile::Srgb));

    let renderer = CellRendererPixbuf::new();
    renderer.set_pixbuf(Some(img.clone())).unwrap();
    renderer.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
    assert_eq!(renderer.get_pixel_size(), 24);

    let scaled_a = scale_image_pixels(&img, 24).unwrap();
    assert_eq!(scaled_a.dimensions(), PixelDimensions::new(24, 12).unwrap());
    assert_eq!(scaled_a.surface().pixel(0, 0).unwrap().alpha, 0);
    assert!(scaled_a.surface().pixel(12, 6).unwrap().alpha > 240);

    let scaled_first = renderer.class.scaled_pixels(&img, 24).unwrap();
    let scaled_second = renderer.class.scaled_pixels(&img, 24).unwrap();
    assert!(Arc::ptr_eq(&scaled_first, &scaled_second));
    assert_eq!(renderer.scaled_cache_len(), 1);
}

#[test]
fn hidden_or_collapsed_empty_pixbuf_reserves_zero_size() {
    let renderer = CellRendererPixbuf::new();
    renderer.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
    renderer.renderer().set_padding(7, 4).unwrap();
    renderer.renderer().set_visible(false).unwrap();
    assert!(!renderer.renderer().is_effectively_visible());

    renderer.renderer().set_visible(true).unwrap();
    renderer.set_collapse_when_empty(true).unwrap();
    assert!(!renderer.renderer().is_effectively_visible());
}
