//! Module: hex_toolkit::tests::color_scaling
//! Purpose: Independently verify profile transforms, linear blending and edge rounding.
//! Created: 2026-10-05
//! Architecture: Public profile/scale APIs use independent colorimetric and rational fixtures.

use hex_toolkit::{ColorError, PixelRect, ProfiledColor, RgbProfile, RgbaPixel,
    ScaleFactor, ScalingError};

const TOLERANCE: f64 = 1e-9;
const SUBNORMAL_ALPHA: f64 = f64::from_bits(1);
const FRACTIONAL_ALPHA: f64 = 0.5;
const MID_GRAY: f64 = 0.5;
const EXPECTED_LINEAR_BLEND: f64 = 0.7353569830524495;
const SRGB_RED_IN_P3: [f64; 3] = [0.9174875573251657, 0.20028680774084695, 0.1385605912111141];
const NEGATIVE_CHANNEL: f64 = -0.01;
const EXCESS_CHANNEL: f64 = 1.01;
const BYTE_LIMIT: u16 = u8::MAX as u16;
const TEST_EXTENT: u32 = 7;
const EXTREME_SCALE: u32 = u32::MAX;
const TEST_EDGE_RADIUS: i64 = 100;
const TEST_RATIO_LIMIT: u32 = 9;
const HALF_RATIO: u32 = 2;
const QUARTER_NUMERATOR: u32 = 5;
const QUARTER_DENOMINATOR: u32 = 4;
const LOGICAL_EDGE: i64 = 10;
const PHYSICAL_EDGE: i64 = 15;

fn color(channels: [f64; 3], alpha: f64, profile: RgbProfile) -> ProfiledColor {
    ProfiledColor::new(channels, alpha, profile).unwrap()
}

fn close(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < TOLERANCE, "{actual} vs {expected}");
    }
}

#[test]
fn profile_inputs_reject_nonfinite_or_out_of_range_values() {
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, NEGATIVE_CHANNEL, EXCESS_CHANNEL] {
        assert_eq!(ProfiledColor::new([invalid, 0.0, 1.0], 1.0, RgbProfile::Srgb), Err(ColorError));
        assert_eq!(ProfiledColor::new([0.0, 0.0, 1.0], invalid, RgbProfile::Srgb), Err(ColorError));
    }
}

#[test]
fn same_profile_preserves_encoded_channels_and_alpha_exactly() {
    for profile in [RgbProfile::Srgb, RgbProfile::DisplayP3] {
        let original = color([MID_GRAY, 0.0, 1.0], FRACTIONAL_ALPHA, profile);
        let converted = original.convert(profile);
        assert_eq!(converted.color, original);
        assert!(!converted.gamut_clipped);
    }
    assert_eq!(RgbProfile::default(), RgbProfile::Srgb);
}

#[test]
fn srgb_red_matches_independent_display_p3_reference() {
    let converted = color([1.0, 0.0, 0.0], FRACTIONAL_ALPHA, RgbProfile::Srgb).convert(RgbProfile::DisplayP3);
    close(converted.color.channels(), SRGB_RED_IN_P3);
    assert_eq!(converted.color.alpha(), FRACTIONAL_ALPHA);
    assert_eq!(converted.color.profile(), RgbProfile::DisplayP3);
    assert!(!converted.gamut_clipped);
}

#[test]
fn profile_round_trips_preserve_in_gamut_colors_and_white() {
    for channels in [[0.0; 3], [1.0; 3], [MID_GRAY; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        let original = color(channels, FRACTIONAL_ALPHA, RgbProfile::Srgb);
        let wide = original.convert(RgbProfile::DisplayP3);
        let returned = wide.color.convert(RgbProfile::Srgb);
        close(returned.color.channels(), channels);
        assert_eq!(returned.color.alpha(), original.alpha());
        assert!(!wide.gamut_clipped);
        assert!(!returned.gamut_clipped);
    }
}

#[test]
fn wide_gamut_clipping_is_explicit_and_preserves_alpha() {
    let converted = color([1.0, 0.0, 0.0], FRACTIONAL_ALPHA, RgbProfile::DisplayP3).convert(RgbProfile::Srgb);
    assert!(converted.gamut_clipped);
    close(converted.color.channels(), [1.0, 0.0, 0.0]);
    assert_eq!(converted.color.alpha(), FRACTIONAL_ALPHA);
}

#[test]
fn linear_light_compositing_matches_independent_half_white_reference() {
    let white = color([1.0; 3], FRACTIONAL_ALPHA, RgbProfile::Srgb);
    let black = color([0.0; 3], 1.0, RgbProfile::Srgb);
    let result = white.source_over(black, RgbProfile::Srgb);
    close(result.color.channels(), [EXPECTED_LINEAR_BLEND; 3]);
    assert_eq!(result.color.alpha(), 1.0);
    assert!(!result.gamut_clipped);
}

#[test]
fn linear_compositing_preserves_transparent_and_opaque_identities() {
    let target = color([MID_GRAY; 3], FRACTIONAL_ALPHA, RgbProfile::Srgb);
    let invisible = color([1.0, 0.0, 0.0], 0.0, RgbProfile::DisplayP3);
    assert_eq!(invisible.source_over(target, RgbProfile::Srgb).color, target);
    let opaque = color([0.0, 1.0, 0.0], 1.0, RgbProfile::Srgb);
    assert_eq!(opaque.source_over(target, RgbProfile::Srgb).color, opaque);
}

#[test]
fn all_byte_channels_round_trip_without_quantization_drift() {
    for channel in 0..=BYTE_LIMIT {
        let value = channel as u8;
        let pixel = RgbaPixel::new(value, value, value, value);
        assert_eq!(ProfiledColor::from_pixel(pixel, RgbProfile::Srgb).to_pixel(), pixel);
    }
}

#[test]
fn subnormal_opacity_preserves_straight_color_over_transparent_destination() {
    let source = color([MID_GRAY; 3], SUBNORMAL_ALPHA, RgbProfile::Srgb);
    let destination = color([0.0; 3], 0.0, RgbProfile::Srgb);
    let result = source.source_over(destination, RgbProfile::Srgb);
    close(result.color.channels(), source.channels());
    assert_eq!(result.color.alpha(), SUBNORMAL_ALPHA);
    assert!(!result.gamut_clipped);
}

#[test]
fn rational_scales_reduce_and_reject_zero_components() {
    let scale = ScaleFactor::new(QUARTER_NUMERATOR * HALF_RATIO, QUARTER_DENOMINATOR * HALF_RATIO).unwrap();
    assert_eq!(scale, ScaleFactor::new(QUARTER_NUMERATOR, QUARTER_DENOMINATOR).unwrap());
    assert_eq!(scale.numerator(), QUARTER_NUMERATOR);
    assert_eq!(scale.denominator(), QUARTER_DENOMINATOR);
    assert_eq!(ScaleFactor::new(0, 1), Err(ScalingError::ZeroRatio));
    assert_eq!(ScaleFactor::new(1, 0), Err(ScalingError::ZeroRatio));
    assert_eq!(ScaleFactor::new(0, 0), Err(ScalingError::ZeroRatio));
}

#[test]
fn scale_identity_preserves_extreme_representable_edges() {
    let scale = ScaleFactor::default();
    assert_eq!(scale.snap_edge(i64::MIN), Ok(i64::MIN));
    assert_eq!(scale.snap_edge(i64::MAX), Ok(i64::MAX));
    let rect = PixelRect::new(i64::MIN, i64::MAX - i64::from(TEST_EXTENT), TEST_EXTENT, TEST_EXTENT).unwrap();
    assert_eq!(scale.snap_rect(rect), Ok(rect));
    assert_eq!(scale.damage_rect(rect), Ok(rect));
}

#[test]
fn signed_half_edges_round_toward_positive_infinity() {
    let scale = ScaleFactor::new(1, HALF_RATIO).unwrap();
    assert_eq!(scale.snap_edge(1), Ok(1));
    assert_eq!(scale.snap_edge(-1), Ok(0));
    assert_eq!(scale.snap_edge(LOGICAL_EDGE), Ok(LOGICAL_EDGE / i64::from(HALF_RATIO)));
}

#[test]
fn adjacent_fractional_edges_conserve_extent_without_gaps() {
    for numerator in 1..=TEST_RATIO_LIMIT {
        for denominator in 1..=TEST_RATIO_LIMIT {
            let scale = ScaleFactor::new(numerator, denominator).unwrap();
            for origin in -TEST_EDGE_RADIUS..TEST_EDGE_RADIUS {
                let left = scale.snap_rect(PixelRect::new(origin, 0, 1, 1).unwrap()).unwrap();
                let right = scale.snap_rect(PixelRect::new(origin + 1, 0, 1, 1).unwrap()).unwrap();
                assert_eq!(left.right(), right.x());
                assert_eq!(i64::from(left.width()) + i64::from(right.width()),
                    right.right() - left.x());
            }
        }
    }
}

#[test]
fn fractional_damage_covers_pixels_and_keeps_empty_axes_empty() {
    let scale = ScaleFactor::new(QUARTER_NUMERATOR, QUARTER_DENOMINATOR).unwrap();
    let rect = PixelRect::new(-1, -1, 1, 1).unwrap();
    let damage = scale.damage_rect(rect).unwrap();
    assert_eq!(damage, PixelRect::new(-2, -2, HALF_RATIO, HALF_RATIO).unwrap());
    let empty = scale.damage_rect(PixelRect::new(-1, -1, 0, 0).unwrap()).unwrap();
    assert_eq!(empty.width(), 0);
    assert_eq!(empty.height(), 0);
}

#[test]
fn scaling_overflow_is_rejected_without_mutating_input_geometry() {
    let scale = ScaleFactor::new(EXTREME_SCALE, 1).unwrap();
    assert_eq!(scale.snap_edge(i64::MAX), Err(ScalingError::GeometryOverflow));
    let rect = PixelRect::new(0, 0, EXTREME_SCALE, 1).unwrap();
    assert_eq!(scale.snap_rect(rect), Err(ScalingError::GeometryOverflow));
    assert_eq!(rect.width(), EXTREME_SCALE);
}

#[test]
fn input_inverse_uses_the_same_output_ratio() {
    let scale = ScaleFactor::new(QUARTER_NUMERATOR + 1, QUARTER_DENOMINATOR).unwrap();
    assert_eq!(scale.physical_to_logical(PHYSICAL_EDGE), LOGICAL_EDGE as f64);
    assert_eq!(scale.physical_to_logical(-PHYSICAL_EDGE), -(LOGICAL_EDGE as f64));
}
