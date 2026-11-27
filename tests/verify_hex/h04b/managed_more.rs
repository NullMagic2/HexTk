//! Module: hex_toolkit.tests.verify_hex.h04b.managed_more
//! Purpose: Prove managed ICC output lifecycles: the three final policies repeated across a
//! software-to-Vulkan backend switch with exact profile identity, CPU encoding after the
//! built-in raster for vectors and rectangles, and custom readback factories that refuse native
//! and managed outputs at every point of the queue lifecycle while readback keeps serving.
//! Created: 2026-11-25
//! Architecture: CPU final output is the reference for GPU final output; custom factories count
//! their invocations so refusals provably never reach the readback callback.

use crate::hex_h04b_support::*;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::managed_renderer::{
    ManagedVectorFinalFrame, ManagedVectorFinalPolicy, ManagedVectorGpuRefusal,
};
use hex_toolkit::renderer::{FillMode, GpuRenderError, RenderFill, RenderSettings, Renderer};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_cpu::render_vector_cpu_with_icc;
use hex_toolkit::vector_queue::{VectorFrame, VectorFrameQueue, VectorQueueError};
use hex_toolkit::vector_render::{VectorCompositing, VectorCoverage, VectorScene};
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn translucent_scene(compositing: VectorCompositing) -> VectorScene {
    let color = ProfiledColor::new([0.9, 0.4, 0.1], 0.5, RgbProfile::Srgb).unwrap();
    scene(
        8,
        6,
        RgbaPixel::new(30, 120, 200, 180),
        VectorCoverage::FourSamples,
        &[hex_toolkit::vector_render::VectorFill {
            path: polygon(&[(0.5, 0.5), (7.5, 1.0), (2.0, 5.5)]),
            color,
            rule: hex_toolkit::vector_path::PathFillRule::NonZero,
        }],
    )
    .with_compositing(compositing)
}

#[test]
fn final_policies_repeat_across_a_backend_switch_with_exact_profile_identity() {
    let profile = srgb_icc();
    let mut renderer = Renderer::software();
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        let prepared = translucent_scene(compositing);
        let reference = render_vector_cpu_with_icc(&prepared, Arc::clone(&profile)).unwrap();
        let cpu_only = renderer
            .render_vector_with_icc_final(
                &prepared,
                Arc::clone(&profile),
                ManagedVectorFinalPolicy::CpuFinal,
            )
            .unwrap();
        assert_eq!(cpu_only.surface().pixels(), reference.pixels());
        let preferred = renderer
            .render_vector_with_icc_final(
                &prepared,
                Arc::clone(&profile),
                ManagedVectorFinalPolicy::PreferGpuFinal,
            )
            .unwrap();
        assert!(
            matches!(preferred, ManagedVectorFinalFrame::Cpu(_)),
            "no device: CPU fallback"
        );
        let required = renderer
            .render_vector_with_icc_final(
                &prepared,
                Arc::clone(&profile),
                ManagedVectorFinalPolicy::RequireGpuFinal,
            )
            .unwrap_err();
        assert!(
            required.cpu_error.is_none(),
            "RequireGpuFinal never substitutes the CPU"
        );
        assert!(matches!(
            required.gpu_refusal,
            Some(ManagedVectorGpuRefusal::Render(
                GpuRenderError::Unavailable(_)
            ))
        ));
    }
    renderer.retry_vulkan().unwrap();
    for _ in 0..2 {
        for compositing in [
            VectorCompositing::QuantizedLayers,
            VectorCompositing::LinearSamples,
        ] {
            let prepared = translucent_scene(compositing);
            let reference = render_vector_cpu_with_icc(&prepared, Arc::clone(&profile)).unwrap();
            for policy in [
                ManagedVectorFinalPolicy::PreferGpuFinal,
                ManagedVectorFinalPolicy::RequireGpuFinal,
            ] {
                match renderer
                    .render_vector_with_icc_final(&prepared, Arc::clone(&profile), policy)
                    .unwrap()
                {
                    ManagedVectorFinalFrame::Gpu(frame) => {
                        assert!(Arc::ptr_eq(&frame.output_profile, &profile));
                        assert!(frame.device.software_device);
                        assert_pixels_close(
                            frame.surface.pixels(),
                            reference.pixels(),
                            GPU_TOLERANCE,
                        );
                    }
                    other => panic!("GPU final output expected: {other:?}"),
                }
            }
            let cpu_only = renderer
                .render_vector_with_icc_final(
                    &prepared,
                    Arc::clone(&profile),
                    ManagedVectorFinalPolicy::CpuFinal,
                )
                .unwrap();
            assert_eq!(
                cpu_only.surface().pixels(),
                reference.pixels(),
                "CpuFinal stays on the CPU"
            );
        }
    }
    drop(renderer);
    assert_eq!(Arc::strong_count(&profile), 1);
    assert_no_gpu_node();
}

#[test]
fn cpu_encoding_follows_the_builtin_raster_for_vectors_and_rectangles_on_both_backends() {
    let profile = linear_icc();
    let prepared = translucent_scene(VectorCompositing::QuantizedLayers);
    let fills = [RenderFill {
        rectangle: rect(1, 1, 3, 2),
        color: ProfiledColor::new([0.2, 0.8, 0.4], 0.6, RgbProfile::Srgb).unwrap(),
        mode: FillMode::SourceOver,
    }];
    let background = ProfiledColor::from_pixel(RgbaPixel::new(200, 50, 50, 255), RgbProfile::Srgb);
    let mut results = Vec::new();
    for renderer in [Renderer::software(), Renderer::new()] {
        let working = renderer.render_vector(&prepared).unwrap().into_surface();
        let encoded = renderer
            .render_vector_with_icc(&prepared, Arc::clone(&profile))
            .unwrap();
        for (raw, out) in working.pixels().iter().zip(encoded.pixels()) {
            assert_eq!(
                raw.alpha, out.alpha,
                "alpha is kept through the output stage"
            );
            let expected = profile
                .from_color(ProfiledColor::from_pixel(*raw, RgbProfile::Srgb))
                .unwrap()
                .channels
                .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            assert_eq!(
                [out.red, out.green, out.blue],
                expected,
                "encoding follows the eight-bit raster"
            );
        }
        let rectangles = renderer
            .render_with_icc(
                dims(5, 4),
                background,
                &fills,
                RenderSettings::default(),
                Arc::clone(&profile),
            )
            .unwrap();
        assert_eq!(rectangles.dimensions(), dims(5, 4));
        results.push((encoded, rectangles));
    }
    assert_pixels_close(results[0].0.pixels(), results[1].0.pixels(), GPU_TOLERANCE);
    assert_pixels_close(results[0].1.pixels(), results[1].1.pixels(), GPU_TOLERANCE);
    assert_eq!(
        Arc::strong_count(&profile),
        1,
        "CPU encoding retains no profile"
    );
    assert_no_gpu_node();
}

#[test]
fn custom_readback_factories_refuse_native_and_managed_outputs_through_the_whole_lifecycle() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let queue = VectorFrameQueue::with_factory(FrameQueueMode::Fifo, move || {
        let renderer = Renderer::software();
        Ok(move |scene: &VectorScene| {
            counter.fetch_add(1, Ordering::SeqCst);
            let frame = renderer
                .render_vector(scene)
                .map_err(VectorQueueError::Render)?;
            Ok(VectorFrame {
                frame,
                device: None,
            })
        })
    })
    .unwrap();
    let profile = srgb_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let prepared = Arc::new(translucent_scene(VectorCompositing::QuantizedLayers));
    let opaque = Arc::new(scene(4, 4, BLUE, VectorCoverage::Center, &[]));
    for round in 0..2 {
        let mut readback = queue.submit(Arc::clone(&prepared)).unwrap();
        assert!(wait(&mut readback).unwrap().device.is_none());
        let mut export = queue
            .submit_dma_buf_with_icc(Arc::clone(&opaque), VulkanDmaBufFormat::Bgra8888, &output)
            .unwrap();
        let holders = Arc::strong_count(&profile);
        assert!(matches!(
            wait(&mut export),
            Err(VectorQueueError::DmaBufBackendUnsupported)
        ));
        assert!(
            Arc::strong_count(&profile) <= holders,
            "completion releases the ICC output"
        );
        let managed = queue
            .submit_managed_icc(
                Arc::clone(&prepared),
                Arc::clone(&profile),
                ManagedVectorFinalPolicy::CpuFinal,
            )
            .err()
            .expect("managed output needs a renderer");
        assert!(matches!(
            managed.error,
            VectorQueueError::ManagedIccBackendUnsupported
        ));
        let gpu = queue
            .submit_gpu_icc(Arc::clone(&prepared), output.clone())
            .err()
            .expect("GPU ICC needs a renderer");
        assert!(matches!(
            gpu.error,
            VectorQueueError::GpuIccBackendUnsupported
        ));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            round + 1,
            "only readback reached the callback"
        );
    }
    let cancelled_export = queue.submit_dma_buf(Arc::clone(&opaque)).unwrap();
    drop(cancelled_export);
    queue.request_shutdown();
    let closed = queue
        .submit_dma_buf_with_icc(Arc::clone(&opaque), VulkanDmaBufFormat::Rgba8888, &output)
        .err()
        .expect("closed");
    assert!(matches!(closed.error, VectorQueueError::Closed));
    assert!(Arc::ptr_eq(&closed.scene, &opaque));
    drop(closed);
    assert!(eventually(|| queue.try_join().unwrap()));
    assert_eq!(Arc::strong_count(&opaque), 1);
    drop(output);
    assert_eq!(Arc::strong_count(&profile), 1);
}
