//! Module: hex_toolkit.tests.verify_hex.h04b.native_more
//! Purpose: Prove native vector cache reuse and flight image reuse with readback: alternating
//! geometry sizes and interleaved clears on one presenter, more ticket flights than swapchain
//! images, timestamp instrumentation that survives recreation, and Display P3 fills that clip at
//! encoding while same-profile backgrounds keep their bytes on both native paths.
//! Created: 2026-11-25
//! Architecture: One xcb window per test on the runner's Xvfb; every frame's expected pixels come
//! from the CPU raster or independent ProfiledColor conversion and are read back with GetImage.

use crate::hex_h04b_support::*;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{VectorCoverage, VectorFill, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NATIVE_VECTOR_FRAME_SLOTS, VulkanPresentationContext, VulkanPresenter,
};
use std::sync::Arc;

const WIDTH: u16 = 24;
const HEIGHT: u16 = 16;
/// Ticket flights per scenario: more than both the slot count and the swapchain image count.
const FLIGHTS: usize = 7;

fn presenter(window: &Arc<XcbWindow>) -> VulkanPresenter {
    VulkanPresentationContext::for_window(window.native())
        .unwrap()
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap()
}

/// A scene whose geometry storage grows with the fill count.
fn grid(count: usize, background: RgbaPixel) -> VectorScene {
    let fills: Vec<VectorFill> = (0..count)
        .map(|index| {
            let x = (index % usize::from(WIDTH)) as f64;
            let y = ((index / usize::from(WIDTH)) % usize::from(HEIGHT)) as f64;
            solid(
                rectangle(x + 0.25, y + 0.25, 0.75, 0.75),
                [RED, GREEN, BLUE][index % 3],
            )
        })
        .collect();
    scene(
        u32::from(WIDTH),
        u32::from(HEIGHT),
        background,
        VectorCoverage::FourSamples,
        &fills,
    )
}

fn shows(window: &XcbWindow, expected: &VectorScene) {
    let reference = cpu(expected);
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| {
        rgb_close(pixels, reference.pixels(), GPU_TOLERANCE)
    });
    assert!(
        rgb_close(&pixels, reference.pixels(), GPU_TOLERANCE),
        "window differs from the CPU frame"
    );
}

#[test]
fn native_vector_caches_survive_alternating_geometry_sizes_and_interleaved_clears() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window);
    let large = grid(300, RgbaPixel::new(20, 20, 20, 255));
    let small = grid(2, RgbaPixel::new(200, 200, 200, 255));
    let medium = grid(40, RgbaPixel::new(90, 30, 120, 255));
    assert!(large.storage_bytes() > medium.storage_bytes());
    for frame in [&small, &large, &small, &medium, &large] {
        presenter.present_vector(frame).unwrap();
        shows(&window, frame);
        presenter.present_clear(GREEN).unwrap();
        let cleared = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, GREEN, 0));
        assert!(
            all_close(&cleared, GREEN, 0),
            "graphics-only clears stay available"
        );
        let ticket = presenter.submit_vector(frame).unwrap();
        presenter.wait_vector(ticket).unwrap();
        shows(&window, frame);
    }
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn flights_reuse_swapchain_images_beyond_their_count_and_keep_timestamps_after_recreation() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window);
    let frames: Vec<VectorScene> = (0..FLIGHTS)
        .map(|index| grid(index * 5 + 1, [RED, GREEN, BLUE][index % 3]))
        .collect();
    let mut images = std::collections::BTreeSet::new();
    let mut capability = None;
    for frame in &frames {
        let ticket = presenter.submit_vector(frame).unwrap();
        let report = presenter.wait_vector(ticket).unwrap();
        images.insert(report.presentation.image_index);
        let measured = report.gpu_timestamps.expect("instrumented flight");
        assert!(capability.is_none_or(|known| known == measured.capability()));
        capability = Some(measured.capability());
        shows(&window, frame);
    }
    assert!(
        images.len() >= 2,
        "flights rotate through swapchain images: {images:?}"
    );
    // Pairs in flight: each new acquisition may qualify an older slot sharing its image.
    for pair in frames.chunks(2) {
        let tickets: Vec<_> = pair
            .iter()
            .map(|frame| presenter.submit_vector(frame).unwrap())
            .collect();
        for ticket in tickets {
            assert!(
                presenter
                    .wait_vector(ticket)
                    .unwrap()
                    .gpu_timestamps
                    .is_some()
            );
        }
        shows(&window, pair.last().unwrap());
    }
    presenter
        .recreate(dims(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    let tickets: Vec<_> = (0..NATIVE_VECTOR_FRAME_SLOTS)
        .map(|index| presenter.submit_vector(&frames[index]).unwrap())
        .collect();
    for ticket in tickets {
        let report = presenter.wait_vector(ticket).unwrap();
        assert_eq!(
            report.gpu_timestamps.map(|measured| measured.capability()),
            capability
        );
    }
    shows(&window, &frames[NATIVE_VECTOR_FRAME_SLOTS - 1]);
    let flights = presenter.vector_flights();
    assert_eq!((flights.leased, flights.unresolved), (0, 0));
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn display_p3_fills_clip_at_encoding_and_srgb_backgrounds_keep_bytes_on_both_paths() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window);
    let saturated = RgbaPixel::new(255, 0, 0, 255);
    let conversion =
        ProfiledColor::from_pixel(saturated, RgbProfile::DisplayP3).convert(RgbProfile::Srgb);
    assert!(conversion.gamut_clipped, "P3 red lies outside sRGB");
    let clipped = conversion.color.to_pixel();
    let background = RgbaPixel::new(70, 110, 160, 255);
    let p3_scene = VectorScene::prepare(
        dims(u32::from(WIDTH), u32::from(HEIGHT)),
        background,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[VectorFill {
            path: rectangle(0.0, 0.0, 12.0, 16.0),
            color: ProfiledColor::from_pixel(saturated, RgbProfile::DisplayP3),
            rule: PathFillRule::NonZero,
        }],
    )
    .unwrap();
    let mut expected = vec![background; usize::from(WIDTH) * usize::from(HEIGHT)];
    for row in expected.chunks_mut(usize::from(WIDTH)) {
        row[..12].fill(clipped);
    }
    let reference = cpu(&p3_scene);
    assert_eq!(
        reference.pixels(),
        expected.as_slice(),
        "the CPU clips P3 red the same way"
    );
    presenter.present_vector(&p3_scene).unwrap();
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| {
        rgb_close(pixels, &expected, GPU_TOLERANCE)
    });
    assert!(rgb_close(&pixels, &expected, GPU_TOLERANCE));
    assert!(
        pixels
            .iter()
            .skip(12)
            .take(12)
            .all(|pixel| *pixel == background),
        "same-profile background bytes are kept exactly"
    );
    presenter.present_clear(BLUE).unwrap();
    let ticket = presenter.submit_vector(&p3_scene).unwrap();
    presenter.wait_vector(ticket).unwrap();
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| {
        rgb_close(pixels, &expected, GPU_TOLERANCE)
    });
    assert!(
        rgb_close(&pixels, &expected, GPU_TOLERANCE),
        "the ticket path converts identically"
    );
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn xlib_windows_present_clears_and_vectors_like_xcb_windows() {
    let reader = XcbWindow::open(1, 1);
    let window = XlibWindow::open(WIDTH, HEIGHT);
    let catalog = VulkanPresentationContext::for_window(window.native()).unwrap();
    assert_eq!(
        catalog.surface_kind(),
        hex_toolkit::vulkan::presentation::PresentationSurfaceKind::Xlib
    );
    let mut presenter = catalog
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    let report = presenter.present_clear(GREEN).unwrap();
    assert_eq!(
        report.surface_kind,
        hex_toolkit::vulkan::presentation::PresentationSurfaceKind::Xlib
    );
    assert_eq!(report.format, ash::vk::Format::B8G8R8A8_UNORM);
    let mut last = Vec::new();
    assert!(eventually(|| {
        last = reader.image(window.id(), WIDTH, HEIGHT).unwrap_or_default();
        !last.is_empty() && all_close(&last, GREEN, 0)
    }));
    let frame = grid(60, RgbaPixel::new(10, 60, 90, 255));
    let ticket = presenter.submit_vector(&frame).unwrap();
    presenter.wait_vector(ticket).unwrap();
    let reference = cpu(&frame);
    assert!(eventually(|| {
        last = reader.image(window.id(), WIDTH, HEIGHT).unwrap_or_default();
        rgb_close(&last, reference.pixels(), GPU_TOLERANCE)
    }));
    presenter.close().unwrap();
    assert_eq!(Arc::strong_count(&window), 1);
    assert_no_gpu_node();
}

#[test]
fn one_window_hosts_successive_presenters_closed_dropped_or_abandoned_with_tickets() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let colors = [RED, GREEN, BLUE];
    for (generation, color) in colors.into_iter().enumerate() {
        let mut presenter = presenter(&window);
        presenter.present_clear(color).unwrap();
        let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| all_close(pixels, color, 0));
        assert!(
            all_close(&pixels, color, 0),
            "presenter {generation} owns the window now"
        );
        let frame = grid(generation * 20 + 3, color);
        let ticket = presenter.submit_vector(&frame).unwrap();
        match generation {
            0 => {
                presenter.wait_vector(ticket).unwrap();
                presenter.close().unwrap();
            }
            1 => drop(presenter),
            _ => {
                let report = presenter.close_with_timings();
                assert!(report.closed(), "close retires the abandoned ticket");
            }
        }
        shows(&window, &frame);
        assert_eq!(
            Arc::strong_count(&window),
            1,
            "the surface released the window"
        );
    }
    assert_no_gpu_node();
}

#[test]
fn one_pixel_swapchains_present_clears_and_vectors_on_window_and_headless_surfaces() {
    let window = XcbWindow::open(1, 1);
    let mut presenter = VulkanPresentationContext::for_window(window.native())
        .unwrap()
        .create(selection(1, 1))
        .unwrap();
    presenter.present_clear(RED).unwrap();
    assert!(all_close(
        &window.wait_pixels(1, 1, |pixels| all_close(pixels, RED, 0)),
        RED,
        0
    ));
    let dot = scene(
        1,
        1,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(rectangle(0.0, 0.0, 0.5, 1.0), GREEN)],
    );
    presenter.present_vector(&dot).unwrap();
    let reference = cpu(&dot);
    let pixels = window.wait_pixels(1, 1, |pixels| {
        rgb_close(pixels, reference.pixels(), GPU_TOLERANCE)
    });
    assert!(rgb_close(&pixels, reference.pixels(), GPU_TOLERANCE));
    let ticket = presenter.submit_vector(&dot).unwrap();
    assert!(
        presenter
            .wait_vector(ticket)
            .unwrap()
            .gpu_timestamps
            .is_some()
    );
    presenter.close().unwrap();
    let mut headless = VulkanPresentationContext::new(
        hex_toolkit::vulkan::presentation::PresentationSurfaceKind::Headless,
    )
    .unwrap()
    .create(selection(1, 1))
    .unwrap();
    assert_eq!(headless.image_dimensions(), Some(dims(1, 1)));
    headless.present_vector(&dot).unwrap();
    let ticket = headless.submit_vector(&dot).unwrap();
    headless.wait_vector(ticket).unwrap();
    headless.recreate(dims(2, 1)).unwrap();
    headless.present_clear(GREEN).unwrap();
    headless.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn premultiplied_windows_store_profile_converted_bytes_premultiplied_once() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    // SAFETY of the declaration: the visual has no alpha, so the stored RGB is read back as is.
    #[allow(unsafe_code)]
    let native = unsafe {
        window.native().with_inherited_alpha(
            hex_toolkit::vulkan::presentation::PresentationInheritedAlpha::Premultiplied,
        )
    };
    let options = hex_toolkit::vulkan::presentation::PresentationSurfaceOptions {
        alpha: hex_toolkit::vulkan::presentation::PresentationAlphaMode::Transparent,
        ..Default::default()
    };
    let mut presenter = VulkanPresentationContext::for_window(native)
        .unwrap()
        .with_surface_options(options)
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    let background = RgbaPixel::new(90, 140, 200, 128);
    let p3_scene = VectorScene::prepare(
        dims(u32::from(WIDTH), u32::from(HEIGHT)),
        background,
        RgbProfile::DisplayP3,
        VectorCoverage::Center,
        &[],
    )
    .unwrap();
    let converted = ProfiledColor::from_pixel(background, RgbProfile::DisplayP3)
        .convert(RgbProfile::Srgb)
        .color
        .to_pixel();
    let premultiply =
        |channel: u8| ((u32::from(channel) * u32::from(background.alpha) + 127) / 255) as u8;
    let expected = RgbaPixel::new(
        premultiply(converted.red),
        premultiply(converted.green),
        premultiply(converted.blue),
        u8::MAX,
    );
    for submit in [false, true] {
        if submit {
            let ticket = presenter.submit_vector(&p3_scene).unwrap();
            presenter.wait_vector(ticket).unwrap();
        } else {
            presenter.present_vector(&p3_scene).unwrap();
        }
        let pixels = window.wait_pixels(WIDTH, HEIGHT, |pixels| {
            all_close(pixels, expected, GPU_TOLERANCE)
        });
        assert!(
            all_close(&pixels, expected, GPU_TOLERANCE),
            "converted then premultiplied once: {:?} vs {expected:?}",
            pixels[0]
        );
        presenter.present_clear(GREEN).unwrap();
    }
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn maximum_geometry_scenes_upload_whole_word_ranges_on_both_native_paths() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = presenter(&window);
    let fills: Vec<VectorFill> = (0..hex_toolkit::vector_render::MAX_VECTOR_FILL_JOBS)
        .map(|index| {
            let x = (index % usize::from(WIDTH)) as f64 * 0.97;
            let y = (index / usize::from(WIDTH) % usize::from(HEIGHT)) as f64 * 0.93;
            solid(rectangle(x, y, 1.4, 1.2), [RED, GREEN, BLUE][index % 3])
        })
        .collect();
    let maximal = scene(
        u32::from(WIDTH),
        u32::from(HEIGHT),
        RgbaPixel::new(3, 3, 3, 255),
        VectorCoverage::FourSamples,
        &fills,
    );
    let tiny = grid(1, RgbaPixel::new(250, 250, 250, 255));
    for frame in [&maximal, &tiny, &maximal] {
        presenter.present_vector(frame).unwrap();
        shows(&window, frame);
        let ticket = presenter.submit_vector(frame).unwrap();
        presenter.wait_vector(ticket).unwrap();
        shows(&window, frame);
    }
    presenter.close().unwrap();
    assert_no_gpu_node();
}
