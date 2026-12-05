//! Module: hex_toolkit.tests.verify_hex.a4.gpu_icc
//! Purpose: Prove that an explicit prepared ICC policy forwarded to GPU outputs on caller-owned
//! queues keeps its original profile owner and identity across submissions, output closure and
//! output drop, and that every task asks the queue for the ICC export variant.
//! Created: 2026-11-29
//! Architecture: The policy is packed on the CPU (no Vulkan device); outputs use real Present
//! selections on the runner's Xvfb and a CPU vector queue that refuses DMA-BUF export.

use crate::hex_a4_support::{
    both, frame, pump, refusing_queue, render_refused, schedule, selection, wait,
};
use crate::hex_h04_support::srgb_icc;
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use hex_toolkit::x11_output::{X11GpuOutput, X11GpuOutputError, X11GpuOutputStatus};
use std::sync::Arc;

#[test]
fn forwarded_icc_policies_keep_their_profile_owner_through_output_lifetimes() {
    let context = MainContext::new();
    let profile = srgb_icc();
    let unowned = Arc::strong_count(&profile);
    let policy = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let identity = policy.info().id;
    let owned = Arc::strong_count(&profile);
    assert!(owned > unowned, "the policy owns the original profile");
    let queue = refusing_queue(FrameQueueMode::Fifo);
    let outputs: Vec<(X11GpuOutput, _)> =
        [VulkanDmaBufFormat::Bgra8888, VulkanDmaBufFormat::Rgba8888]
            .into_iter()
            .map(|format| {
                let (worker, selection) = selection(both());
                let output = X11GpuOutput::with_queue(
                    context.clone(),
                    queue.clone(),
                    worker.clone(),
                    selection,
                    format,
                    Some(policy.clone()),
                )
                .unwrap();
                (output, worker)
            })
            .collect();
    assert_eq!(
        Arc::strong_count(&profile),
        owned,
        "outputs share the prepared policy rather than repacking the profile"
    );
    drop(policy);
    assert_eq!(
        Arc::strong_count(&profile),
        owned,
        "the outputs keep the policy after the caller's handle drops"
    );
    for (output, _) in &outputs {
        let mut task = output.submit(frame(), 1, schedule()).unwrap();
        assert!(pump(&context, || task.status() == X11GpuOutputStatus::Completed));
        assert!(
            render_refused(wait(&mut task)),
            "the ICC export variant reached the caller's queue"
        );
    }
    let (first, _) = &outputs[0];
    first.request_shutdown();
    assert!(matches!(
        first.submit(frame(), 2, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
    assert_eq!(
        Arc::strong_count(&profile),
        owned,
        "a closed output still owns its policy"
    );
    drop(outputs);
    assert_eq!(
        Arc::strong_count(&profile),
        unowned,
        "dropping every output releases the original profile owner"
    );
    let again = VulkanDmaBufIccOutput::new(&profile).unwrap();
    assert_ne!(
        again.info().id,
        identity,
        "a new preparation is a new identity"
    );
    assert!(Arc::ptr_eq(again.profile_owner(), &profile));
}
