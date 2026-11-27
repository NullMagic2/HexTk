//! Module: hex_toolkit.tests.verify_hex.h04.raster
//! Purpose: Prove exact CPU vector rasterization: inclusive exact predicates, center and four
//! sample coverage, ordered per-layer quantization versus one linear resolve, per-sample clips,
//! linear and radial gradients with spreads, hard stops and premultiplied interpolation.
//! Created: 2026-11-18
//! Architecture: Expected pixels come from the independent sRGB transfer functions in support;
//! scenes are tiny so each pixel is asserted. Gradients use center sampling at x + 0.5.

use crate::hex_h04_support::{
    BLUE, GREEN, HALF_LIGHT, RED, cpu, dims, encode, point, polygon, rectangle, scene, solid, srgb,
};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{
    VectorClipRect, VectorCompositing, VectorCoverage, VectorFill, VectorGradientInterpolation,
    VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
    VectorRadialGradient, VectorScene,
};
use hex_toolkit::vector_transform::VectorTransform;

const GRADIENT_WIDTH: u32 = 8;

fn grey(value: u8) -> RgbaPixel {
    RgbaPixel::new(value, value, value, 255)
}

fn stop(offset: f64, pixel: RgbaPixel) -> VectorGradientStop {
    VectorGradientStop {
        offset,
        color: srgb(pixel),
    }
}

fn black_to_white() -> Vec<VectorGradientStop> {
    vec![stop(0.0, RgbaPixel::BLACK), stop(1.0, RgbaPixel::WHITE)]
}

fn gradient_row(paint: VectorPaint, compositing: VectorCompositing) -> Vec<RgbaPixel> {
    let fill = VectorPaintFill {
        path: rectangle(0.0, 0.0, f64::from(GRADIENT_WIDTH), 1.0),
        paint,
        rule: PathFillRule::NonZero,
    };
    let prepared = VectorScene::prepare_paints(
        dims(GRADIENT_WIDTH, 1),
        RgbaPixel::BLACK,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[fill],
    )
    .unwrap()
    .with_compositing(compositing);
    cpu(&prepared).pixels().to_vec()
}

fn linear_paint(
    end_x: f64,
    spread: VectorGradientSpread,
    stops: Vec<VectorGradientStop>,
) -> VectorPaint {
    VectorPaint::LinearGradient(
        VectorLinearGradient::new(point(0.0, 0.0), point(end_x, 0.0), spread, stops).unwrap(),
    )
}

#[test]
fn exact_inclusive_predicates_and_center_or_four_sample_coverage() {
    // Pixel 1 center (1.5, 0.5) lies exactly on the right edge: boundaries are inside.
    let edge = scene(
        3,
        1,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(0.0, 0.0, 1.5, 1.0), RED)],
    );
    assert_eq!(cpu(&edge).pixels(), [RED, RED, BLUE]);
    let diagonal = solid(polygon(&[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]), RED);
    let triangle = cpu(&scene(4, 4, BLUE, VectorCoverage::Center, &[diagonal]));
    for y in 0..4 {
        for x in 0..4 {
            // Center (x + 0.5, y + 0.5) is covered when x + y + 1 <= 4, on the hypotenuse too.
            let expected = if x + y < 4 { RED } else { BLUE };
            assert_eq!(triangle.pixel(x, y), Some(expected), "({x}, {y})");
        }
    }
    let half = solid(rectangle(0.0, 0.0, 1.0, 0.5), RgbaPixel::WHITE);
    let four = cpu(&scene(
        1,
        1,
        RgbaPixel::BLACK,
        VectorCoverage::FourSamples,
        &[half.clone()],
    ));
    assert_eq!(
        four.pixel(0, 0),
        Some(grey(HALF_LIGHT)),
        "two of four samples"
    );
    let center = cpu(&scene(
        1,
        1,
        RgbaPixel::BLACK,
        VectorCoverage::Center,
        &[half],
    ));
    assert_eq!(
        center.pixel(0, 0),
        Some(RgbaPixel::WHITE),
        "the single center lies on the boundary, which is inside"
    );
}

#[test]
fn ordered_layers_quantize_per_layer_while_linear_samples_resolve_once() {
    let left = solid(rectangle(0.0, 0.0, 0.5, 1.0), RgbaPixel::WHITE);
    let right = solid(rectangle(0.5, 0.0, 0.5, 1.0), RgbaPixel::WHITE);
    let layered = scene(
        1,
        1,
        RgbaPixel::BLACK,
        VectorCoverage::FourSamples,
        &[left, right],
    );
    let quantized = cpu(&layered).pixel(0, 0).unwrap();
    // First layer: 188. Second: half white over decoded 188 in linear light, encoded again.
    let first = f64::from(HALF_LIGHT) / 255.0;
    let first_linear = ((first + 0.055) / 1.055f64).powf(2.4);
    assert_eq!(quantized, grey(encode(0.5 + 0.5 * first_linear)));
    let linear = cpu(&layered.with_compositing(VectorCompositing::LinearSamples));
    assert_eq!(
        linear.pixel(0, 0),
        Some(RgbaPixel::WHITE),
        "every sample is covered once"
    );

    let red_then_green = [
        solid(rectangle(0.0, 0.0, 2.0, 1.0), RED),
        VectorFill {
            path: rectangle(1.0, 0.0, 1.0, 1.0),
            color: ProfiledColor::new([0.0, 1.0, 0.0], 0.5, RgbProfile::Srgb).unwrap(),
            rule: PathFillRule::NonZero,
        },
    ];
    let ordered = cpu(&scene(2, 1, BLUE, VectorCoverage::Center, &red_then_green));
    assert_eq!(ordered.pixel(0, 0), Some(RED));
    assert_eq!(
        ordered.pixel(1, 0),
        Some(RgbaPixel::new(encode(0.5), encode(0.5), 0, 255))
    );
    let reversed: Vec<_> = red_then_green.iter().rev().cloned().collect();
    let other = cpu(&scene(2, 1, BLUE, VectorCoverage::Center, &reversed));
    assert_eq!(other.pixel(1, 0), Some(RED), "the opaque later layer wins");

    let transparent = RgbaPixel::new(30, 60, 90, 0);
    let soft = [solid(rectangle(0.0, 0.0, 1.0, 0.5), RgbaPixel::WHITE)];
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        let prepared = scene(2, 1, transparent, VectorCoverage::FourSamples, &soft)
            .with_compositing(compositing);
        let surface = cpu(&prepared);
        assert_eq!(
            surface.pixel(0, 0),
            Some(RgbaPixel::new(255, 255, 255, 128))
        );
        assert_eq!(
            surface.pixel(1, 0),
            Some(transparent),
            "hidden RGB is preserved"
        );
    }
}

#[test]
fn nonzero_and_even_odd_rules_and_ordered_cpu_workers_are_deterministic() {
    let commands = {
        let mut commands = crate::hex_h04_support::polygon_commands(&[
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, 6.0),
            (0.0, 6.0),
        ]);
        commands.extend(crate::hex_h04_support::polygon_commands(&[
            (2.0, 2.0),
            (4.0, 2.0),
            (4.0, 4.0),
            (2.0, 4.0),
        ]));
        commands
    };
    let path = std::sync::Arc::new(crate::hex_h04_support::flatten(commands));
    let render = |rule| {
        let fill = VectorFill {
            path: path.clone(),
            color: srgb(RED),
            rule,
        };
        cpu(&scene(6, 6, BLUE, VectorCoverage::Center, &[fill]))
    };
    let nonzero = render(PathFillRule::NonZero);
    let even_odd = render(PathFillRule::EvenOdd);
    assert_eq!(nonzero.pixel(3, 3), Some(RED));
    assert_eq!(even_odd.pixel(3, 3), Some(BLUE));
    assert_eq!(even_odd.pixel(0, 3), Some(RED));
    assert_eq!(path.points().len(), 8);
    let fills: Vec<_> = (0..12)
        .map(|index| {
            let offset = f64::from(index) * 3.7;
            solid(
                polygon(&[(offset, 0.0), (offset + 9.0, 13.0), (offset - 4.0, 30.0)]),
                [RED, GREEN, BLUE][index as usize % 3],
            )
        })
        .collect();
    let big = scene(
        64,
        40,
        RgbaPixel::BLACK,
        VectorCoverage::FourSamples,
        &fills,
    );
    let first = cpu(&big);
    let second = cpu(&big);
    assert_eq!(first.pixels(), second.pixels(), "row workers join in order");
    assert_eq!(first.dimensions(), dims(64, 40));
}

#[test]
fn per_sample_clips_combine_with_path_containment_before_compositing() {
    let full = solid(rectangle(0.0, 0.0, 1.0, 1.0), RgbaPixel::WHITE);
    let clipped = full
        .clone()
        .with_clip(VectorClipRect::new(0.0, 0.0, 0.5, 1.0).unwrap());
    let prepared = VectorScene::prepare_clipped(
        dims(1, 1),
        RgbaPixel::BLACK,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &[clipped],
    )
    .unwrap();
    assert_eq!(cpu(&prepared).pixel(0, 0), Some(grey(HALF_LIGHT)));
    // A clip covering three samples and a path covering two of them leave one sample.
    let quarter_path = solid(rectangle(0.0, 0.0, 1.0, 0.5), RgbaPixel::WHITE)
        .with_clip(VectorClipRect::new(0.0, 0.0, 0.5, 1.0).unwrap());
    let joint = VectorScene::prepare_clipped(
        dims(1, 1),
        RgbaPixel::BLACK,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &[quarter_path],
    )
    .unwrap();
    assert_eq!(cpu(&joint).pixel(0, 0), Some(grey(encode(0.25))));
    let ordered = VectorScene::prepare_clipped(
        dims(2, 1),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[
            solid(rectangle(0.0, 0.0, 2.0, 1.0), RED)
                .with_clip(VectorClipRect::new(1.0, 0.0, 2.0, 1.0).unwrap()),
            full.unclipped(),
        ],
    )
    .unwrap();
    assert_eq!(
        cpu(&ordered).pixels(),
        [RgbaPixel::WHITE, RED],
        "red is clipped to pixel 1; the later unclipped fill covers pixel 0"
    );
}

#[test]
fn linear_gradients_sample_profile_linear_stops_with_pad_repeat_and_reflect() {
    let width = f64::from(GRADIENT_WIDTH);
    let expected: Vec<_> = (0..GRADIENT_WIDTH)
        .map(|x| grey(encode((f64::from(x) + 0.5) / width)))
        .collect();
    let full = gradient_row(
        linear_paint(width, VectorGradientSpread::Pad, black_to_white()),
        VectorCompositing::QuantizedLayers,
    );
    assert_eq!(full, expected);
    let linear_resolve = gradient_row(
        linear_paint(width, VectorGradientSpread::Pad, black_to_white()),
        VectorCompositing::LinearSamples,
    );
    assert_eq!(linear_resolve, expected);
    let half = |spread| {
        gradient_row(
            linear_paint(width / 2.0, spread, black_to_white()),
            VectorCompositing::QuantizedLayers,
        )
    };
    let ramp: Vec<_> = (0..4)
        .map(|x| grey(encode((f64::from(x) + 0.5) / 4.0)))
        .collect();
    let pad = half(VectorGradientSpread::Pad);
    assert_eq!(pad[..4], ramp[..]);
    assert!(pad[4..].iter().all(|pixel| *pixel == RgbaPixel::WHITE));
    let repeat = half(VectorGradientSpread::Repeat);
    assert_eq!(repeat[..4], ramp[..]);
    assert_eq!(repeat[4..], ramp[..]);
    let reflect = half(VectorGradientSpread::Reflect);
    let mirrored: Vec<_> = ramp.iter().rev().copied().collect();
    assert_eq!(reflect[..4], ramp[..]);
    assert_eq!(reflect[4..], mirrored[..]);
    let hard = gradient_row(
        linear_paint(
            width,
            VectorGradientSpread::Pad,
            vec![
                stop(0.0, RED),
                stop(0.5, RED),
                stop(0.5, GREEN),
                stop(1.0, GREEN),
            ],
        ),
        VectorCompositing::QuantizedLayers,
    );
    assert_eq!(hard[..4], [RED; 4]);
    assert_eq!(
        hard[4..],
        [GREEN; 4],
        "the last coincident stop wins at the tie"
    );
    let encoded = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(width, 0.0),
        VectorGradientSpread::Pad,
        black_to_white(),
    )
    .unwrap()
    .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
    .unwrap();
    let encoded_row = gradient_row(
        VectorPaint::LinearGradient(encoded),
        VectorCompositing::QuantizedLayers,
    );
    let encoded_expected: Vec<_> = (0..GRADIENT_WIDTH)
        .map(|x| grey(((f64::from(x) + 0.5) / width * 255.0).round() as u8))
        .collect();
    assert_eq!(encoded_row, encoded_expected);
    let fade = gradient_row(
        linear_paint(
            width,
            VectorGradientSpread::Pad,
            vec![
                stop(0.0, RgbaPixel::new(255, 0, 0, 0)),
                stop(1.0, RgbaPixel::WHITE),
            ],
        ),
        VectorCompositing::QuantizedLayers,
    );
    for (x, pixel) in fade.iter().enumerate() {
        let t = (x as f64 + 0.5) / width;
        assert_eq!(
            *pixel,
            grey(encode(t)),
            "premultiplied stops add no red fringe at {x}"
        );
    }
}

#[test]
fn radial_gradients_evaluate_the_projection_norm_and_affine_ellipses() {
    let radial = VectorRadialGradient::new(
        point(4.0, 4.0),
        4.0,
        VectorGradientSpread::Pad,
        black_to_white(),
    )
    .unwrap();
    let fill = |paint: VectorPaint| VectorPaintFill {
        path: rectangle(0.0, 0.0, 8.0, 8.0),
        paint,
        rule: PathFillRule::NonZero,
    };
    let render = |fills: &[VectorPaintFill], width: u32| {
        cpu(&VectorScene::prepare_paints(
            dims(width, 8),
            RgbaPixel::BLACK,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            fills,
        )
        .unwrap())
    };
    let surface = render(&[fill(VectorPaint::RadialGradient(radial.clone()))], 8);
    for y in 0..8u32 {
        for x in 0..8u32 {
            let dx = f64::from(x) + 0.5 - 4.0;
            let dy = f64::from(y) + 0.5 - 4.0;
            let t = (dx * dx + dy * dy).sqrt() / 4.0;
            let expected = encode(t.min(1.0));
            let actual = surface.pixel(x, y).unwrap();
            assert!(
                actual.red.abs_diff(expected) <= 1,
                "({x}, {y}) {actual:?} vs {expected}"
            );
            assert_eq!((actual.red, actual.alpha), (actual.blue, 255));
        }
    }
    let concentric = VectorRadialGradient::new_two_circle(
        point(4.0, 4.0),
        0.0,
        point(4.0, 4.0),
        4.0,
        VectorGradientSpread::Pad,
        black_to_white(),
    )
    .unwrap();
    let two_circle = render(&[fill(VectorPaint::RadialGradient(concentric))], 8);
    for (a, b) in two_circle.pixels().iter().zip(surface.pixels()) {
        assert!(a.red.abs_diff(b.red) <= 1, "{a:?} vs {b:?}");
    }
    // Scaling x by two turns the circle into an ellipse with semi-axes 8 and 4.
    let stretch = VectorTransform::scaling(2.0, 1.0).unwrap();
    let ellipse = radial.transformed(stretch).unwrap();
    let wide_fill = VectorPaintFill {
        path: rectangle(0.0, 0.0, 16.0, 8.0),
        paint: VectorPaint::RadialGradient(ellipse),
        rule: PathFillRule::NonZero,
    };
    let wide = render(&[wide_fill], 16);
    for x in 0..16u32 {
        let t = ((f64::from(x) + 0.5 - 8.0).abs() / 8.0).hypot(0.5 / 4.0);
        let actual = wide.pixel(x, 4).unwrap().red;
        assert!(actual.abs_diff(encode(t.min(1.0))) <= 1, "x {x}: {actual}");
    }
    assert!(
        radial
            .transformed(VectorTransform::scaling(0.0, 1.0).unwrap())
            .is_err(),
        "singular projections are refused"
    );
    let repeat = VectorRadialGradient::new(
        point(4.0, 4.0),
        2.0,
        VectorGradientSpread::Repeat,
        black_to_white(),
    )
    .unwrap();
    let repeated = render(&[fill(VectorPaint::RadialGradient(repeat))], 8);
    let ring = repeated.pixel(7, 4).unwrap().red;
    // Distance 3.5 / radius 2 = 1.75 repeats to 0.75.
    assert!(ring.abs_diff(encode((3.5f64.hypot(0.5) / 2.0).fract())) <= 1);
}

#[test]
fn logical_gradient_scenes_scale_parameter_fields_with_the_geometry() {
    use hex_toolkit::scaling::ScaleFactor;
    use hex_toolkit::vector_transform::LogicalVectorScene;
    let logical_fill = VectorPaintFill {
        path: rectangle(0.0, 0.0, 4.0, 1.0),
        paint: linear_paint(4.0, VectorGradientSpread::Reflect, black_to_white()),
        rule: PathFillRule::NonZero,
    };
    let logical = LogicalVectorScene::prepare_paints(
        dims(4, 1),
        srgb(RgbaPixel::BLACK),
        ScaleFactor::new(2, 1).unwrap(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[logical_fill],
    )
    .unwrap();
    assert_eq!(logical.scene.dimensions(), dims(8, 2));
    let physical_fill = VectorPaintFill {
        path: rectangle(0.0, 0.0, 8.0, 2.0),
        paint: linear_paint(8.0, VectorGradientSpread::Reflect, black_to_white()),
        rule: PathFillRule::NonZero,
    };
    let physical = VectorScene::prepare_paints(
        dims(8, 2),
        RgbaPixel::BLACK,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[physical_fill],
    )
    .unwrap();
    assert_eq!(cpu(&logical.scene).pixels(), cpu(&physical).pixels());
    let expected: Vec<_> = (0..GRADIENT_WIDTH)
        .map(|x| grey(encode((f64::from(x) + 0.5) / f64::from(GRADIENT_WIDTH))))
        .collect();
    assert_eq!(cpu(&logical.scene).pixels()[..8], expected[..]);
    let rotated = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(4.0, 0.0),
        VectorGradientSpread::Pad,
        black_to_white(),
    )
    .unwrap()
    .transformed(VectorTransform::rotation(std::f64::consts::FRAC_PI_2).unwrap())
    .unwrap();
    let column = VectorScene::prepare_paints(
        dims(1, 4),
        RgbaPixel::BLACK,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[VectorPaintFill {
            path: rectangle(0.0, 0.0, 1.0, 4.0),
            paint: VectorPaint::LinearGradient(rotated),
            rule: PathFillRule::NonZero,
        }],
    )
    .unwrap();
    let surface = cpu(&column);
    for y in 0..4u32 {
        let t = (f64::from(y) + 0.5) / 4.0;
        assert_eq!(
            surface.pixel(0, y),
            Some(grey(encode(t))),
            "the axis rotated to +y"
        );
    }
}
