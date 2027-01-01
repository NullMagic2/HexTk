//! Raster checks for clipping, compositing, fractional damage and pooled fills.
use hex_toolkit::{CpuSurface, PixelDimensions, PixelRect, ProfiledColor, RgbProfile, RgbaPixel, ScaleFactor};
use hex_toolkit::renderer::{FillMode, RenderFill, RenderSettings, Renderer};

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
fn blit_wide_rows_match_individual_source_over_at_partial_edges() {
    // One solid scanline, one transparent and one with spans and a short tail.
    const WIDTH: u32 = 137;
    let mut source = surface(WIDTH, 3, GREEN);
    for x in 0..WIDTH {
        source.set_pixel(x, 1, RgbaPixel::new(10, 20, 30, 0)).unwrap();
        let alpha = match x {
            0..=48 => 0,
            49..=113 => u8::MAX,
            _ => 127,
        };
        source.set_pixel(x, 2, RgbaPixel::new(50, 60, 70, alpha)).unwrap();
    }
    let background = RgbaPixel::new(11, 45, 93, 192);
    let mut target = surface(WIDTH, 3, background);
    target.blit(&source, source.dimensions().bounds(), 0, 0).unwrap();
    for (actual, pixel) in target.pixels().iter().zip(source.pixels()) {
        assert_eq!(*actual, pixel.source_over(background));
    }
}

#[test]
fn fractional_damage_covers_pixels_and_keeps_empty_axes_empty() {
    let scale = ScaleFactor::new(5, 4).unwrap();
    assert_eq!(scale.damage_rect(rectangle(-1, -1, 1, 1)).unwrap(), rectangle(-2, -2, 2, 2));
    let empty = scale.damage_rect(rectangle(-1, -1, 0, 0)).unwrap();
    assert_eq!((empty.width(), empty.height()), (0, 0));
}

#[test]
fn cpu_fill_uses_one_worker_for_small_frames_and_bounded_parallelism_for_large_frames() {
    let renderer = Renderer::software();
    let background = ProfiledColor::new([0., 0., 0.], 1., RgbProfile::Srgb).unwrap();
    let fill = RenderFill {
        rectangle: rectangle(20, 20, 200, 480),
        color: ProfiledColor::new([1., 0., 0.], 1., RgbProfile::Srgb).unwrap(),
        mode: FillMode::SourceOver,
    };
    for (side, workers) in [(256, 1), (512, hex_toolkit::cpu_pool_workers().min(4))] {
        let dims = PixelDimensions::new(side, side).unwrap();
        let frame = renderer.render(dims, background, &[fill], RenderSettings::default()).unwrap();
        assert_eq!(frame.report.workers, workers);
        for y in 0..side {
            assert_eq!(frame.surface.pixel(19, y), Some(RgbaPixel::BLACK));
            let expected = if (20..500).contains(&y) { RED } else { RgbaPixel::BLACK };
            assert_eq!(frame.surface.pixel(20, y), Some(expected));
        }
    }
}
