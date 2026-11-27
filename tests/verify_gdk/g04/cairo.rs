//! Module: hex_toolkit.tests.verify_gdk.g04.cairo
//! Purpose: Prove the GDK cairo helpers on image surfaces: clip rectangles in user space, regions
//! from alpha, surfaces from pixbufs and pixbufs from surfaces, pixbuf, RGBA and GdkColor
//! sources, and rectangle and region paths.
//! Created: 2026-11-21
//! Architecture: Pure raster work on GdkRasterSurface/GdkRasterContext; the window-bound helpers
//! live in the drawing module. Expected values from V/probes/g04/draw_probe.c (GTK 3.24.52):
//! alpha 128 is inside a surface region, 127 is not; scale-2 surfaces give logical regions;
//! opaque surfaces give their whole extent; premultiplied round trips turn 200 into 199.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g04_support::rect;
use hex_toolkit::color::{GdkRgba, RgbProfile};
use hex_toolkit::gdk_cairo::{
    GdkRasterContent, GdkRasterContext, GdkRasterError, GdkRasterServices, GdkRasterSurface,
    cairo_get_clip_rectangle, cairo_get_drawing_context, cairo_rectangle, cairo_region,
    cairo_region_create_from_surface, cairo_set_source_color, cairo_set_source_pixbuf,
    cairo_set_source_rgba, cairo_surface_create_from_pixbuf, pixbuf_get_from_surface,
};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::gdk_window::GdkWindowRegion;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::image::{ImagePixelChannels, ImagePixels};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_transform::VectorTransform;
use std::collections::BTreeSet;

fn dimensions(width: u32, height: u32) -> PixelDimensions {
    PixelDimensions::new(width, height).unwrap()
}

fn surface(width: u32, height: u32, content: GdkRasterContent) -> GdkRasterSurface {
    GdkRasterSurface::allocate(
        dimensions(width, height),
        ScaleFactor::default(),
        RgbProfile::Srgb,
        content,
    )
    .unwrap()
}

fn rectangle(x: i32, y: i32, width: i32, height: i32) -> GdkRectangle {
    GdkRectangle {
        x,
        y,
        width,
        height,
    }
}

/// The probe's 6x4 alpha pattern: column 0 alpha 127, 1 alpha 128, 2 opaque, 3 alpha 200 in the
/// top two rows, the rest transparent.
fn alpha_pixels() -> CpuSurface {
    let mut pixels = CpuSurface::new(dimensions(6, 4), RgbaPixel::TRANSPARENT).unwrap();
    for y in 0..4 {
        for x in 0..6 {
            let alpha = match (x, y) {
                (0, _) => 127,
                (1, _) => 128,
                (2, _) => 255,
                (3, 0..=1) => 200,
                _ => 0,
            };
            pixels
                .set_pixel(x, y, RgbaPixel::new(0, 0, 0, alpha))
                .unwrap();
        }
    }
    pixels
}

fn covered(region: &GdkWindowRegion) -> BTreeSet<(i64, i64)> {
    region
        .rectangles()
        .iter()
        .flat_map(|rectangle| {
            (rectangle.y()..rectangle.bottom())
                .flat_map(move |y| (rectangle.x()..rectangle.right()).map(move |x| (x, y)))
        })
        .collect()
}

fn cells(rectangles: &[(i64, i64, u32, u32)]) -> BTreeSet<(i64, i64)> {
    let region = GdkWindowRegion::new(
        rectangles
            .iter()
            .map(|(x, y, width, height)| rect(*x, *y, *width, *height)),
    );
    covered(&region)
}

fn pixbuf(pixels: &[RgbaPixel], width: u32, alpha: bool) -> ImagePixels {
    let height = pixels.len() as u32 / width;
    let mut surface = CpuSurface::new(dimensions(width, height), RgbaPixel::TRANSPARENT).unwrap();
    for (index, pixel) in pixels.iter().enumerate() {
        let index = index as u32;
        surface
            .set_pixel(index % width, index / width, *pixel)
            .unwrap();
    }
    let channels = if alpha {
        ImagePixelChannels::Rgba
    } else {
        ImagePixelChannels::Rgb
    };
    ImagePixels::new_with_channels(surface, RgbProfile::Srgb, channels).unwrap()
}

#[test]
fn image_contexts_report_user_space_clip_rectangles_rounded_outward() {
    let target = surface(6, 4, GdkRasterContent::ColorAlpha);
    let context = GdkRasterContext::new(&target).unwrap();
    assert!(cairo_get_drawing_context(&context).is_none(), "no frame");
    assert_eq!(
        cairo_get_clip_rectangle(&context).unwrap(),
        Some(rectangle(0, 0, 6, 4))
    );
    context
        .set_transform(VectorTransform::scaling(2.0, 2.0).unwrap())
        .unwrap();
    assert_eq!(
        cairo_get_clip_rectangle(&context).unwrap(),
        Some(rectangle(0, 0, 3, 2)),
        "user space under scale 2"
    );
    // Half-pixel translation rounds outward on both sides.
    context
        .set_transform(VectorTransform::translation(0.5, 0.0).unwrap())
        .unwrap();
    assert_eq!(
        cairo_get_clip_rectangle(&context).unwrap(),
        Some(rectangle(-1, 0, 7, 4))
    );
    context.set_transform(VectorTransform::IDENTITY).unwrap();
    context.save().unwrap();
    context
        .clip_device_region(&GdkWindowRegion::new([rect(1, 1, 3, 2)]))
        .unwrap();
    assert_eq!(
        cairo_get_clip_rectangle(&context).unwrap(),
        Some(rectangle(1, 1, 3, 2))
    );
    // A clip outside the surface: no rectangle (GTK returns FALSE).
    context
        .clip_device_region(&GdkWindowRegion::new([rect(10, 10, 2, 2)]))
        .unwrap();
    assert_eq!(cairo_get_clip_rectangle(&context).unwrap(), None);
    context.restore().unwrap();
    assert_eq!(
        cairo_get_clip_rectangle(&context).unwrap(),
        Some(rectangle(0, 0, 6, 4)),
        "restore brings the clip back"
    );
    assert!(context.restore().is_err(), "nothing left to restore");
    assert!(context.is_valid(), "image contexts never expire");
}

#[test]
fn regions_from_surfaces_take_pixels_of_at_least_half_alpha() {
    let plain = GdkRasterSurface::new(
        alpha_pixels(),
        ScaleFactor::default(),
        [0.0; 2],
        RgbProfile::Srgb,
    )
    .unwrap();
    let region = cairo_region_create_from_surface(&plain).unwrap();
    assert_eq!(covered(&region), cells(&[(1, 0, 3, 2), (1, 2, 2, 2)]));
    // The device offset moves the region (GTK: offset 2,1 gives [-1,-1 3x2] [-1,1 2x2]).
    let offset = GdkRasterSurface::new(
        alpha_pixels(),
        ScaleFactor::default(),
        [2.0, 1.0],
        RgbProfile::Srgb,
    )
    .unwrap();
    let region = cairo_region_create_from_surface(&offset).unwrap();
    assert_eq!(covered(&region), cells(&[(-1, -1, 3, 2), (-1, 1, 2, 2)]));
    // Device scale 2: logical pixels (GTK: only [1,0 1x1]).
    let scaled = GdkRasterSurface::new(
        alpha_pixels(),
        ScaleFactor::new(2, 1).unwrap(),
        [0.0; 2],
        RgbProfile::Srgb,
    )
    .unwrap();
    let region = cairo_region_create_from_surface(&scaled).unwrap();
    assert_eq!(covered(&region), cells(&[(1, 0, 1, 1)]));
    // An opaque surface is its whole extent; a transparent one is empty.
    let opaque = surface(5, 3, GdkRasterContent::Color);
    let region = cairo_region_create_from_surface(&opaque).unwrap();
    assert_eq!(covered(&region), cells(&[(0, 0, 5, 3)]));
    let clear = surface(5, 3, GdkRasterContent::ColorAlpha);
    assert!(cairo_region_create_from_surface(&clear).unwrap().is_empty());
    // The surface keeps its pixels: a second call gives the same region.
    let again = cairo_region_create_from_surface(&plain).unwrap();
    assert_eq!(covered(&again), cells(&[(1, 0, 3, 2), (1, 2, 2, 2)]));
    drop(plain);
    assert_eq!(
        covered(&again).len(),
        10,
        "the region is independent of the surface"
    );
}

#[test]
fn pixbuf_surfaces_round_trip_through_premultiplied_alpha() {
    let source = pixbuf(
        &[
            RgbaPixel::new(200, 100, 50, 128),
            RgbaPixel::new(10, 20, 30, 0),
        ],
        2,
        true,
    );
    let surface = cairo_surface_create_from_pixbuf(&source, 0, None).unwrap();
    assert_eq!(
        surface.device_scale(),
        ScaleFactor::default(),
        "scale 0: 1 here"
    );
    assert_eq!(surface.content(), GdkRasterContent::ColorAlpha);
    assert_eq!(surface.dimensions(), dimensions(2, 1));
    let back = pixbuf_get_from_surface(&surface, 0, 0, 2, 1).unwrap();
    assert!(back.has_alpha());
    assert_eq!(
        back.surface().pixel(0, 0),
        Some(RgbaPixel::new(199, 100, 50, 128))
    );
    assert_eq!(back.surface().pixel(1, 0), Some(RgbaPixel::TRANSPARENT));
    // Explicit scales; negative ones are refused.
    let tripled = cairo_surface_create_from_pixbuf(&source, 3, None).unwrap();
    assert_eq!(tripled.device_scale(), ScaleFactor::new(3, 1).unwrap());
    assert_eq!(
        tripled.dimensions(),
        dimensions(2, 1),
        "pixels are not resampled"
    );
    assert!(matches!(
        cairo_surface_create_from_pixbuf(&source, -1, None),
        Err(GdkRasterError::InvalidScale)
    ));
    // An RGB pixbuf gives an opaque surface and an RGB pixbuf back.
    let opaque = pixbuf(&[RgbaPixel::new(1, 2, 3, 255); 4], 2, false);
    let surface = cairo_surface_create_from_pixbuf(&opaque, 1, None).unwrap();
    assert_eq!(surface.content(), GdkRasterContent::Color);
    let back = pixbuf_get_from_surface(&surface, 0, 0, 2, 2).unwrap();
    assert!(!back.has_alpha());
    assert_eq!(
        back.surface().pixel(1, 1),
        Some(RgbaPixel::new(1, 2, 3, 255))
    );
    // Sub-rectangles copy from their origin; empty or outside ones are refused.
    let sub = pixbuf_get_from_surface(&surface, 1, 1, 1, 1).unwrap();
    assert_eq!(sub.dimensions(), dimensions(1, 1));
    for (x, y, width, height) in [(0, 0, 0, 1), (0, 0, 1, -1)] {
        assert!(matches!(
            pixbuf_get_from_surface(&surface, x, y, width, height),
            Err(GdkRasterError::InvalidSize)
        ));
    }
    assert!(pixbuf_get_from_surface(&surface, 1, 1, 2, 2).is_err());
    assert!(pixbuf_get_from_surface(&surface, -1, 0, 1, 1).is_err());
    // An alpha-only surface reads back as black with its alpha.
    let alpha_only = GdkRasterSurface::new_with_content(
        alpha_pixels(),
        ScaleFactor::default(),
        [0.0; 2],
        RgbProfile::Srgb,
        GdkRasterContent::Alpha,
    )
    .unwrap();
    let back = pixbuf_get_from_surface(&alpha_only, 0, 0, 6, 4).unwrap();
    assert!(back.has_alpha());
    assert_eq!(
        back.surface().pixel(2, 0),
        Some(RgbaPixel::new(0, 0, 0, 255))
    );
    assert_eq!(back.surface().pixel(5, 3), Some(RgbaPixel::TRANSPARENT));
}

#[test]
fn surfaces_for_windows_take_the_window_scale_and_refuse_destroyed_windows() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let source = pixbuf(&[RgbaPixel::WHITE; 4], 2, true);
    let window = session.toplevel(0, 0, 20, 20);
    let surface = cairo_surface_create_from_pixbuf(&source, 0, Some(&window)).unwrap();
    assert_eq!(surface.device_scale(), window.get_scale_factor());
    let services = GdkRasterServices::new(&session.manager);
    let default = services
        .cairo_surface_create_from_pixbuf(&source, 0, None)
        .unwrap();
    assert_eq!(
        default.device_scale(),
        session.display.get_default_screen().get_root_scale_factor()
    );
    let explicit = services
        .cairo_surface_create_from_pixbuf(&source, 2, Some(&window))
        .unwrap();
    assert_eq!(explicit.device_scale(), ScaleFactor::new(2, 1).unwrap());
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        cairo_surface_create_from_pixbuf(&source, 1, Some(&window)),
        Err(GdkRasterError::InvalidContext)
    ));
    // Without a default display the default-screen scale is unavailable.
    session.display.close();
    assert!(matches!(
        services.cairo_surface_create_from_pixbuf(&source, 0, None),
        Err(GdkRasterError::MissingDefaultDisplay)
    ));
    assert!(
        services
            .cairo_surface_create_from_pixbuf(&source, 1, None)
            .is_ok()
    );
    assert_eq!(
        surface.dimensions(),
        dimensions(2, 2),
        "made surfaces survive"
    );
}

#[test]
fn rgba_color_and_pixbuf_sources_paint_like_gdk() {
    let target = surface(4, 2, GdkRasterContent::ColorAlpha);
    let context = GdkRasterContext::new(&target).unwrap();
    // gdk_cairo_set_source_pixbuf at x = 1: the pixbuf's straight pixels, premultiplied once.
    let source = pixbuf(
        &[
            RgbaPixel::new(200, 100, 50, 128),
            RgbaPixel::new(10, 20, 30, 0),
        ],
        2,
        true,
    );
    cairo_set_source_pixbuf(&context, &source, 1.0, 0.0).unwrap();
    context.paint().unwrap();
    let painted = pixbuf_get_from_surface(&target, 0, 0, 4, 1).unwrap();
    assert_eq!(painted.surface().pixel(0, 0), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(
        painted.surface().pixel(1, 0),
        Some(RgbaPixel::new(199, 100, 50, 128))
    );
    assert_eq!(painted.surface().pixel(2, 0), Some(RgbaPixel::TRANSPARENT));
    // RGBA channels clamp (GTK: 2,-1,0.5,0.5 becomes 1,0,0.5,0.5).
    let wild = GdkRgba::new(2.0, -1.0, 0.5, 0.5);
    let opaque = surface(1, 1, GdkRasterContent::Color);
    let solid = GdkRasterContext::new(&opaque).unwrap();
    cairo_set_source_rgba(&solid, &GdkRgba::new(2.0, -1.0, 0.5, 1.0)).unwrap();
    solid.paint().unwrap();
    let pixel = pixbuf_get_from_surface(&opaque, 0, 0, 1, 1).unwrap();
    assert_eq!(
        pixel.surface().pixel(0, 0),
        Some(RgbaPixel::new(255, 0, 128, 255))
    );
    cairo_set_source_rgba(&context, &wild).unwrap();
    assert!(matches!(
        cairo_set_source_rgba(&context, &GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0)),
        Err(GdkRasterError::NonFinite)
    ));
    // GdkColor: 16-bit channels, always opaque (GTK: 0x8000 gives 0.500008).
    let color = GdkColor {
        pixel: 99,
        red: 0xffff,
        green: 0x8000,
        blue: 0,
    };
    cairo_set_source_color(&solid, &color).unwrap();
    solid.paint().unwrap();
    let pixel = pixbuf_get_from_surface(&opaque, 0, 0, 1, 1).unwrap();
    assert_eq!(
        pixel.surface().pixel(0, 0),
        Some(RgbaPixel::new(255, 128, 0, 255))
    );
}

#[test]
fn rectangle_and_region_paths_cover_exactly_their_cells() {
    let target = surface(5, 3, GdkRasterContent::ColorAlpha);
    let context = GdkRasterContext::new(&target).unwrap();
    // gdk_cairo_rectangle adds one closed rectangle (GTK path extents 1 1 3 2).
    cairo_rectangle(&context, &rectangle(1, 1, 2, 1)).unwrap();
    let bounds = context.device_path().unwrap().control_bounds().unwrap();
    assert_eq!((bounds.minimum().x(), bounds.minimum().y()), (1.0, 1.0));
    assert_eq!((bounds.maximum().x(), bounds.maximum().y()), (3.0, 2.0));
    cairo_set_source_rgba(&context, &GdkRgba::new(1.0, 0.0, 0.0, 1.0)).unwrap();
    assert_eq!(context.fill().unwrap(), 2, "two pixels");
    assert!(
        context.device_path().unwrap().commands().is_empty(),
        "fill consumes the path"
    );
    // gdk_cairo_region adds every rectangle (GTK: 20 path elements, extents 0 0 5 3).
    let region = GdkWindowRegion::new([rect(0, 0, 1, 1), rect(3, 1, 2, 2)]);
    cairo_region(&context, &region).unwrap();
    let path = context.device_path().unwrap();
    assert_eq!(
        path.commands().len(),
        10,
        "move, three lines and close per rectangle"
    );
    let bounds = path.control_bounds().unwrap();
    assert_eq!((bounds.maximum().x(), bounds.maximum().y()), (5.0, 3.0));
    cairo_set_source_rgba(&context, &GdkRgba::new(0.0, 0.0, 1.0, 1.0)).unwrap();
    assert_eq!(context.fill_preserve().unwrap(), 5);
    assert!(!context.device_path().unwrap().commands().is_empty());
    let pixels = pixbuf_get_from_surface(&target, 0, 0, 5, 3).unwrap();
    assert_eq!(
        pixels.surface().pixel(0, 0),
        Some(RgbaPixel::new(0, 0, 255, 255))
    );
    assert_eq!(
        pixels.surface().pixel(1, 1),
        Some(RgbaPixel::new(255, 0, 0, 255))
    );
    assert_eq!(
        pixels.surface().pixel(4, 2),
        Some(RgbaPixel::new(0, 0, 255, 255))
    );
    assert_eq!(pixels.surface().pixel(0, 2), Some(RgbaPixel::TRANSPARENT));
    // Empty inputs add nothing; under a transform the path follows user space.
    context.new_path().unwrap();
    cairo_region(&context, &GdkWindowRegion::default()).unwrap();
    assert!(context.device_path().unwrap().commands().is_empty());
    context
        .set_transform(VectorTransform::scaling(2.0, 2.0).unwrap())
        .unwrap();
    cairo_rectangle(&context, &rectangle(0, 0, 1, 1)).unwrap();
    let bounds = context.device_path().unwrap().control_bounds().unwrap();
    assert_eq!((bounds.maximum().x(), bounds.maximum().y()), (2.0, 2.0));
    // A negative extent is a reversed rectangle, still a valid path.
    context.new_path().unwrap();
    cairo_rectangle(&context, &rectangle(2, 1, -1, -1)).unwrap();
    assert_eq!(context.device_path().unwrap().commands().len(), 5);
}
