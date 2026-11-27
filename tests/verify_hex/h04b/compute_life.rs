//! Module: hex_toolkit.tests.verify_hex.h04b.compute_life
//! Purpose: Prove headless Vulkan vector compute lifecycles and bounds: one painter and its
//! persistent recorders per renderer until drop, recording bands for short and tall frames,
//! geometry uploads that grow and shrink, the three-entry GPU ICC resource cache under more
//! profiles than entries, ICC curve-work admission before dispatch or export allocation, and
//! automatic backend switching with owned results.
//! Created: 2026-11-25
//! Architecture: Every GPU frame is compared with the CPU raster (or CPU ICC raster) within the
//! documented single-precision tolerance. Recorder threads are counted by kernel name; DMA_BUF
//! export is only driven into refusals that precede any exportable allocation.

use crate::hex_h04b_support::*;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::icc::IccProfile;
use hex_toolkit::renderer::{GpuRenderError, RenderBackend, RenderFallback, Renderer};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_cpu::render_vector_cpu_with_icc;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{
    VectorClipRect, VectorCompositing, VectorCoverage, VectorFill, VectorGradientSpread,
    VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill, VectorRadialGradient,
    VectorScene,
};
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufError, VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use hex_toolkit::vulkan::presentation::MAX_NATIVE_ICC_CURVE_WORK;
use hex_toolkit::vulkan::{
    MAX_VECTOR_RECORDING_WORKERS, VECTOR_WORKGROUP_SIDE, VulkanError, VulkanRenderer,
    VulkanShaderKind,
};
use std::sync::Arc;

fn recorders() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(MAX_VECTOR_RECORDING_WORKERS)
}

fn translucent(pixel: RgbaPixel, alpha: f64) -> ProfiledColor {
    ProfiledColor::new(srgb(pixel).channels(), alpha, RgbProfile::Srgb).unwrap()
}

fn stop(offset: f64, pixel: RgbaPixel) -> VectorGradientStop {
    VectorGradientStop {
        offset,
        color: srgb(pixel),
    }
}

/// Solid, translucent, linear and radial content with a clip, sized to the frame.
fn mixed_scene(width: u32, height: u32, compositing: VectorCompositing) -> VectorScene {
    let (w, h) = (f64::from(width), f64::from(height));
    let stops = vec![stop(0.0, RED), stop(0.5, GREEN), stop(1.0, BLUE)];
    let linear = VectorLinearGradient::new(
        hex_toolkit::vector_path::PathPoint::new(0.0, 0.0).unwrap(),
        hex_toolkit::vector_path::PathPoint::new(w, h).unwrap(),
        VectorGradientSpread::Reflect,
        stops.clone(),
    )
    .unwrap();
    let radial = VectorRadialGradient::new(
        hex_toolkit::vector_path::PathPoint::new(w / 2.0, h / 2.0).unwrap(),
        (w.min(h) / 3.0).max(1.0),
        VectorGradientSpread::Repeat,
        stops,
    )
    .unwrap();
    let fills = [
        VectorPaintFill {
            path: rectangle(0.0, 0.0, w, h / 2.0),
            paint: VectorPaint::LinearGradient(linear),
            rule: PathFillRule::NonZero,
        }
        .unclipped(),
        VectorPaintFill {
            path: polygon(&[(0.5, h - 0.5), (w / 2.0, 0.5), (w - 0.5, h - 0.5)]),
            paint: VectorPaint::RadialGradient(radial),
            rule: PathFillRule::EvenOdd,
        }
        .with_clip(VectorClipRect::new(1.0, 0.0, w - 1.0, h - 0.5).unwrap()),
        VectorPaintFill {
            path: rectangle(w / 4.0, h / 4.0, w / 2.0, h / 2.0),
            paint: VectorPaint::Solid(translucent(RgbaPixel::new(250, 200, 20, 255), 0.6)),
            rule: PathFillRule::NonZero,
        }
        .unclipped(),
    ];
    VectorScene::prepare_clipped_paints(
        dims(width, height),
        RgbaPixel::new(30, 30, 60, 255),
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &fills,
    )
    .unwrap()
    .with_compositing(compositing)
}

fn compare(renderer: &VulkanRenderer, scene: &VectorScene) {
    let gpu = renderer.render_vector(scene).unwrap();
    assert_eq!(gpu.dimensions(), scene.dimensions());
    assert_pixels_close(gpu.pixels(), cpu(scene).pixels(), GPU_TOLERANCE);
}

#[test]
fn vector_renderers_own_one_painter_and_recorders_until_drop() {
    let baseline = threads_named(VECTOR_THREAD_PREFIX);
    let renderer = lavapipe();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline,
        "painters start lazily"
    );
    renderer
        .prepare_shader(VulkanShaderKind::VectorFill)
        .unwrap();
    let workers = recorders();
    assert_eq!(
        threads_named(VECTOR_THREAD_PREFIX),
        baseline + workers,
        "dispatch-base devices record on persistent private workers"
    );
    // One workgroup row records inline; more rows split into bands.
    for height in [
        1,
        VECTOR_WORKGROUP_SIDE,
        VECTOR_WORKGROUP_SIDE + 1,
        3 * VECTOR_WORKGROUP_SIDE,
        96,
    ] {
        for compositing in [
            VectorCompositing::QuantizedLayers,
            VectorCompositing::LinearSamples,
        ] {
            compare(&renderer, &mixed_scene(24, height, compositing));
        }
    }
    assert_eq!(threads_named(VECTOR_THREAD_PREFIX), baseline + workers);
    let earlier = renderer
        .render_vector(&mixed_scene(24, 40, VectorCompositing::QuantizedLayers))
        .unwrap();
    drop(renderer);
    assert!(
        threads_settle_to(VECTOR_THREAD_PREFIX, baseline),
        "dropping the renderer joins its recorders"
    );
    let again = lavapipe();
    let repeated = again
        .render_vector(&mixed_scene(24, 40, VectorCompositing::QuantizedLayers))
        .unwrap();
    assert_eq!(
        repeated.pixels(),
        earlier.pixels(),
        "fresh owners render identically"
    );
    assert_eq!(
        earlier.dimensions(),
        dims(24, 40),
        "readbacks outlive their renderer"
    );
    drop(again);
    assert!(threads_settle_to(VECTOR_THREAD_PREFIX, baseline));
    assert_no_gpu_node();
}

fn many_fills(width: u32, height: u32, count: usize) -> VectorScene {
    let fills: Vec<VectorFill> = (0..count)
        .map(|index| {
            let x = (index % width as usize) as f64;
            let y = ((index / width as usize) % height as usize) as f64;
            let color = [RED, GREEN, BLUE][index % 3];
            solid(rectangle(x, y, 1.0, 1.0), color)
        })
        .collect();
    scene(
        width,
        height,
        RgbaPixel::new(9, 9, 9, 255),
        VectorCoverage::Center,
        &fills,
    )
}

#[test]
fn geometry_uploads_grow_and_shrink_with_scene_storage_on_one_renderer() {
    let renderer = lavapipe();
    let tiny = scene(1, 1, BLUE, VectorCoverage::Center, &[]);
    let empty_path = scene(
        4,
        4,
        GREEN,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(1.0, 1.0), (3.0, 1.0), (2.0, 1.0)]), RED)],
    );
    let large = many_fills(32, 16, 512);
    let small = many_fills(8, 2, 3);
    assert!(large.storage_bytes() > small.storage_bytes());
    for prepared in [&tiny, &large, &small, &empty_path, &large, &tiny] {
        compare(&renderer, prepared);
    }
    let zero_area = renderer.render_vector(&empty_path).unwrap();
    assert!(
        zero_area.pixels().iter().all(|pixel| *pixel == GREEN),
        "a degenerate path covers nothing"
    );
    let single = renderer.render_vector(&tiny).unwrap();
    assert_eq!(single.pixels(), [BLUE]);
    assert!(renderer.is_available());
    assert_no_gpu_node();
}

fn profile_with(curve: IccCurveSpec) -> Arc<IccProfile> {
    Arc::new(
        IccProfile::parse(&icc_bytes(
            SRGB_D50_PRIMARIES,
            [curve.clone(), curve.clone(), curve],
        ))
        .unwrap(),
    )
}

fn icc_tolerance(output: &VulkanDmaBufIccOutput) -> u8 {
    // Bisection and sampled inversions are approximate in binary32 (documented); analytic,
    // linear and gamma inversions stay within the ordinary one-byte GPU tolerance.
    let approximate = output.info().curves.iter().any(|curve| {
        matches!(
            curve,
            hex_toolkit::vulkan::presentation::NativeIccCurve::Parametric {
                analytic: false,
                ..
            } | hex_toolkit::vulkan::presentation::NativeIccCurve::Sampled { .. }
        )
    });
    if approximate {
        GPU_TOLERANCE + 1
    } else {
        GPU_TOLERANCE
    }
}

#[test]
fn gpu_icc_cache_alternates_more_profiles_than_entries_with_exact_results() {
    let renderer = lavapipe();
    let profiles = [
        srgb_icc(),
        linear_icc(),
        profile_with(IccCurveSpec::Gamma(0x0233)),
        profile_with(IccCurveSpec::Sampled(vec![0, 9000, 26000, 65535])),
    ];
    let outputs: Vec<VulkanDmaBufIccOutput> = profiles
        .iter()
        .map(|profile| VulkanDmaBufIccOutput::new(profile).unwrap())
        .collect();
    let prepared = mixed_scene(16, 12, VectorCompositing::QuantizedLayers);
    let references: Vec<_> = profiles
        .iter()
        .map(|profile| render_vector_cpu_with_icc(&prepared, Arc::clone(profile)).unwrap())
        .collect();
    // Four identities through three entries: every eviction rebuilds before publishing.
    for index in [0usize, 1, 2, 3, 0, 1, 3, 2, 0, 0] {
        let gpu = renderer
            .render_vector_gpu_icc(&prepared, &outputs[index])
            .unwrap();
        assert_pixels_close(
            gpu.pixels(),
            references[index].pixels(),
            icc_tolerance(&outputs[index]),
        );
    }
    // A clone shares its identity; a fresh preparation of the same profile is a new entry.
    let clone = outputs[1].clone();
    assert_eq!(clone.info().id, outputs[1].info().id);
    let fresh = VulkanDmaBufIccOutput::new(&profiles[1]).unwrap();
    assert_ne!(fresh.info().id, outputs[1].info().id);
    for output in [&clone, &fresh] {
        let gpu = renderer.render_vector_gpu_icc(&prepared, output).unwrap();
        assert_pixels_close(gpu.pixels(), references[1].pixels(), GPU_TOLERANCE);
    }
    // Ordinary frames between ICC frames keep their own pipeline.
    compare(&renderer, &prepared);
    let linear = mixed_scene(16, 12, VectorCompositing::LinearSamples);
    let gpu = renderer
        .render_vector_gpu_icc(&linear, &outputs[0])
        .unwrap();
    let reference = render_vector_cpu_with_icc(&linear, Arc::clone(&profiles[0])).unwrap();
    assert_pixels_close(gpu.pixels(), reference.pixels(), GPU_TOLERANCE);
    drop(outputs);
    assert_eq!(
        Arc::strong_count(&profiles[2]),
        2,
        "the renderer cache still owns the prepared output of an evicted-or-live entry"
    );
    drop((clone, fresh));
    drop(renderer);
    for profile in &profiles {
        assert_eq!(
            Arc::strong_count(profile),
            1,
            "dropping the renderer releases its cache"
        );
    }
    assert_no_gpu_node();
}

#[test]
fn icc_curve_work_is_admitted_before_dispatch_or_any_export_allocation() {
    let renderer = lavapipe();
    let sampled = VulkanDmaBufIccOutput::new(&profile_with(IccCurveSpec::Sampled(vec![
        0, 9000, 26000, 65535,
    ])))
    .unwrap();
    let per_pixel = sampled.info().curve_work_per_pixel;
    let side = 2048u32;
    let pixels = u64::from(side) * u64::from(side);
    assert!(pixels * per_pixel > MAX_NATIVE_ICC_CURVE_WORK);
    let oversized = scene(side, side, BLUE, VectorCoverage::Center, &[]);
    assert!(matches!(
        renderer.render_vector_gpu_icc(&oversized, &sampled),
        Err(VulkanError::ComputeUnavailable(_))
    ));
    let before = udmabuf_descriptors();
    match renderer.render_vector_dma_buf_with_icc(
        &oversized,
        VulkanDmaBufFormat::Rgba8888,
        &sampled,
    ) {
        Err(VulkanDmaBufError::Unsupported(reason)) => assert!(reason.contains("curve-work")),
        other => panic!("export must refuse before allocation: {other:?}"),
    }
    let translucent = scene(
        4,
        4,
        RgbaPixel::new(1, 2, 3, 4),
        VectorCoverage::Center,
        &[],
    );
    for format in [VulkanDmaBufFormat::Rgba8888, VulkanDmaBufFormat::Bgra8888] {
        assert!(matches!(
            renderer.render_vector_dma_buf_with_format(&translucent, format),
            Err(VulkanDmaBufError::Unsupported(_))
        ));
        assert!(matches!(
            renderer.render_vector_dma_buf_with_icc(&translucent, format, &sampled),
            Err(VulkanDmaBufError::Unsupported(_))
        ));
    }
    assert_eq!(udmabuf_descriptors(), before, "refusals open nothing");
    assert_eq!(
        threads_named("hex-dma-buf-ret"),
        0,
        "the retirement worker starts only once an export is admitted"
    );
    // The same device still renders after every refusal.
    let small = mixed_scene(8, 8, VectorCompositing::QuantizedLayers);
    let gpu = renderer.render_vector_gpu_icc(&small, &sampled).unwrap();
    let reference =
        render_vector_cpu_with_icc(&small, Arc::clone(sampled.profile_owner())).unwrap();
    assert_pixels_close(gpu.pixels(), reference.pixels(), icc_tolerance(&sampled));
    assert!(renderer.is_available());
    assert_no_gpu_node();
}

#[test]
fn automatic_renderers_switch_backends_and_return_owned_frames_without_copies() {
    let mut renderer = Renderer::software();
    let prepared = VectorScene::prepare(
        dims(6, 4),
        RgbaPixel::new(90, 140, 200, 255),
        RgbProfile::DisplayP3,
        VectorCoverage::FourSamples,
        &[VectorFill {
            path: polygon(&[(0.5, 0.5), (5.5, 1.0), (2.0, 3.5)]),
            color: ProfiledColor::from_pixel(RED, RgbProfile::DisplayP3),
            rule: PathFillRule::NonZero,
        }],
    )
    .unwrap();
    let cpu_frame = renderer.render_vector(&prepared).unwrap();
    assert_eq!(cpu_frame.report.backend, RenderBackend::Cpu);
    assert_eq!(
        cpu_frame.report.fallback,
        Some(RenderFallback::SoftwareRequested)
    );
    assert!(matches!(
        renderer.prepare_vulkan_shader(VulkanShaderKind::VectorFill),
        Err(GpuRenderError::Unavailable(
            RenderFallback::SoftwareRequested
        ))
    ));
    renderer.retry_vulkan().unwrap();
    assert!(renderer.vulkan_info().unwrap().software_device);
    let gpu_frame = renderer.render_vector(&prepared).unwrap();
    assert_eq!(gpu_frame.report.backend, RenderBackend::VulkanSoftware);
    assert!(gpu_frame.report.fallback.is_none());
    assert_eq!(
        gpu_frame.report.device_name.as_deref(),
        Some(renderer.vulkan_info().unwrap().device_name.as_str())
    );
    for frame in [&cpu_frame, &gpu_frame] {
        assert_eq!(frame.output_profile, RgbProfile::DisplayP3);
        assert_eq!(frame.coverage, VectorCoverage::FourSamples);
        assert_eq!(frame.report.compositing, VectorCompositing::QuantizedLayers);
    }
    assert_pixels_close(
        gpu_frame.surface().pixels(),
        cpu_frame.surface().pixels(),
        GPU_TOLERANCE,
    );
    drop(prepared);
    drop(renderer);
    let address = gpu_frame.surface().pixels().as_ptr();
    let surface = gpu_frame.into_surface();
    assert_eq!(
        surface.pixels().as_ptr(),
        address,
        "into_surface moves the storage"
    );
    let address = cpu_frame.surface().pixels().as_ptr();
    assert_eq!(cpu_frame.into_surface().pixels().as_ptr(), address);
    assert_no_gpu_node();
}
