//! Module: hex_toolkit.tests.verify_hex.h04.scenes
//! Purpose: Prove vector scene preparation: atomic admission limits, packed storage growth for
//! edges, candidate tiles and gradient stops, half-open clip rectangles, compositing policy
//! selection and gradient construction refusals.
//! Created: 2026-11-18
//! Architecture: Storage sizes are compared relative to an empty scene (job prefix plus a flat
//! four-word bin header), so the assertions follow the documented packing without private
//! constants. Clip semantics are checked through exact CPU rasters with center sampling.

use crate::hex_h04_support::{
    BLUE, GREEN, RED, cpu, dims, point, rect, rectangle, scene, solid, srgb,
};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::{FlattenOptions, PathCommand, PathSnapshot};
use hex_toolkit::vector_render::{
    MAX_VECTOR_FILL_JOBS, MAX_VECTOR_GPU_EDGES, MAX_VECTOR_GRADIENT_STOPS, VECTOR_TILE_SIDE,
    VectorClipRect, VectorClippedFill, VectorCompositing, VectorCoverage, VectorGradientError,
    VectorGradientInterpolation, VectorGradientSpread, VectorGradientStop, VectorLinearGradient,
    VectorPaint, VectorPaintFill, VectorRadialGradient, VectorRenderError, VectorScene,
};
use std::sync::Arc;

const WORD_BYTES: usize = 4;
const EDGE_WORDS: usize = 4;
const BIN_HEADER_WORDS: usize = 4;
const TILE_RECORD_WORDS: usize = 2;
const GRADIENT_HEADER_WORDS: usize = 5;
const RADIAL_EXTRA_WORDS: usize = 2;
const TWO_CIRCLE_EXTRA_WORDS: usize = 4;
const STOP_WORDS: usize = 5;

fn empty_storage(width: u32, height: u32) -> usize {
    scene(width, height, BLUE, VectorCoverage::Center, &[]).storage_bytes()
}

fn stops(colors: &[(f64, RgbaPixel)]) -> Vec<VectorGradientStop> {
    colors
        .iter()
        .map(|(offset, pixel)| VectorGradientStop {
            offset: *offset,
            color: srgb(*pixel),
        })
        .collect()
}

fn two_stops() -> Vec<VectorGradientStop> {
    stops(&[(0.0, RgbaPixel::BLACK), (1.0, RgbaPixel::WHITE)])
}

fn paint_scene(
    width: u32,
    height: u32,
    fills: &[VectorPaintFill],
) -> Result<VectorScene, VectorRenderError> {
    VectorScene::prepare_paints(
        dims(width, height),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        fills,
    )
}

fn paint(path_width: f64, paint: VectorPaint) -> VectorPaintFill {
    VectorPaintFill {
        path: rectangle(0.0, 0.0, path_width, 4.0),
        paint,
        rule: Default::default(),
    }
}

#[test]
fn scene_preparation_packs_edges_and_candidate_bins_with_exact_storage() {
    let empty = empty_storage(16, 16);
    let prefix_words = empty / WORD_BYTES - BIN_HEADER_WORDS;
    assert_eq!(
        prefix_words % MAX_VECTOR_FILL_JOBS,
        0,
        "fixed per-job prefix"
    );
    let empty_scene = scene(16, 16, GREEN, VectorCoverage::Center, &[]);
    assert_eq!((empty_scene.jobs(), empty_scene.edges()), (0, 0));
    assert!(
        cpu(&empty_scene)
            .pixels()
            .iter()
            .all(|pixel| *pixel == GREEN)
    );
    // One tile: tiled queries would equal flat work, so the flat header is kept.
    let one = scene(
        16,
        16,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(1.0, 1.0, 4.0, 4.0), RED)],
    );
    assert_eq!(one.storage_bytes(), empty + EDGE_WORDS * 4 * WORD_BYTES);
    assert_eq!((one.jobs(), one.edges()), (1, 4));
    // Two jobs in two separate tiles: two tile records plus one reference each.
    let side = f64::from(VECTOR_TILE_SIDE);
    let fills = [
        solid(rectangle(2.0, 2.0, 4.0, 4.0), RED),
        solid(rectangle(side + 2.0, 2.0, 4.0, 4.0), GREEN),
    ];
    let tiled = scene(
        2 * VECTOR_TILE_SIDE,
        VECTOR_TILE_SIDE,
        BLUE,
        VectorCoverage::Center,
        &fills,
    );
    let tiled_empty = empty_storage(2 * VECTOR_TILE_SIDE, VECTOR_TILE_SIDE);
    assert_eq!(
        tiled.storage_bytes(),
        tiled_empty + (2 * 4 * EDGE_WORDS + 2 * TILE_RECORD_WORDS + 2) * WORD_BYTES
    );
    let surface = cpu(&tiled);
    assert_eq!(surface.pixel(3, 3), Some(RED));
    assert_eq!(surface.pixel(VECTOR_TILE_SIDE + 3, 3), Some(GREEN));
    assert_eq!(surface.pixel(20, 20), Some(BLUE));
    // A fill touching every tile makes tiles no cheaper than flat work: flat fallback.
    let dense = scene(
        2 * VECTOR_TILE_SIDE,
        VECTOR_TILE_SIDE,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(-50.0, -50.0, 200.0, 200.0), RED)],
    );
    assert_eq!(
        dense.storage_bytes(),
        tiled_empty + 4 * EDGE_WORDS * WORD_BYTES
    );
    assert!(
        cpu(&dense).pixels().iter().all(|pixel| *pixel == RED),
        "offscreen edges kept"
    );
    // Too many tiles also selects the flat path, without rasterizing anything here.
    let many_tiles = scene(4097, 4095, BLUE, VectorCoverage::Center, &fills);
    assert_eq!(
        many_tiles.storage_bytes(),
        empty_storage(4097, 4095) + 2 * 4 * EDGE_WORDS * WORD_BYTES
    );
    let offscreen = scene(
        2 * VECTOR_TILE_SIDE,
        VECTOR_TILE_SIDE,
        BLUE,
        VectorCoverage::Center,
        &[
            solid(rectangle(500.0, 2.0, 4.0, 4.0), RED),
            solid(rectangle(2.0, 2.0, 4.0, 4.0), GREEN),
        ],
    );
    assert_eq!(offscreen.jobs(), 2, "offscreen jobs keep their order slot");
    assert_eq!(
        offscreen.storage_bytes(),
        tiled_empty + (2 * 4 * EDGE_WORDS + 2 * TILE_RECORD_WORDS + 1) * WORD_BYTES
    );
    assert_eq!(cpu(&offscreen).pixel(3, 3), Some(GREEN));
}

#[test]
fn scene_admission_rejects_limits_atomically_and_retains_no_inputs() {
    let path = rectangle(0.0, 0.0, 1.0, 1.0);
    let fill = solid(Arc::clone(&path), RED);
    let maximum: Vec<_> = (0..MAX_VECTOR_FILL_JOBS).map(|_| fill.clone()).collect();
    let admitted = scene(4, 4, BLUE, VectorCoverage::Center, &maximum);
    assert_eq!(admitted.jobs(), MAX_VECTOR_FILL_JOBS);
    let mut excess = maximum.clone();
    excess.push(fill.clone());
    let prepare = |fills: &[_]| {
        VectorScene::prepare(
            dims(4, 4),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            fills,
        )
    };
    assert_eq!(prepare(&excess).unwrap_err(), VectorRenderError::JobLimit);
    drop(excess);
    drop(maximum);
    assert_eq!(
        Arc::strong_count(&path),
        2,
        "only the caller's fill shares the path"
    );
    let mut ring = vec![PathCommand::Move(point(0.0, 0.0))];
    for index in 1..=MAX_VECTOR_GPU_EDGES {
        ring.push(PathCommand::Line(point(
            (index % 7) as f64,
            (index % 5) as f64,
        )));
    }
    let crowded = Arc::new(
        PathSnapshot::from_commands(ring)
            .unwrap()
            .flatten(FlattenOptions::default())
            .unwrap(),
    );
    assert_eq!(crowded.fill_edge_count(), MAX_VECTOR_GPU_EDGES + 1);
    assert_eq!(
        prepare(&[solid(crowded, RED)]).unwrap_err(),
        VectorRenderError::EdgeLimit
    );
    assert_eq!(
        prepare(&[solid(rectangle(65_000.0, 0.0, 1000.0, 1.0), RED)]).unwrap_err(),
        VectorRenderError::CoordinateLimit
    );
    let faint = ProfiledColor::new([1.0, 0.0, 0.0], 1e-40, RgbProfile::Srgb).unwrap();
    let faint_fill = hex_toolkit::vector_render::VectorFill {
        path: Arc::clone(&path),
        color: faint,
        rule: Default::default(),
    };
    assert_eq!(
        prepare(&[faint_fill]).unwrap_err(),
        VectorRenderError::PaintUnsupported,
        "a binary32-subnormal opacity is refused"
    );
    assert_eq!(
        VectorScene::prepare(
            dims(16_384, 1025),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &[]
        )
        .unwrap_err(),
        VectorRenderError::PixelLimit
    );
    assert_eq!(fill.path.points().len(), 4);
    assert_eq!(fill.color, srgb(RED));
}

#[test]
fn clip_rectangles_are_half_open_fractional_and_keep_empty_distinct_from_identity() {
    assert_eq!(
        VectorClipRect::new(f64::NAN, 0.0, 1.0, 1.0),
        Err(VectorRenderError::InvalidClipBounds)
    );
    assert_eq!(
        VectorClipRect::new(2.0, 0.0, 1.0, 1.0),
        Err(VectorRenderError::InvalidClipBounds)
    );
    assert_eq!(
        VectorClipRect::new(0.0, 0.0, 70_000.0, 1.0),
        Err(VectorRenderError::CoordinateLimit)
    );
    let clip = VectorClipRect::new(1.5, 0.0, 4.5, 2.0).unwrap();
    assert!(clip.contains(1.5, 0.0) && !clip.contains(4.5, 1.0) && !clip.contains(2.0, 2.0));
    let empty = VectorClipRect::new(3.0, 0.0, 3.0, 2.0).unwrap();
    assert!(empty.is_empty() && !clip.is_empty());
    let disjoint = clip.intersection(VectorClipRect::new(10.0, 0.0, 12.0, 2.0).unwrap());
    assert!(
        disjoint.is_empty(),
        "disjoint intersections stay explicit and empty"
    );
    assert_eq!(disjoint.bounds(), [10.0, 0.0, 10.0, 2.0]);
    let from_rect = VectorClipRect::from_rect(rect(1, 2, 3, 4)).unwrap();
    assert_eq!(from_rect.bounds(), [1.0, 2.0, 4.0, 6.0]);
    let row = |clipped: VectorClippedFill| {
        let prepared = VectorScene::prepare_clipped(
            dims(8, 1),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &[clipped],
        )
        .unwrap();
        assert_eq!(prepared.jobs(), 1);
        let surface = cpu(&prepared);
        (0..8)
            .map(|x| surface.pixel(x, 0).unwrap() == RED)
            .collect::<Vec<_>>()
    };
    let fill = solid(rectangle(0.0, 0.0, 8.0, 1.0), RED);
    assert_eq!(
        row(fill.clone().with_clip(clip)),
        [false, true, true, true, false, false, false, false],
        "center 1.5 is included, center 4.5 excluded"
    );
    let nested = fill
        .clone()
        .with_clip(clip)
        .with_clip(VectorClipRect::new(2.0, 0.0, 8.0, 1.0).unwrap());
    assert_eq!(nested.clip.unwrap().bounds(), [2.0, 0.0, 4.5, 1.0]);
    assert_eq!(
        row(nested),
        [false, false, true, true, false, false, false, false]
    );
    assert_eq!(
        row(fill.clone().with_clip(empty)),
        [false; 8],
        "empty clips paint nothing"
    );
    assert_eq!(
        row(fill.clone().unclipped()),
        [true; 8],
        "None is the identity"
    );
    assert_eq!(
        fill.path.points().len(),
        4,
        "clipping never trims the owned path"
    );
    let clipped = fill.clone().with_clip(clip);
    let unclipped_raster = cpu(&scene(8, 1, BLUE, VectorCoverage::Center, &[fill]));
    assert!(unclipped_raster.pixels().iter().all(|pixel| *pixel == RED));
    assert_eq!(clipped.fill.color, srgb(RED));
}

#[test]
fn compositing_selection_keeps_geometry_storage_and_defaults() {
    let fills = [solid(rectangle(0.5, 0.5, 2.0, 2.0), RED)];
    let quantized = scene(4, 4, BLUE, VectorCoverage::FourSamples, &fills);
    assert_eq!(quantized.compositing(), VectorCompositing::QuantizedLayers);
    let bytes = quantized.storage_bytes();
    let linear = quantized.with_compositing(VectorCompositing::LinearSamples);
    assert_eq!(linear.compositing(), VectorCompositing::LinearSamples);
    assert_eq!(linear.storage_bytes(), bytes);
    assert_eq!((linear.jobs(), linear.edges()), (1, 4));
    assert_eq!(linear.coverage(), VectorCoverage::FourSamples);
    assert_eq!(VectorCoverage::FourSamples.samples(), 4);
    assert_eq!(VectorCoverage::default(), VectorCoverage::Center);
    let restored = linear.with_compositing(VectorCompositing::QuantizedLayers);
    assert_eq!(restored.compositing(), VectorCompositing::QuantizedLayers);
    assert_eq!(
        cpu(&restored).pixels(),
        cpu(&scene(4, 4, BLUE, VectorCoverage::FourSamples, &fills)).pixels()
    );
    let uncovered = scene(
        2,
        2,
        RgbaPixel::new(7, 8, 9, 10),
        VectorCoverage::FourSamples,
        &[],
    )
    .with_compositing(VectorCompositing::LinearSamples);
    assert!(
        cpu(&uncovered)
            .pixels()
            .iter()
            .all(|pixel| *pixel == RgbaPixel::new(7, 8, 9, 10)),
        "uncovered same-profile backgrounds keep their bytes"
    );
}

#[test]
fn gradient_construction_validates_stops_lines_radii_and_interpolation() {
    let start = point(0.0, 0.0);
    let end = point(4.0, 0.0);
    let linear = |stops| VectorLinearGradient::new(start, end, VectorGradientSpread::Pad, stops);
    assert_eq!(
        linear(stops(&[(0.0, RED)])).unwrap_err(),
        VectorGradientError::StopLimit
    );
    assert_eq!(
        linear(vec![two_stops()[0]; MAX_VECTOR_GRADIENT_STOPS + 1]).unwrap_err(),
        VectorGradientError::StopLimit
    );
    for invalid in [
        stops(&[(0.1, RED), (1.0, GREEN)]),
        stops(&[(0.0, RED), (0.9, GREEN)]),
        stops(&[(0.0, RED), (0.6, GREEN), (0.4, BLUE), (1.0, RED)]),
        stops(&[(0.0, RED), (f64::NAN, GREEN), (1.0, BLUE)]),
        stops(&[(0.0, RED), (1e-45, GREEN), (1.0, BLUE)]),
    ] {
        assert_eq!(
            linear(invalid).unwrap_err(),
            VectorGradientError::InvalidStops
        );
    }
    let hard = linear(stops(&[(0.0, RED), (0.5, RED), (0.5, GREEN), (1.0, GREEN)])).unwrap();
    assert_eq!(hard.stops().len(), 4, "coincident hard stops are retained");
    assert_eq!(hard.spread(), VectorGradientSpread::Pad);
    assert_eq!(
        hard.interpolation(),
        VectorGradientInterpolation::LinearLight
    );
    assert_eq!(
        VectorLinearGradient::new(start, start, VectorGradientSpread::Pad, two_stops())
            .unwrap_err(),
        VectorGradientError::InvalidLine
    );
    assert_eq!(
        VectorLinearGradient::new(
            start,
            point(70_000.0, 0.0),
            VectorGradientSpread::Pad,
            two_stops()
        )
        .unwrap_err(),
        VectorGradientError::InvalidLine
    );
    let p3 = VectorGradientStop {
        offset: 1.0,
        color: ProfiledColor::new([1.0, 0.0, 0.0], 1.0, RgbProfile::DisplayP3).unwrap(),
    };
    let mixed = linear(vec![two_stops()[0], p3]).unwrap();
    assert_eq!(
        mixed
            .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
            .unwrap_err(),
        VectorGradientError::InterpolationProfile
    );
    let encoded = linear(two_stops())
        .unwrap()
        .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
        .unwrap();
    assert_eq!(
        encoded.interpolation(),
        VectorGradientInterpolation::EncodedSrgb
    );
    let center = point(2.0, 2.0);
    for radius in [0.0, -1.0, f64::NAN, 70_000.0] {
        assert_eq!(
            VectorRadialGradient::new(center, radius, VectorGradientSpread::Pad, two_stops())
                .unwrap_err(),
            VectorGradientError::InvalidRadial
        );
    }
    let radial =
        VectorRadialGradient::new(center, 2.0, VectorGradientSpread::Reflect, two_stops()).unwrap();
    assert_eq!(radial.spread(), VectorGradientSpread::Reflect);
    assert_eq!(
        VectorRadialGradient::new_two_circle(
            center,
            -1.0,
            point(3.0, 2.0),
            2.0,
            VectorGradientSpread::Pad,
            two_stops()
        )
        .unwrap_err(),
        VectorGradientError::InvalidRadial
    );
    assert!(
        VectorRadialGradient::new_two_circle(
            center,
            0.0,
            point(3.0, 2.0),
            2.0,
            VectorGradientSpread::Pad,
            two_stops()
        )
        .is_ok()
    );
}

#[test]
fn gradient_packing_appends_bounded_stop_payloads_per_paint_kind() {
    let base = paint_scene(8, 4, &[paint(8.0, VectorPaint::Solid(srgb(RED)))]).unwrap();
    let linear = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(8.0, 0.0),
        VectorGradientSpread::Pad,
        stops(&[(0.0, RED), (0.5, GREEN), (1.0, BLUE)]),
    )
    .unwrap();
    let with_linear = paint_scene(
        8,
        4,
        &[paint(8.0, VectorPaint::LinearGradient(linear.clone()))],
    )
    .unwrap();
    assert_eq!(
        with_linear.storage_bytes(),
        base.storage_bytes() + (GRADIENT_HEADER_WORDS + 3 * STOP_WORDS) * WORD_BYTES
    );
    let radial =
        VectorRadialGradient::new(point(4.0, 2.0), 3.0, VectorGradientSpread::Pad, two_stops())
            .unwrap();
    let two_circle = VectorRadialGradient::new_two_circle(
        point(1.0, 2.0),
        0.5,
        point(6.0, 2.0),
        3.0,
        VectorGradientSpread::Pad,
        two_stops(),
    )
    .unwrap();
    let mixed = paint_scene(
        8,
        4,
        &[
            paint(8.0, VectorPaint::Solid(srgb(RED))),
            paint(8.0, VectorPaint::LinearGradient(linear)),
            paint(8.0, VectorPaint::RadialGradient(radial)),
            paint(8.0, VectorPaint::RadialGradient(two_circle)),
        ],
    )
    .unwrap();
    let solid_four =
        paint_scene(8, 4, &vec![paint(8.0, VectorPaint::Solid(srgb(RED))); 4]).unwrap();
    let gradient_words = (GRADIENT_HEADER_WORDS + 3 * STOP_WORDS)
        + (GRADIENT_HEADER_WORDS + RADIAL_EXTRA_WORDS + 2 * STOP_WORDS)
        + (GRADIENT_HEADER_WORDS + RADIAL_EXTRA_WORDS + TWO_CIRCLE_EXTRA_WORDS + 2 * STOP_WORDS);
    assert_eq!(
        mixed.storage_bytes(),
        solid_four.storage_bytes() + gradient_words * WORD_BYTES
    );
    assert_eq!(mixed.jobs(), 4);
    let half = MAX_VECTOR_GRADIENT_STOPS / 2 + 1;
    let mut many = vec![two_stops()[0]; half];
    many[half - 1].offset = 1.0;
    let wide = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(8.0, 0.0),
        VectorGradientSpread::Pad,
        many,
    )
    .unwrap();
    let crowded = [
        paint(8.0, VectorPaint::LinearGradient(wide.clone())),
        paint(8.0, VectorPaint::LinearGradient(wide)),
    ];
    assert_eq!(
        paint_scene(8, 4, &crowded).unwrap_err(),
        VectorRenderError::GradientStopLimit
    );
    let steep = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(0.001, 0.0),
        VectorGradientSpread::Repeat,
        two_stops(),
    )
    .unwrap();
    assert_eq!(
        paint_scene(100, 4, &[paint(8.0, VectorPaint::LinearGradient(steep))]).unwrap_err(),
        VectorRenderError::Gradient(VectorGradientError::ProjectionLimit)
    );
}
