//! Module: hex_toolkit.tests.verify_hex.h04b.window
//! Purpose: Prove native window presentation on lavapipe's xcb WSI with pixel readback: BGRA
//! swapchain selection, exact clears, GPU vector frames against the CPU raster, built-in profile
//! conversion, declared inherited alpha, resize and recreation, recording bands and workers,
//! ticket GPU timestamps, and refusals that leave the presenter usable.
//! Created: 2026-11-25
//! Architecture: Each test owns one mapped window on the runner's Xvfb (no window manager), so
//! GetImage returns exactly what the presentation engine wrote. Expected pixels come from the
//! CPU raster or from independent ProfiledColor conversion. Extents stay tiny.

use crate::hex_h04b_support::*;
use ash::vk;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{VectorCoverage, VectorFill, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NativePresentDeadline, NativePresentationTimingSubmission, NativePresentationTimingUntracked,
    PresentationAlphaMode, PresentationCompositeAlpha, PresentationError,
    PresentationInheritedAlpha, PresentationState, PresentationSurfaceKind,
    PresentationSurfaceOptions, PresentationTimingCapability, PresentationTransform,
    PresentationTransformPolicy, VulkanPresentationContext, VulkanPresenter,
};
use std::sync::Arc;

const WIDTH: u16 = 32;
const HEIGHT: u16 = 24;
/// Workers each NativeVectorPainter (blocking cache or one flight slot) keeps.
const RECORDERS_PER_CACHE: usize = 4;
const TEAL: RgbaPixel = RgbaPixel::new(12, 200, 77, 255);

fn context(window: &Arc<XcbWindow>) -> VulkanPresentationContext {
    VulkanPresentationContext::for_window(window.native()).expect("lavapipe xcb catalog")
}

fn presenter(window: &Arc<XcbWindow>, width: u16, height: u16) -> VulkanPresenter {
    context(window)
        .create(selection(u32::from(width), u32::from(height)))
        .expect("xcb presenter")
}

fn colored(pixel: RgbaPixel, profile: RgbProfile) -> ProfiledColor {
    ProfiledColor::from_pixel(pixel, profile)
}

fn fill(path: Arc<hex_toolkit::vector_path::FlattenedPath>, color: ProfiledColor) -> VectorFill {
    VectorFill {
        path,
        color,
        rule: PathFillRule::NonZero,
    }
}

/// Asymmetric opaque content: a mistaken red/blue swap or row order shows in readback.
fn layered_scene(width: u16, height: u16, background: RgbaPixel) -> VectorScene {
    let (w, h) = (f64::from(width), f64::from(height));
    let translucent = ProfiledColor::new([1.0, 1.0, 0.0], 0.5, RgbProfile::Srgb).unwrap();
    scene(
        u32::from(width),
        u32::from(height),
        background,
        VectorCoverage::FourSamples,
        &[
            solid(rectangle(0.0, 0.0, w / 2.0, h / 2.0), RED),
            solid(
                polygon(&[(w / 2.0, 1.0), (w - 1.0, h - 2.0), (2.0, h - 1.5)]),
                GREEN,
            ),
            fill(rectangle(w / 4.0, h / 4.0, w / 2.0, h / 3.0), translucent),
        ],
    )
}

fn readback(window: &XcbWindow, width: u16, height: u16, expected: &[RgbaPixel]) -> Vec<RgbaPixel> {
    window.wait_pixels(width, height, |pixels| {
        rgb_close(pixels, expected, GPU_TOLERANCE)
    })
}

fn assert_window_matches(window: &XcbWindow, width: u16, height: u16, expected: &[RgbaPixel]) {
    let pixels = readback(window, width, height, expected);
    let opaque: Vec<RgbaPixel> = expected
        .iter()
        .map(|pixel| RgbaPixel::new(pixel.red, pixel.green, pixel.blue, u8::MAX))
        .collect();
    assert_pixels_close(&pixels, &opaque, GPU_TOLERANCE);
}

#[test]
fn xcb_presenter_selects_bgra_and_clears_exact_bytes_into_the_window() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let catalog = context(&window);
    assert_eq!(catalog.surface_kind(), PresentationSurfaceKind::Xcb);
    assert!(catalog.device(0).unwrap().software_device);
    let mut presenter = catalog
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    assert_eq!(presenter.surface_kind(), Some(PresentationSurfaceKind::Xcb));
    assert_eq!(
        presenter.composite_alpha(),
        Some(PresentationCompositeAlpha::Opaque)
    );
    assert_eq!(
        presenter.surface_transform(),
        Some(PresentationTransform::Identity)
    );
    assert_eq!(presenter.output_profile(), Some(RgbProfile::Srgb));
    assert_eq!(
        presenter.color_space(),
        Some(vk::ColorSpaceKHR::SRGB_NONLINEAR)
    );
    assert!(presenter.display_plane().is_none() && presenter.icc_output().is_none());
    assert_eq!(
        presenter.presentation_timing_capability(),
        PresentationTimingCapability::Unavailable
    );
    for color in [RED, GREEN, BLUE, TEAL] {
        let report = presenter.present_clear(color).unwrap();
        assert_eq!(
            report.format,
            vk::Format::B8G8R8A8_UNORM,
            "BGRA UNORM is chosen"
        );
        assert_eq!(report.surface_kind, PresentationSurfaceKind::Xcb);
        assert_eq!(report.dimensions, dims(u32::from(WIDTH), u32::from(HEIGHT)));
        assert!(report.graphics_completed && report.presentation_resources_retired);
        assert_eq!(
            report.timing_submission,
            NativePresentationTimingSubmission::Untracked(
                NativePresentationTimingUntracked::Unsupported
            )
        );
        let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, color, 0));
        assert!(
            all_close(&pixels, color, 0),
            "clear bytes reach the window exactly"
        );
    }
    assert!(matches!(
        presenter.present_clear(RgbaPixel::new(1, 2, 3, 4)),
        Err(PresentationError::Unsupported(_))
    ));
    let now = VulkanPresenter::monotonic_nanoseconds().unwrap();
    assert!(matches!(
        presenter.present_clear_at(RED, NativePresentDeadline::MonotonicNanoseconds(now)),
        Err(PresentationError::Unsupported(_))
    ));
    assert!(matches!(
        presenter.refresh_cycle_duration(),
        Err(PresentationError::Unsupported(_))
    ));
    assert_eq!(
        presenter.state(),
        PresentationState::Ready,
        "refusals acquire nothing"
    );
    let batch = presenter.take_presentation_timings().unwrap();
    assert_eq!(batch.capability, PresentationTimingCapability::Unavailable);
    assert_eq!(batch.queried_generation, Some(1));
    assert!(batch.available_count.is_none() && batch.records.is_empty());
    assert!(
        batch.unobserved.is_empty(),
        "untracked frames retain no identities"
    );
    assert!(presenter.discard_pending_presentation_timings().is_empty());
    let pixels = window.pixels(WIDTH, HEIGHT).unwrap();
    assert!(
        all_close(&pixels, TEAL, 0),
        "refused frames presented nothing"
    );
    let report = presenter.close_with_timings();
    assert!(report.closed() && report.unobserved.is_empty());
    assert_eq!(report.capability, PresentationTimingCapability::Unavailable);
    assert_eq!(presenter.state(), PresentationState::Closed);
    assert_no_gpu_node();
}

#[test]
fn window_selection_refusals_never_substitute_and_leave_the_window_presentable() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let (width, height) = (u32::from(WIDTH), u32::from(HEIGHT));
    assert!(matches!(
        context(&window).create(selection(width - 2, height)),
        Err(PresentationError::Unsupported(_))
    ));
    assert!(matches!(
        context(&window).create_with_profile(selection(width, height), RgbProfile::DisplayP3),
        Err(PresentationError::Unsupported(_))
    ));
    assert!(matches!(
        context(&window).create_with_icc(selection(width, height), srgb_icc()),
        Err(PresentationError::Unsupported(_))
    ));
    let rotated = PresentationSurfaceOptions {
        transform: PresentationTransformPolicy::Exact(PresentationTransform::Rotate90),
        ..PresentationSurfaceOptions::default()
    };
    assert!(matches!(
        context(&window)
            .with_surface_options(rotated)
            .create(selection(width, height)),
        Err(PresentationError::Unsupported(_))
    ));
    let transparent = PresentationSurfaceOptions {
        alpha: PresentationAlphaMode::Transparent,
        ..PresentationSurfaceOptions::default()
    };
    assert!(
        matches!(
            context(&window)
                .with_surface_options(transparent)
                .create(selection(width, height)),
            Err(PresentationError::Unsupported(_))
        ),
        "transparency needs a declared window alpha interpretation"
    );
    let indexed = hex_toolkit::vulkan::presentation::PresentationSelection {
        display_index: 1,
        ..selection(width, height)
    };
    assert!(matches!(
        context(&window).create(indexed),
        Err(PresentationError::InvalidSelection)
    ));
    let foreign = hex_toolkit::vulkan::presentation::PresentationSelection {
        device_index: 1,
        ..selection(width, height)
    };
    assert!(matches!(
        context(&window).create(foreign),
        Err(PresentationError::InvalidSelection)
    ));
    let identity = PresentationSurfaceOptions {
        transform: PresentationTransformPolicy::Exact(PresentationTransform::Identity),
        ..PresentationSurfaceOptions::default()
    };
    let mut presenter = context(&window)
        .with_surface_options(identity)
        .create(selection(width, height))
        .unwrap();
    presenter.present_clear(TEAL).unwrap();
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, TEAL, 0));
    assert!(all_close(&pixels, TEAL, 0));
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn native_vector_frames_reach_the_window_in_bgra_order_and_match_the_cpu_raster() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window, WIDTH, HEIGHT);
    let first = layered_scene(WIDTH, HEIGHT, BLUE);
    let report = presenter.present_vector(&first).unwrap();
    assert_eq!(report.presentation.format, vk::Format::B8G8R8A8_UNORM);
    assert!(
        report.gpu_timestamps.is_none(),
        "the blocking path is not instrumented"
    );
    assert_window_matches(&window, WIDTH, HEIGHT, cpu(&first).pixels());

    let second = layered_scene(WIDTH, HEIGHT, TEAL);
    let ticket = presenter.submit_vector(&second).unwrap();
    let collected = presenter.wait_vector(ticket).unwrap();
    assert_eq!(collected.presentation.format, vk::Format::B8G8R8A8_UNORM);
    assert_window_matches(&window, WIDTH, HEIGHT, cpu(&second).pixels());
    let measured = collected
        .gpu_timestamps
        .expect("lavapipe queues support timestamps");
    let capability = measured.capability();
    assert!((36..=u64::BITS).contains(&capability.timestamp_valid_bits()));
    let period = capability.timestamp_period_nanoseconds();
    assert!(period.is_finite() && period > 0.0);
    let cycle = capability.counter_cycle_nanoseconds();
    assert_eq!(
        cycle,
        (1u128 << capability.timestamp_valid_bits()) as f64 * period
    );
    let mask = u64::MAX >> (u64::BITS - capability.timestamp_valid_bits());
    assert!(measured.start_ticks() <= mask && measured.end_ticks() <= mask);
    assert_eq!(
        measured.elapsed_ticks(),
        measured.end_ticks().wrapping_sub(measured.start_ticks()) & mask
    );
    let elapsed = measured.elapsed_nanoseconds();
    assert!(elapsed.is_finite() && elapsed >= 0.0 && elapsed < cycle);
    assert_eq!(elapsed, measured.elapsed_ticks() as f64 * period);

    // Three held tickets each own a slot; the window shows the last one queued.
    let scenes: Vec<VectorScene> = [RED, GREEN, TEAL]
        .into_iter()
        .map(|background| layered_scene(WIDTH, HEIGHT, background))
        .collect();
    let tickets: Vec<_> = scenes
        .iter()
        .map(|scene| presenter.submit_vector(scene).unwrap())
        .collect();
    for ticket in tickets {
        let report = presenter.wait_vector(ticket).unwrap();
        assert!(report.gpu_timestamps.is_some());
        assert_eq!(report.presentation.image_dimensions, dims(32, 24));
    }
    assert_window_matches(&window, WIDTH, HEIGHT, cpu(&scenes[2]).pixels());
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn recording_bands_cover_every_workgroup_row_for_short_and_tall_frames() {
    // One, two, three and twelve workgroup rows: bands stay nonempty, disjoint and exhaustive.
    for height in [8u16, 16, 24, 96] {
        let window = XcbWindow::open(WIDTH, height);
        let mut presenter = presenter(&window, WIDTH, height);
        let frame = layered_scene(WIDTH, height, BLUE);
        presenter.present_vector(&frame).unwrap();
        assert_window_matches(&window, WIDTH, height, cpu(&frame).pixels());
        let ticket = presenter
            .submit_vector(&layered_scene(WIDTH, height, TEAL))
            .unwrap();
        presenter.wait_vector(ticket).unwrap();
        assert_window_matches(
            &window,
            WIDTH,
            height,
            cpu(&layered_scene(WIDTH, height, TEAL)).pixels(),
        );
        presenter.close().unwrap();
    }
    assert_no_gpu_node();
}

#[test]
fn resized_windows_need_recreation_and_recreated_swapchains_keep_painting() {
    const GROWN_WIDTH: u16 = 40;
    const GROWN_HEIGHT: u16 = 30;
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window, WIDTH, HEIGHT);
    presenter
        .present_vector(&layered_scene(WIDTH, HEIGHT, BLUE))
        .unwrap();
    window.resize(GROWN_WIDTH, GROWN_HEIGHT);
    let stale = presenter.present_clear(GREEN);
    eprintln!("present after resize: {stale:?} -> {:?}", presenter.state());
    match stale {
        Ok(report) => assert_eq!(
            presenter.state() == PresentationState::NeedsRecreation,
            report.suboptimal
        ),
        Err(error) => {
            assert!(matches!(error, PresentationError::Driver { .. }));
            assert_eq!(presenter.state(), PresentationState::NeedsRecreation);
        }
    }
    let grown = dims(u32::from(GROWN_WIDTH), u32::from(GROWN_HEIGHT));
    assert!(
        matches!(
            presenter.recreate(dims(u32::from(WIDTH), u32::from(HEIGHT))),
            Err(PresentationError::Unsupported(_))
        ),
        "the old extent no longer matches the window"
    );
    assert_eq!(presenter.state(), PresentationState::NeedsRecreation);
    assert!(
        presenter.dimensions().is_none(),
        "no swapchain exists after the failure"
    );
    assert!(matches!(
        presenter.present_clear(GREEN),
        Err(PresentationError::State(PresentationState::NeedsRecreation))
    ));
    assert!(matches!(
        presenter.submit_vector(&layered_scene(GROWN_WIDTH, GROWN_HEIGHT, BLUE)),
        Err(PresentationError::State(PresentationState::NeedsRecreation))
    ));
    presenter.recreate(grown).unwrap();
    assert_eq!(presenter.state(), PresentationState::Ready);
    assert_eq!(presenter.dimensions(), Some(grown));
    assert!(matches!(
        presenter.present_vector(&layered_scene(WIDTH, HEIGHT, BLUE)),
        Err(PresentationError::InvalidSelection)
    ));
    let frame = layered_scene(GROWN_WIDTH, GROWN_HEIGHT, TEAL);
    let report = presenter.present_vector(&frame).unwrap();
    assert_eq!(report.presentation.dimensions, grown);
    assert_window_matches(&window, GROWN_WIDTH, GROWN_HEIGHT, cpu(&frame).pixels());
    let ticket = presenter
        .submit_vector(&layered_scene(GROWN_WIDTH, GROWN_HEIGHT, RED))
        .unwrap();
    presenter.wait_vector(ticket).unwrap();
    assert_window_matches(
        &window,
        GROWN_WIDTH,
        GROWN_HEIGHT,
        cpu(&layered_scene(GROWN_WIDTH, GROWN_HEIGHT, RED)).pixels(),
    );
    presenter.close().unwrap();
    assert_no_gpu_node();
}

fn premultiplied(pixel: RgbaPixel) -> RgbaPixel {
    let scale = |channel: u8| {
        ((u32::from(channel) * u32::from(pixel.alpha) + u32::from(u8::MAX) / 2)
            / u32::from(u8::MAX)) as u8
    };
    RgbaPixel::new(
        scale(pixel.red),
        scale(pixel.green),
        scale(pixel.blue),
        pixel.alpha,
    )
}

#[test]
fn declared_inherited_window_alpha_selects_straight_or_premultiplied_storage() {
    let translucent_background = RgbaPixel::new(200, 120, 40, 128);
    let frame = scene(
        u32::from(WIDTH),
        u32::from(HEIGHT),
        translucent_background,
        VectorCoverage::Center,
        &[solid(rectangle(4.0, 4.0, 12.0, 8.0), RED)],
    );
    let expected = cpu(&frame);
    for (inherited, composite) in [
        (
            PresentationInheritedAlpha::Straight,
            PresentationCompositeAlpha::InheritStraight,
        ),
        (
            PresentationInheritedAlpha::Premultiplied,
            PresentationCompositeAlpha::InheritPremultiplied,
        ),
    ] {
        let window = XcbWindow::open(WIDTH, HEIGHT);
        // SAFETY of the declaration: the test window's visual has no alpha channel, so either
        // interpretation leaves its RGB bytes as stored; only the presenter's choice differs.
        #[allow(unsafe_code)]
        let native = unsafe { window.native().with_inherited_alpha(inherited) };
        let options = PresentationSurfaceOptions {
            alpha: PresentationAlphaMode::Transparent,
            ..PresentationSurfaceOptions::default()
        };
        let mut presenter = VulkanPresentationContext::for_window(native)
            .unwrap()
            .with_surface_options(options)
            .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
            .unwrap();
        assert_eq!(presenter.composite_alpha(), Some(composite));
        let clear = presenter.present_clear(translucent_background).unwrap();
        assert_eq!(clear.composite_alpha, composite);
        // Clears take straight encoded bytes and follow the surface's alpha interpretation.
        let premultiply = composite == PresentationCompositeAlpha::InheritPremultiplied;
        let cleared = if premultiply {
            premultiplied(translucent_background)
        } else {
            translucent_background
        };
        let raw = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, cleared, 0));
        assert!(all_close(&raw, cleared, 0), "{:?} vs {cleared:?}", raw[0]);
        presenter.present_vector(&frame).unwrap();
        let stored: Vec<RgbaPixel> = if premultiply {
            expected
                .pixels()
                .iter()
                .copied()
                .map(premultiplied)
                .collect()
        } else {
            expected.pixels().to_vec()
        };
        assert_window_matches(&window, WIDTH, HEIGHT, &stored);
        presenter.close().unwrap();
    }
    let window = XcbWindow::open(WIDTH, HEIGHT);
    #[allow(unsafe_code)]
    let opaque_declared = unsafe {
        window
            .native()
            .with_inherited_alpha(PresentationInheritedAlpha::Opaque)
    };
    let options = PresentationSurfaceOptions {
        alpha: PresentationAlphaMode::Transparent,
        ..PresentationSurfaceOptions::default()
    };
    assert!(matches!(
        VulkanPresentationContext::for_window(opaque_declared)
            .unwrap()
            .with_surface_options(options)
            .create(selection(u32::from(WIDTH), u32::from(HEIGHT))),
        Err(PresentationError::Unsupported(_))
    ));
    assert_no_gpu_node();
}

#[test]
fn display_p3_scenes_convert_fills_and_background_to_the_srgb_window_on_the_gpu() {
    let p3_background = RgbaPixel::new(90, 140, 200, 255);
    let p3_fill = RgbaPixel::new(180, 120, 90, 255);
    let frame = VectorScene::prepare(
        dims(u32::from(WIDTH), u32::from(HEIGHT)),
        p3_background,
        RgbProfile::DisplayP3,
        VectorCoverage::Center,
        &[fill(
            rectangle(8.0, 6.0, 16.0, 12.0),
            colored(p3_fill, RgbProfile::DisplayP3),
        )],
    )
    .unwrap();
    let to_srgb = |pixel| {
        let conversion = colored(pixel, RgbProfile::DisplayP3).convert(RgbProfile::Srgb);
        assert!(!conversion.gamut_clipped, "fixture colors stay inside sRGB");
        conversion.color.to_pixel()
    };
    let expected: Vec<RgbaPixel> = cpu(&frame)
        .pixels()
        .iter()
        .map(|pixel| {
            if *pixel == p3_background {
                to_srgb(p3_background)
            } else {
                to_srgb(p3_fill)
            }
        })
        .collect();
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window, WIDTH, HEIGHT);
    let report = presenter.present_vector(&frame).unwrap();
    assert_eq!(report.presentation.output_profile, Some(RgbProfile::Srgb));
    assert_window_matches(&window, WIDTH, HEIGHT, &expected);
    // Same-profile backgrounds keep their bytes exactly.
    let srgb_frame = scene(
        u32::from(WIDTH),
        u32::from(HEIGHT),
        p3_background,
        VectorCoverage::Center,
        &[],
    );
    presenter.present_vector(&srgb_frame).unwrap();
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, p3_background, 0));
    assert!(all_close(&pixels, p3_background, 0));
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn recording_workers_start_per_cache_and_join_when_the_presenter_closes_or_drops() {
    let baseline = threads_named(VECTOR_THREAD_PREFIX);
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window, WIDTH, HEIGHT);
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline,
        "no worker before vectors"
    );
    let frame = layered_scene(WIDTH, HEIGHT, BLUE);
    presenter.present_vector(&frame).unwrap();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline + RECORDERS_PER_CACHE,
        "the blocking cache owns four persistent recorders"
    );
    presenter.present_vector(&frame).unwrap();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline + RECORDERS_PER_CACHE,
        "recorders persist across frames"
    );
    let tickets: Vec<_> = (0..3)
        .map(|_| presenter.submit_vector(&frame).unwrap())
        .collect();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline + 4 * RECORDERS_PER_CACHE,
        "each of three flight slots owns its own recorders"
    );
    for ticket in tickets {
        presenter.wait_vector(ticket).unwrap();
    }
    presenter.close().unwrap();
    assert!(
        threads_settle_to(VECTOR_THREAD_PREFIX, baseline),
        "close joins every recorder"
    );

    let mut dropped = presenter_for_drop(&window);
    let pending = dropped.submit_vector(&frame).unwrap();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline + RECORDERS_PER_CACHE
    );
    let _ = pending;
    drop(dropped);
    assert!(
        threads_settle_to(VECTOR_THREAD_PREFIX, baseline),
        "dropping a presenter with an uncollected ticket still retires and joins"
    );
    assert_no_gpu_node();
}

fn presenter_for_drop(window: &Arc<XcbWindow>) -> VulkanPresenter {
    presenter(window, WIDTH, HEIGHT)
}
