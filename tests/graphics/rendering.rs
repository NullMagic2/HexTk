//! Module: hex_toolkit.tests.rendering
//! Purpose: Independently verify public geometry and CPU raster contracts.
//! Created: 2026-10-05
//! Architecture: Public APIs use pixel fixtures, independent alpha math and conservation checks.

use hex_toolkit::geometry::{GeometryError, MAX_PIXEL_DIMENSION, PixelDimensions, PixelRect};
use hex_toolkit::surface::{CpuSurface, MAX_SURFACE_PIXELS, RgbaPixel, SurfaceError};

const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);

fn rectangle(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

fn surface(width: u32, height: u32, initial: RgbaPixel) -> CpuSurface {
    CpuSurface::new(PixelDimensions::new(width, height).unwrap(), initial).unwrap()
}

#[test]
fn dimensions_reject_empty_and_oversized_inputs() {
    assert_eq!(PixelDimensions::new(0, 1), Err(GeometryError::EmptyDimensions));
    assert_eq!(PixelDimensions::new(1, 0), Err(GeometryError::EmptyDimensions));
    assert_eq!(PixelDimensions::new(u32::MAX, 1), Err(GeometryError::DimensionTooLarge));
    assert_eq!(PixelDimensions::new(1, MAX_PIXEL_DIMENSION + 1), Err(GeometryError::DimensionTooLarge));
    let dimensions = PixelDimensions::new(MAX_PIXEL_DIMENSION, MAX_PIXEL_DIMENSION).unwrap();
    assert_eq!(dimensions.pixel_count(), u64::from(MAX_PIXEL_DIMENSION).pow(2));
    assert_eq!(dimensions.bounds(), rectangle(0, 0, MAX_PIXEL_DIMENSION, MAX_PIXEL_DIMENSION));
}

#[test]
fn rectangle_endpoints_and_translation_reject_overflow() {
    assert_eq!(PixelRect::new(i64::MAX, 0, 1, 0), Err(GeometryError::CoordinateOverflow));
    assert_eq!(PixelRect::new(0, i64::MAX, 0, 1), Err(GeometryError::CoordinateOverflow));
    let edge = rectangle(i64::MAX - 1, i64::MIN, 1, 1);
    assert_eq!(edge.right(), i64::MAX);
    assert_eq!(edge.translated(1, 0), Err(GeometryError::CoordinateOverflow));
    assert_eq!(edge.translated(0, -1), Err(GeometryError::CoordinateOverflow));
    assert_eq!(rectangle(2, 3, 4, 5).translated(-3, 4).unwrap(), rectangle(-1, 7, 4, 5));
}

#[test]
fn intersections_are_half_open_and_allow_empty_geometry() {
    let bounds = rectangle(0, 0, 4, 3);
    assert_eq!(bounds.intersection(rectangle(-2, -1, 4, 3)), Some(rectangle(0, 0, 2, 2)));
    assert_eq!(bounds.intersection(rectangle(4, 0, 1, 1)), None);
    assert_eq!(bounds.intersection(rectangle(0, 3, 1, 1)), None);
    assert_eq!(bounds.intersection(rectangle(1, 1, 0, 2)), None);
    assert!(rectangle(i64::MAX, i64::MIN, 0, 0).is_empty());
    assert_eq!(bounds.intersection(rectangle(i64::MIN, i64::MIN, u32::MAX, u32::MAX)), None);
    let low = rectangle(i64::MIN, i64::MIN, u32::MAX, u32::MAX);
    let high = rectangle(i64::MAX - i64::from(u32::MAX), 0, u32::MAX, 1);
    assert_eq!(low.intersection(low), Some(low));
    assert_eq!(high.intersection(high), Some(high));
    assert_eq!(low.intersection(high), None);
}

#[test]
fn surface_initialization_and_direct_access_preserve_storage() {
    let mut image = surface(3, 2, BLUE);
    assert_eq!(image.dimensions(), PixelDimensions::new(3, 2).unwrap());
    assert_eq!(image.pixels(), &[BLUE; 6]);
    image.set_pixel(2, 1, RED).unwrap();
    assert_eq!(image.pixels(), &[BLUE, BLUE, BLUE, BLUE, BLUE, RED]);
    let saved = image.pixels().to_vec();
    assert_eq!(image.set_pixel(3, 0, GREEN), Err(SurfaceError::OutOfBounds));
    assert_eq!(image.set_pixel(0, u32::MAX, GREEN), Err(SurfaceError::OutOfBounds));
    assert_eq!(image.pixel(u32::MAX, 0), None);
    assert_eq!(image.pixels(), saved);
}

#[test]
fn allocation_policy_rejects_excess_area_before_allocating() {
    // A 4096-square surface exactly reaches the policy limit; adding one column
    // exceeds it while both side lengths remain valid geometry.
    const POLICY_SIDE: u32 = 4096;
    assert_eq!(u64::from(POLICY_SIDE).pow(2), MAX_SURFACE_PIXELS);
    let excess = PixelDimensions::new(POLICY_SIDE + 1, POLICY_SIDE).unwrap();
    assert!(matches!(CpuSurface::new(excess, RED), Err(SurfaceError::PixelLimitExceeded)));
    let maximum_sides = PixelDimensions::new(MAX_PIXEL_DIMENSION, MAX_PIXEL_DIMENSION).unwrap();
    assert!(matches!(CpuSurface::new(maximum_sides, RED), Err(SurfaceError::PixelLimitExceeded)));
    // Real allocator exhaustion is deliberately not forced in the test process.
}

#[test]
fn clipped_fill_changes_only_the_intersection() {
    let mut image = surface(4, 3, BLUE);
    assert_eq!(image.fill_rect(rectangle(-1, -1, 3, 3), RED), 4);
    assert_eq!(image.pixels(), &[
        RED, RED, BLUE, BLUE,
        RED, RED, BLUE, BLUE,
        BLUE, BLUE, BLUE, BLUE,
    ]);
    assert_eq!(image.fill_rect(rectangle(3, 2, u32::MAX, u32::MAX), GREEN), 1);
    assert_eq!(image.pixel(3, 2), Some(GREEN));
    assert_eq!(image.pixel(2, 2), Some(BLUE));
}

#[test]
fn disjoint_and_empty_fills_preserve_all_pixels() {
    let mut image = surface(2, 2, BLUE);
    let saved = image.pixels().to_vec();
    for outside in [
        rectangle(i64::MIN, 0, u32::MAX, 1),
        rectangle(i64::MAX - 1, 0, 1, 1),
        rectangle(0, 0, 0, 1),
        rectangle(2, 0, 1, 1),
    ] {
        assert_eq!(image.fill_rect(outside, RED), 0);
    }
    assert_eq!(image.pixels(), saved);
}

#[test]
fn transparent_fill_replaces_and_transparent_composite_preserves() {
    let mut image = surface(2, 1, RED);
    assert_eq!(image.composite_rect(rectangle(0, 0, 2, 1), RgbaPixel::TRANSPARENT), 2);
    assert_eq!(image.pixels(), &[RED, RED]);
    assert_eq!(image.fill_rect(rectangle(0, 0, 1, 1), RgbaPixel::TRANSPARENT), 1);
    assert_eq!(image.pixels(), &[RgbaPixel::TRANSPARENT, RED]);
}

#[test]
fn source_over_respects_transparent_and_opaque_identities() {
    let hidden_destination = RgbaPixel::new(11, 22, 33, 0);
    let hidden_source = RgbaPixel::new(77, 88, 99, 0);
    assert_eq!(hidden_source.source_over(hidden_destination), hidden_destination);
    assert_eq!(hidden_source.source_over(BLUE), BLUE);
    assert_eq!(RED.source_over(BLUE), RED);
    let translucent = RgbaPixel::new(19, 127, 241, 83);
    assert_eq!(translucent.source_over(hidden_destination), translucent);
}

#[test]
fn source_over_matches_known_straight_alpha_results() {
    let half_red = RgbaPixel::new(255, 0, 0, 128);
    let half_green = RgbaPixel::new(0, 255, 0, 128);
    assert_eq!(half_red.source_over(BLUE), RgbaPixel::new(128, 0, 127, 255));
    assert_eq!(half_green.source_over(half_red), RgbaPixel::new(85, 170, 0, 192));
    assert_ne!(half_red.source_over(BLUE), BLUE.source_over(half_red));
}

#[test]
fn source_over_agrees_with_independent_fractional_reference() {
    const ALPHA_SAMPLES: [u8; 10] = [0, 1, 2, 31, 63, 127, 128, 191, 254, 255];
    const CHANNEL_FIXTURES: [(u8, u8); 5] = [(0, 255), (255, 0), (13, 197), (97, 97), (254, 1)];
    for source_alpha in ALPHA_SAMPLES {
        for destination_alpha in ALPHA_SAMPLES {
            let source_fraction = f64::from(source_alpha) / 255.0;
            let destination_fraction = f64::from(destination_alpha) / 255.0;
            let combined_fraction = source_fraction + destination_fraction * (1.0 - source_fraction);
            for (source_channel, destination_channel) in CHANNEL_FIXTURES {
                let source = RgbaPixel::new(source_channel, source_channel, source_channel, source_alpha);
                let destination = RgbaPixel::new(destination_channel, destination_channel, destination_channel, destination_alpha);
                let result = source.source_over(destination);
                let expected_channel = if combined_fraction == 0.0 {
                    destination_channel
                } else {
                    ((f64::from(source_channel) * source_fraction
                        + f64::from(destination_channel) * destination_fraction * (1.0 - source_fraction))
                        / combined_fraction).round() as u8
                };
                // Floating-point evaluation can move an exact half across the
                // rounding boundary; integer results must stay within one unit.
                assert!(result.red.abs_diff(expected_channel) <= 1);
                assert_eq!(result.red, result.green);
                assert_eq!(result.green, result.blue);
                assert!(result.alpha.abs_diff((combined_fraction * 255.0).round() as u8) <= 1);
            }
        }
    }
}

#[test]
fn source_over_conserves_equal_colors_and_never_reduces_opacity() {
    const SHARED_COLOR: (u8, u8, u8) = (23, 107, 231);
    for source_alpha in u8::MIN..=u8::MAX {
        for destination_alpha in u8::MIN..=u8::MAX {
            let source = RgbaPixel::new(SHARED_COLOR.0, SHARED_COLOR.1, SHARED_COLOR.2, source_alpha);
            let destination = RgbaPixel::new(SHARED_COLOR.0, SHARED_COLOR.1, SHARED_COLOR.2, destination_alpha);
            let result = source.source_over(destination);
            assert_eq!((result.red, result.green, result.blue), SHARED_COLOR);
            assert!(result.alpha >= source_alpha);
            assert!(result.alpha >= destination_alpha);
        }
    }
}

#[test]
fn composite_rectangle_obeys_clipping_and_known_pixel_math() {
    let mut image = surface(3, 2, BLUE);
    let half_red = RgbaPixel::new(255, 0, 0, 128);
    let expected = RgbaPixel::new(128, 0, 127, 255);
    assert_eq!(image.composite_rect(rectangle(1, -1, 5, 2), half_red), 2);
    assert_eq!(image.pixels(), &[BLUE, expected, expected, BLUE, BLUE, BLUE]);
}

#[test]
fn blit_preserves_mapping_when_source_top_and_left_are_clipped() {
    let mut source = surface(2, 2, BLUE);
    source.set_pixel(0, 0, RED).unwrap();
    source.set_pixel(1, 0, GREEN).unwrap();
    source.set_pixel(1, 1, RgbaPixel::WHITE).unwrap();
    let original_source = source.pixels().to_vec();
    let mut target = surface(4, 3, RgbaPixel::BLACK);
    assert_eq!(target.blit(&source, rectangle(-1, -1, 3, 3), 0, 0), Ok(4));
    assert_eq!(target.pixels(), &[
        RgbaPixel::BLACK, RgbaPixel::BLACK, RgbaPixel::BLACK, RgbaPixel::BLACK,
        RgbaPixel::BLACK, RED, GREEN, RgbaPixel::BLACK,
        RgbaPixel::BLACK, BLUE, RgbaPixel::WHITE, RgbaPixel::BLACK,
    ]);
    assert_eq!(source.pixels(), original_source);
}

#[test]
fn blit_preserves_mapping_when_destination_is_clipped() {
    let mut source = surface(3, 2, RED);
    source.set_pixel(1, 0, GREEN).unwrap();
    source.set_pixel(2, 0, BLUE).unwrap();
    source.set_pixel(1, 1, RgbaPixel::WHITE).unwrap();
    source.set_pixel(2, 1, RgbaPixel::BLACK).unwrap();
    let mut target = surface(2, 1, RgbaPixel::TRANSPARENT);
    assert_eq!(target.blit(&source, rectangle(0, 0, 3, 2), -1, -1), Ok(2));
    assert_eq!(target.pixels(), &[RgbaPixel::WHITE, RgbaPixel::BLACK]);
}

#[test]
fn blit_clips_source_and_destination_right_and_bottom_edges() {
    let mut source = surface(3, 3, RED);
    source.set_pixel(1, 1, GREEN).unwrap();
    source.set_pixel(2, 1, BLUE).unwrap();
    source.set_pixel(1, 2, RgbaPixel::WHITE).unwrap();
    let mut target = surface(3, 3, RgbaPixel::BLACK);
    assert_eq!(target.blit(&source, rectangle(1, 1, 7, 7), 2, 2), Ok(1));
    assert_eq!(target.pixels(), &[
        RgbaPixel::BLACK, RgbaPixel::BLACK, RgbaPixel::BLACK,
        RgbaPixel::BLACK, RgbaPixel::BLACK, RgbaPixel::BLACK,
        RgbaPixel::BLACK, RgbaPixel::BLACK, GREEN,
    ]);
}

#[test]
fn blit_uses_source_over_and_conserves_unvisited_pixels() {
    let source = surface(1, 1, RgbaPixel::new(255, 0, 0, 128));
    let mut target = surface(3, 1, BLUE);
    assert_eq!(target.blit(&source, rectangle(0, 0, 1, 1), 1, 0), Ok(1));
    assert_eq!(target.pixels(), &[BLUE, RgbaPixel::new(128, 0, 127, 255), BLUE]);
    let transparent = surface(3, 1, RgbaPixel::new(255, 127, 63, 0));
    let saved = target.pixels().to_vec();
    assert_eq!(target.blit(&transparent, rectangle(0, 0, 3, 1), 0, 0), Ok(3));
    assert_eq!(target.pixels(), saved);
}

#[test]
fn blit_overflow_errors_are_atomic_and_disjoint_inputs_are_noops() {
    let source = surface(2, 2, RED);
    let mut target = surface(2, 2, BLUE);
    let saved = target.pixels().to_vec();
    assert_eq!(target.blit(&source, rectangle(0, 0, 2, 2), i64::MAX, 0),
        Err(SurfaceError::Geometry(GeometryError::CoordinateOverflow)));
    assert_eq!(target.blit(&source, rectangle(-1, 0, 2, 2), i64::MAX, 0),
        Err(SurfaceError::Geometry(GeometryError::CoordinateOverflow)));
    assert_eq!(target.blit(&source, rectangle(0, 0, 2, 2), i64::MIN, i64::MIN), Ok(0));
    assert_eq!(target.blit(&source, rectangle(5, 5, 1, 1), i64::MAX, i64::MAX), Ok(0));
    assert_eq!(target.pixels(), saved);
}
