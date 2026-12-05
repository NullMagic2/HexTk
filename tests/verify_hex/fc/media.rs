//! Module: hex_toolkit.tests.verify_hex.fc.media
//! Purpose: Prove the parallel vector recording admission order and the lavapipe renderer's
//! recorded inputs, and the native presentation upload diagnostic: byte scratch reuse stays
//! false while geometry buffer reuse is observed per cache, across growth and recreation.
//! Created: 2026-12-02
//! Architecture: Software Vulkan only (lavapipe, headless surface); small frames; every test
//! asserts that no GPU or DMA heap node is open.

use crate::hex_h04b_support::*;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NativeVectorUploadDiagnostic, PresentationSurfaceKind, VulkanPresentationContext,
    VulkanPresenter,
};
use hex_toolkit::vulkan::{
    VULKAN_PARALLEL_RECORDING_API, VulkanParallelRecording, VulkanParallelRecordingRefusal,
    VulkanRenderer,
};

const API_MAJOR_SHIFT: u32 = 22;
const API_MINOR_SHIFT: u32 = 12;
/// Polygon corners added per extra fill, so larger scenes carry more geometry words.
const FILL_STEP: f64 = 0.5;

const fn api(major: u32, minor: u32) -> u32 {
    (major << API_MAJOR_SHIFT) | (minor << API_MINOR_SHIFT)
}

#[test]
fn parallel_recording_needs_capped_instance_device_compute_and_same_device_dispatch_base() {
    let v10 = api(1, 0);
    let v13 = api(1, 3);
    assert_eq!(VULKAN_PARALLEL_RECORDING_API, api(1, 1));
    let full = VulkanParallelRecording::new(v13, v13, true, true);
    assert_eq!(
        full.requested_instance_api, VULKAN_PARALLEL_RECORDING_API,
        "the requested instance API is the loader's, capped at 1.1"
    );
    assert_eq!(full.loader_api, v13);
    assert_eq!(full.admit(), Ok(()));
    let refusals = [
        (
            VulkanParallelRecording::new(v10, v13, true, true),
            VulkanParallelRecordingRefusal::InstanceApi,
        ),
        (
            VulkanParallelRecording::new(v13, v10, true, true),
            VulkanParallelRecordingRefusal::DeviceApi,
        ),
        (
            VulkanParallelRecording::new(v13, v13, false, true),
            VulkanParallelRecordingRefusal::Compute,
        ),
        (
            VulkanParallelRecording::new(v13, v13, true, false),
            VulkanParallelRecordingRefusal::DispatchBasePointer,
        ),
        (
            VulkanParallelRecording::new(v10, v10, false, false),
            VulkanParallelRecordingRefusal::InstanceApi,
        ),
        (
            VulkanParallelRecording::new(v13, v10, false, false),
            VulkanParallelRecordingRefusal::DeviceApi,
        ),
    ];
    for (inputs, refusal) in refusals {
        assert_eq!(inputs.admit(), Err(refusal), "{inputs:?}");
    }
    let exact = VulkanParallelRecording::new(api(1, 1), api(1, 1), true, true);
    assert_eq!(exact.admit(), Ok(()), "exactly 1.1 everywhere qualifies");

    let renderer = VulkanRenderer::new().expect("lavapipe renderer");
    let recorded = renderer.parallel_recording();
    assert!(renderer.info().software_device, "only lavapipe runs here");
    assert_eq!(recorded.device_api, renderer.info().api_version);
    assert_eq!(
        recorded.compute_supported,
        renderer.info().compute_supported
    );
    assert!(recorded.loader_api >= recorded.requested_instance_api);
    assert_eq!(
        recorded,
        VulkanParallelRecording::new(
            recorded.loader_api,
            recorded.device_api,
            recorded.compute_supported,
            recorded.dispatch_base_pointer
        ),
        "the recorded inputs follow the same capping rule"
    );
    assert_eq!(
        recorded.admit(),
        Ok(()),
        "lavapipe exposes Vulkan 1.1 dispatch base"
    );
    assert_eq!(
        renderer.parallel_recording(),
        recorded,
        "stable per renderer"
    );
    drop(renderer);
    assert_no_gpu_node();
}

fn frame(width: u32, height: u32, fills: usize) -> VectorScene {
    let fills: Vec<_> = (0..fills)
        .map(|index| {
            let offset = index as f64 * FILL_STEP;
            solid(
                polygon(&[(0.5 + offset, 0.5), (3.5, 1.0 + offset), (1.0, 3.5)]),
                RED,
            )
        })
        .collect();
    scene(width, height, BLUE, VectorCoverage::FourSamples, &fills)
}

fn presenter(width: u32, height: u32) -> VulkanPresenter {
    VulkanPresentationContext::new(PresentationSurfaceKind::Headless)
        .expect("lavapipe headless catalog")
        .create(selection(width, height))
        .unwrap()
}

fn upload(presenter: &mut VulkanPresenter, scene: &VectorScene) -> NativeVectorUploadDiagnostic {
    presenter.present_vector(scene).unwrap().upload
}

#[test]
fn byte_scratch_reuse_stays_false_while_geometry_reuse_is_observed_per_cache() {
    let mut presenter = presenter(8, 6);
    let small = frame(8, 6, 1);
    let large = frame(8, 6, 8);
    let first = upload(&mut presenter, &small);
    assert_eq!(
        (first.byte_scratch_reused, first.geometry_buffer_reused),
        (false, false),
        "a fresh cache allocates its geometry buffer"
    );
    assert!(first.geometry_words > 0);
    let again = upload(&mut presenter, &small);
    assert_eq!(
        again,
        NativeVectorUploadDiagnostic {
            geometry_buffer_reused: true,
            ..first
        }
    );
    let grown = upload(&mut presenter, &large);
    assert!(grown.geometry_words > first.geometry_words);
    assert!(
        !grown.geometry_buffer_reused,
        "a larger scene grows the buffer"
    );
    assert!(!grown.byte_scratch_reused);
    let shrunk = upload(&mut presenter, &small);
    assert!(
        shrunk.geometry_buffer_reused,
        "a smaller scene reuses the grown buffer"
    );
    assert_eq!(shrunk.geometry_words, first.geometry_words);

    let ticket = presenter.submit_vector(&small).unwrap();
    let flight = presenter.wait_vector(ticket).unwrap().upload;
    assert!(!flight.byte_scratch_reused);
    assert_eq!(flight.geometry_words, first.geometry_words);
    assert!(
        !flight.geometry_buffer_reused,
        "a flight slot owns its own geometry buffer"
    );

    presenter.recreate(dims(4, 4)).unwrap();
    let resized = frame(4, 4, 1);
    let after = upload(&mut presenter, &resized);
    assert!(
        !after.byte_scratch_reused,
        "recreation never revives byte scratch"
    );
    let repeat = upload(&mut presenter, &resized);
    assert!(repeat.geometry_buffer_reused && !repeat.byte_scratch_reused);
    presenter.close().unwrap();
    drop(presenter);
    let mut fresh = self::presenter(8, 6);
    assert_eq!(
        upload(&mut fresh, &small),
        first,
        "a new presenter starts with a fresh cache"
    );
    drop(fresh);
    assert_no_gpu_node();
}
