//! Module: hex_toolkit.tests.verify_hex.h04.basics
//! Purpose: Prove CPU surfaces, profiled colors, numeric color functions, exact scaling,
//! damage regions and the latest-pending frame queue.
//! Created: 2026-11-18
//! Architecture: Pure value scenarios assert exact bytes, rectangles and errors; the frame
//! queue runs a gated CPU render function so admission is observed while the worker is busy.

use crate::hex_h04_support::{
    BLUE, GREEN, Gate, GateGuard, HALF_LIGHT, RED, dims, rect, srgb, wait,
};
use hex_toolkit::color::{ColorParseErrorKind, ProfiledColor, RgbProfile};
use hex_toolkit::damage::{DamageError, DamageRegion, MAX_DAMAGE_RECTANGLES};
use hex_toolkit::frame_queue::{
    FrameQueue, FrameQueueError, FrameQueueMode, FrameStatus, RenderRequest,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::renderer::{RenderSettings, Renderer};
use hex_toolkit::scaling::{ScaleFactor, ScalingError};
use hex_toolkit::surface::{CpuSurface, MAX_SURFACE_PIXELS, RgbaPixel, SurfaceError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HALF_RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 128);
const STATUS_POLL: Duration = Duration::from_millis(2);
const STATUS_LIMIT: Duration = Duration::from_secs(5);

#[test]
fn surface_paint_operations_clip_round_and_keep_owned_storage_independent() {
    let mut surface = CpuSurface::new(dims(4, 3), BLUE).unwrap();
    assert_eq!(surface.pixels().len(), 12);
    assert_eq!(surface.fill_rect(rect(-2, -1, 3, 2), RED), 1);
    assert_eq!(surface.fill_rect(rect(10, 10, 4, 4), GREEN), 0);
    assert_eq!(surface.pixel(0, 0), Some(RED));
    assert_eq!(surface.pixel(1, 0), Some(BLUE));
    assert_eq!(surface.pixel(4, 0), None);
    // (255,0,0,128) over opaque blue: weights 128*255 and 255*127 round to (128,0,127,255).
    assert_eq!(surface.composite_rect(rect(1, 0, 2, 1), HALF_RED), 2);
    assert_eq!(surface.pixel(1, 0), Some(RgbaPixel::new(128, 0, 127, 255)));
    let snapshot = surface.clone();
    surface.fill_rect(rect(0, 0, 4, 3), GREEN);
    assert_eq!(snapshot.pixel(0, 0), Some(RED), "clones own their pixels");
    assert_eq!(snapshot.pixel(3, 2), Some(BLUE));

    let mut transparent = CpuSurface::new(dims(2, 1), RgbaPixel::TRANSPARENT).unwrap();
    let source = RgbaPixel::new(200, 100, 50, 128);
    assert_eq!(transparent.composite_rect(rect(0, 0, 1, 1), source), 1);
    assert_eq!(
        transparent.pixel(0, 0),
        Some(source),
        "color survives a clear destination"
    );
    assert_eq!(
        transparent.composite_rect(rect(1, 0, 1, 1), RgbaPixel::new(9, 9, 9, 0)),
        1
    );
    assert_eq!(transparent.pixel(1, 0), Some(RgbaPixel::TRANSPARENT));

    let mut destination = CpuSurface::new(dims(4, 4), RgbaPixel::BLACK).unwrap();
    let mut source = CpuSurface::new(dims(2, 2), RED).unwrap();
    source.set_pixel(1, 1, GREEN).unwrap();
    assert_eq!(
        source.set_pixel(2, 0, GREEN),
        Err(SurfaceError::OutOfBounds)
    );
    // The source rectangle starts outside the source; the clip keeps the origin mapping,
    // so source (0, 0) lands at destination (2, 2) rather than (1, 1).
    assert_eq!(
        destination.blit(&source, rect(-1, -1, 3, 3), 1, 1).unwrap(),
        4
    );
    drop(source);
    assert_eq!(destination.pixel(1, 1), Some(RgbaPixel::BLACK));
    assert_eq!(destination.pixel(2, 2), Some(RED));
    assert_eq!(destination.pixel(3, 3), Some(GREEN));
    assert_eq!(destination.pixel(2, 1), Some(RgbaPixel::BLACK));
    let mut edge = CpuSurface::new(dims(3, 3), RgbaPixel::BLACK).unwrap();
    let corner = CpuSurface::new(dims(2, 2), RED).unwrap();
    assert_eq!(edge.blit(&corner, rect(0, 0, 2, 2), 2, 2).unwrap(), 1);
    assert_eq!(edge.pixel(2, 2), Some(RED));
    let other = CpuSurface::new(dims(2, 2), BLUE).unwrap();
    assert_eq!(destination.blit(&other, rect(0, 0, 2, 2), 6, 6).unwrap(), 0);
    assert_eq!(
        destination.blit(&other, rect(0, 0, 2, 2), i64::MAX, 0),
        Err(SurfaceError::Geometry(
            hex_toolkit::geometry::GeometryError::CoordinateOverflow
        ))
    );
    assert_eq!(destination.pixel(0, 0), Some(RgbaPixel::BLACK));
    assert!(matches!(
        CpuSurface::new(dims(8192, 4096), RED),
        Err(SurfaceError::PixelLimitExceeded)
    ));
    assert_eq!(MAX_SURFACE_PIXELS, 16_777_216);
}

#[test]
fn profiled_colors_validate_convert_in_linear_light_and_round_trip_bytes() {
    assert!(ProfiledColor::new([f64::NAN, 0.0, 0.0], 1.0, RgbProfile::Srgb).is_err());
    assert!(ProfiledColor::new([0.0, 1.5, 0.0], 1.0, RgbProfile::Srgb).is_err());
    assert!(ProfiledColor::new([0.0; 3], -0.1, RgbProfile::Srgb).is_err());
    assert_eq!(RgbProfile::default(), RgbProfile::Srgb);
    for value in 0..=u8::MAX {
        let pixel = RgbaPixel::new(value, 255 - value, value / 2, value);
        assert_eq!(srgb(pixel).to_pixel(), pixel, "byte {value} round trip");
    }
    let red = srgb(RED);
    let in_p3 = red.convert(RgbProfile::DisplayP3);
    assert!(!in_p3.gamut_clipped);
    assert_eq!(in_p3.color.to_pixel(), RgbaPixel::new(234, 51, 35, 255));
    assert_eq!(in_p3.color.profile(), RgbProfile::DisplayP3);
    let back = in_p3.color.convert(RgbProfile::Srgb);
    assert_eq!(back.color.to_pixel(), RED, "D65 XYZ round trip");
    let p3_red = ProfiledColor::new([1.0, 0.0, 0.0], 0.25, RgbProfile::DisplayP3).unwrap();
    let clipped = p3_red.convert(RgbProfile::Srgb);
    assert!(clipped.gamut_clipped, "P3 red lies outside sRGB");
    assert_eq!(clipped.color.alpha(), 0.25);
    assert_eq!(clipped.color.to_pixel().red, 255);
    let same = p3_red.convert(RgbProfile::DisplayP3);
    assert_eq!(same.color, p3_red, "same-profile conversion is exact");
    let white = ProfiledColor::new([1.0; 3], 0.5, RgbProfile::Srgb).unwrap();
    let blended = white.source_over(srgb(RgbaPixel::BLACK), RgbProfile::Srgb);
    assert_eq!(
        blended.color.to_pixel(),
        RgbaPixel::new(HALF_LIGHT, HALF_LIGHT, HALF_LIGHT, 255)
    );
    let hidden = ProfiledColor::new([0.2, 0.4, 0.6], 0.0, RgbProfile::Srgb).unwrap();
    let kept = hidden.source_over(srgb(BLUE), RgbProfile::Srgb);
    assert_eq!(
        kept.color.to_pixel(),
        BLUE,
        "zero alpha keeps the destination"
    );
    let xyz = red.to_xyz_d50();
    let restored = ProfiledColor::from_xyz_d50(xyz, 1.0, RgbProfile::Srgb).unwrap();
    assert_eq!(restored.color.to_pixel(), RED);
    assert!(ProfiledColor::from_xyz_d50([f64::INFINITY, 0.0, 0.0], 1.0, RgbProfile::Srgb).is_err());
}

#[test]
fn numeric_rgb_functions_scan_exact_grammar_precision_and_byte_offsets() {
    let parsed = ProfiledColor::parse_rgb_function("rgb(255, 0, 51)", RgbProfile::Srgb).unwrap();
    assert_eq!(parsed.channels(), [1.0, 0.0, 0.2]);
    assert_eq!(parsed.alpha(), 1.0);
    let mixed = ProfiledColor::parse_rgb_function(
        " \tRGBA( 50% ,127.5,\n12.5% , 0.25 ) ",
        RgbProfile::DisplayP3,
    )
    .unwrap();
    assert_eq!(mixed.channels(), [0.5, 0.5, 0.125]);
    assert_eq!(mixed.alpha(), 0.25);
    assert_eq!(mixed.profile(), RgbProfile::DisplayP3);
    let clamped =
        ProfiledColor::parse_rgb_function("rgba(300, -5, 1e2%, 7)", RgbProfile::Srgb).unwrap();
    assert_eq!(clamped.channels(), [1.0, 0.0, 1.0]);
    assert_eq!(clamped.alpha(), 1.0);
    let cases: [(&str, ColorParseErrorKind, usize); 8] = [
        ("hsl(1, 2, 3)", ColorParseErrorKind::Syntax, 0),
        ("rgb(1, 2)", ColorParseErrorKind::Syntax, 8),
        ("rgb(1, 2, 3, 4)", ColorParseErrorKind::Syntax, 11),
        ("rgb(1, 2, 3) x", ColorParseErrorKind::Syntax, 13),
        ("rgb(1e999, 0, 0)", ColorParseErrorKind::NumberRange, 4),
        ("rgb(0, 1e-400, 0)", ColorParseErrorKind::NumberRange, 7),
        ("rgb(0, 0, 1e)", ColorParseErrorKind::Syntax, 12),
        ("rgb(0,\0 0, 0)", ColorParseErrorKind::EmbeddedNul, 6),
    ];
    for (input, kind, offset) in cases {
        let error = ProfiledColor::parse_rgb_function(input, RgbProfile::Srgb).unwrap_err();
        assert_eq!((error.kind, error.offset), (kind, offset), "{input:?}");
    }
    let subnormal = format!("rgb({:e}, 0, 0)", f64::MIN_POSITIVE / 4.0);
    assert_eq!(
        ProfiledColor::parse_rgb_function(&subnormal, RgbProfile::Srgb)
            .unwrap_err()
            .kind,
        ColorParseErrorKind::NumberRange
    );
    let zero = ProfiledColor::parse_rgb_function("rgb(0.000, -0, +0e5)", RgbProfile::Srgb);
    assert_eq!(zero.unwrap().channels(), [0.0; 3]);
}

#[test]
fn scale_ratios_reduce_snap_shared_edges_and_round_damage_outward() {
    let scale = ScaleFactor::new(6, 4).unwrap();
    assert_eq!((scale.numerator(), scale.denominator()), (3, 2));
    assert_eq!(ScaleFactor::new(0, 3), Err(ScalingError::ZeroRatio));
    assert_eq!(ScaleFactor::new(3, 0), Err(ScalingError::ZeroRatio));
    assert_eq!(ScaleFactor::default(), ScaleFactor::new(7, 7).unwrap());
    assert_eq!(scale.inverse(), ScaleFactor::new(2, 3).unwrap());
    assert_eq!(
        scale.snap_edge(1),
        Ok(2),
        "exact ties round toward positive infinity"
    );
    assert_eq!(scale.snap_edge(-1), Ok(-1));
    assert_eq!(scale.unscale_edge(3), Ok(2));
    assert_eq!(scale.physical_to_logical(3), 2.0);
    // Adjacent logical cells share snapped edges: no gap and no overlap.
    let left = scale.snap_rect(rect(0, 0, 1, 1)).unwrap();
    let right = scale.snap_rect(rect(1, 0, 1, 1)).unwrap();
    assert_eq!(left, rect(0, 0, 2, 2));
    assert_eq!(right, rect(2, 0, 1, 2));
    assert_eq!(left.right(), right.x());
    let tiny = ScaleFactor::new(1, 4).unwrap();
    assert!(tiny.snap_rect(rect(0, 0, 1, 1)).unwrap().is_empty());
    assert_eq!(scale.damage_rect(rect(1, 1, 1, 1)), Ok(rect(1, 1, 2, 2)));
    assert_eq!(scale.damage_rect(rect(1, 1, 0, 2)), Ok(rect(1, 1, 0, 4)));
    let huge = ScaleFactor::new(u32::MAX, 1).unwrap();
    assert_eq!(
        huge.snap_edge(i64::MAX),
        Err(ScalingError::GeometryOverflow)
    );
    assert_eq!(
        huge.damage_rect(rect(i64::MAX / 2, 0, 1, 1)),
        Err(ScalingError::GeometryOverflow)
    );
}

#[test]
fn damage_regions_clip_coalesce_transitively_and_cap_to_full_output() {
    let mut damage = DamageRegion::new(dims(100, 50));
    assert!(damage.is_empty());
    assert!(
        !damage.add(rect(200, 200, 5, 5)),
        "off-output damage is ignored"
    );
    assert!(!damage.add(rect(10, 10, 0, 5)), "empty damage is ignored");
    assert!(damage.add(rect(-5, -5, 10, 10)));
    assert_eq!(damage.rectangles().collect::<Vec<_>>(), [rect(0, 0, 5, 5)]);
    assert!(
        !damage.add(rect(1, 1, 2, 2)),
        "contained damage is deduplicated"
    );
    assert!(damage.add(rect(20, 0, 5, 5)));
    assert!(damage.add(rect(40, 0, 5, 5)));
    assert_eq!(damage.len(), 3);
    // Touching the first box grows it until it touches the second: merges are transitive.
    assert!(damage.add(rect(5, 0, 15, 1)));
    let mut stored: Vec<PixelRect> = damage.rectangles().collect();
    stored.sort_by_key(|rectangle| rectangle.x());
    assert_eq!(stored, [rect(0, 0, 25, 5), rect(40, 0, 5, 5)]);
    assert_eq!(damage.covered_pixels(), 125 + 25);

    let mut capped = DamageRegion::new(dims(200, 10));
    for index in 0..MAX_DAMAGE_RECTANGLES as i64 {
        assert!(capped.add(rect(index * 4, 0, 1, 1)));
    }
    assert_eq!(capped.len(), MAX_DAMAGE_RECTANGLES);
    assert!(!capped.is_full());
    assert!(
        capped.add(rect(190, 5, 1, 1)),
        "one more separate box invalidates all"
    );
    assert!(capped.is_full());
    assert_eq!(capped.len(), 1);
    assert_eq!(
        capped.rectangles().collect::<Vec<_>>(),
        [rect(0, 0, 200, 10)]
    );
    assert!(!capped.add(rect(0, 0, 1, 1)));
    let mut whole = DamageRegion::new(dims(4, 4));
    assert!(whole.add(rect(-1, -1, 9, 9)));
    assert!(whole.is_full(), "covering the viewport marks it full");

    let mut scaled = DamageRegion::new(dims(30, 30));
    let scale = ScaleFactor::new(3, 2).unwrap();
    assert_eq!(scaled.add_logical(rect(1, 1, 1, 1), scale), Ok(true));
    assert_eq!(scaled.rectangles().collect::<Vec<_>>(), [rect(1, 1, 2, 2)]);
    let before = scaled.clone();
    let overflow = ScaleFactor::new(u32::MAX, 1).unwrap();
    assert_eq!(
        scaled.add_logical(rect(i64::MAX / 2, 0, 1, 1), overflow),
        Err(DamageError::Scaling(ScalingError::GeometryOverflow))
    );
    assert_eq!(scaled, before, "failed conversion leaves damage unchanged");
}

#[test]
fn damage_take_clear_resize_and_merge_follow_explicit_ownership() {
    let mut damage = DamageRegion::new(dims(10, 10));
    damage.add(rect(1, 1, 2, 2));
    let taken = damage.take();
    assert!(damage.is_empty());
    assert_eq!(damage.dimensions(), dims(10, 10));
    assert_eq!(taken.rectangles().collect::<Vec<_>>(), [rect(1, 1, 2, 2)]);
    let mut other = DamageRegion::new(dims(10, 10));
    other.add(rect(6, 6, 2, 2));
    assert_eq!(damage.merge(&taken), Ok(true));
    assert_eq!(
        damage.merge(&taken),
        Ok(false),
        "repeated merge changes nothing"
    );
    assert_eq!(damage.merge(&other), Ok(true));
    assert_eq!(damage.len(), 2);
    let foreign = DamageRegion::new(dims(11, 10));
    let before = damage.clone();
    assert_eq!(damage.merge(&foreign), Err(DamageError::DimensionsMismatch));
    assert_eq!(damage, before);
    let mut full = DamageRegion::new(dims(10, 10));
    assert!(full.mark_full());
    assert!(!full.mark_full());
    assert_eq!(damage.merge(&full), Ok(true));
    assert!(damage.is_full());
    damage.clear();
    assert!(damage.is_empty() && !damage.is_full());
    assert!(!damage.resize(dims(10, 10)), "same dimensions keep damage");
    assert!(damage.is_empty());
    assert!(damage.resize(dims(12, 8)));
    assert!(damage.is_full());
    assert_eq!(damage.covered_pixels(), 96);
    assert_eq!(taken.len(), 1, "taken damage is independently owned");
}

fn gated_request(width: u32) -> RenderRequest {
    RenderRequest {
        logical_dimensions: dims(width, 1),
        background: srgb(BLUE),
        fills: Vec::new(),
        settings: RenderSettings::default(),
    }
}

fn wait_running(future: &hex_toolkit::frame_queue::FrameFuture) {
    let deadline = Instant::now() + STATUS_LIMIT;
    while future.status() != FrameStatus::Running {
        assert!(Instant::now() < deadline, "frame never started");
        std::thread::sleep(STATUS_POLL);
    }
}

#[test]
fn latest_pending_frame_queue_supersedes_only_the_waiting_request() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker_gate = Arc::clone(&gate);
    let queue = FrameQueue::with_mode_factory(FrameQueueMode::LatestPending, move || {
        let renderer = Renderer::software();
        move |request: RenderRequest| {
            worker_gate.pass();
            renderer.render(
                request.logical_dimensions,
                request.background,
                &request.fills,
                request.settings,
            )
        }
    })
    .unwrap();
    assert_eq!(queue.mode(), FrameQueueMode::LatestPending);
    let mut running = queue.submit(gated_request(1)).unwrap();
    wait_running(&running);
    let mut first_waiting = queue.submit(gated_request(2)).unwrap();
    let mut second_waiting = queue.submit(gated_request(3)).unwrap();
    let mut newest = queue.submit(gated_request(4)).unwrap();
    assert_eq!(first_waiting.status(), FrameStatus::Completed);
    assert!(matches!(
        wait(&mut first_waiting),
        Err(FrameQueueError::Superseded)
    ));
    assert!(matches!(
        wait(&mut second_waiting),
        Err(FrameQueueError::Superseded)
    ));
    assert!(
        !running.cancel(),
        "running work is never superseded or cancelled"
    );
    guard.release();
    assert_eq!(wait(&mut running).unwrap().surface.dimensions(), dims(1, 1));
    assert_eq!(wait(&mut newest).unwrap().surface.dimensions(), dims(4, 1));
    assert!(matches!(
        wait(&mut newest),
        Err(FrameQueueError::AlreadyTaken)
    ));
    queue.request_shutdown();
    let refused = queue.submit(gated_request(5)).err().expect("closed");
    assert!(matches!(refused.error, FrameQueueError::Closed));
    assert_eq!(refused.request.logical_dimensions, dims(5, 1));
    let deadline = Instant::now() + STATUS_LIMIT;
    while !queue.try_join().unwrap() {
        assert!(Instant::now() < deadline, "frame worker did not exit");
        std::thread::sleep(STATUS_POLL);
    }
    assert!(queue.try_join().unwrap());
}
