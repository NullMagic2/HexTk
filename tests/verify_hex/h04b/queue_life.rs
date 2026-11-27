//! Module: hex_toolkit.tests.verify_hex.h04b.queue_life
//! Purpose: Prove the renderer-backed vector queue across mixed outputs: readback, GPU ICC,
//! managed ICC and refused DMA_BUF jobs share three FIFO or latest-pending slots, return the exact
//! rejected scene, release owned scenes and profiles, wake outside every lock, keep a bounded
//! managed packing cache, and preserve typed factory failures and panics.
//! Created: 2026-11-25
//! Architecture: Typed factories wait at a Gate before building Renderer::new on the worker, so
//! admission is observed while nothing runs. Exports always use translucent scenes, which the
//! renderer refuses before any exportable allocation; no DMA_BUF is ever created.

use crate::hex_h04b_support::*;
use hex_toolkit::frame_queue::{FrameQueueMode, FrameStatus};
use hex_toolkit::icc::IccProfile;
use hex_toolkit::managed_renderer::{
    MAX_MANAGED_ICC_PROFILE_CACHE, ManagedVectorFinalCache, ManagedVectorFinalFrame,
    ManagedVectorFinalPolicy, ManagedVectorGpuRefusal,
};
use hex_toolkit::renderer::{GpuRenderError, RenderBackend, Renderer};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_cpu::render_vector_cpu_with_icc;
use hex_toolkit::vector_queue::{
    MAX_VECTOR_FRAMES, VectorFrameQueue, VectorJobFuture, VectorQueueError,
};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufError, VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Wake, Waker};
use std::time::Duration;

/// A scenario that could deadlock on a lock held across a wake runs on its own thread.
const DEADLOCK_LIMIT: Duration = Duration::from_secs(20);

fn opaque(width: u32) -> Arc<VectorScene> {
    Arc::new(scene(
        width,
        4,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (3.5, 1.0), (1.0, 3.5)]), RED)],
    ))
}

/// Exports of this scene are refused before any exportable image is allocated.
fn translucent(width: u32) -> Arc<VectorScene> {
    Arc::new(scene(
        width,
        2,
        RgbaPixel::new(10, 20, 30, 40),
        VectorCoverage::Center,
        &[],
    ))
}

fn gated_renderer_queue(mode: FrameQueueMode, gate: &Arc<Gate>) -> VectorFrameQueue {
    let gate = Arc::clone(gate);
    VectorFrameQueue::with_renderer_factory(mode, move || {
        gate.pass();
        Ok(Renderer::new())
    })
    .unwrap()
}

fn join(queue: &VectorFrameQueue) {
    assert!(
        eventually(|| queue.try_join().unwrap()),
        "vector worker did not exit"
    );
}

fn wait_status<T>(future: &VectorJobFuture<T>, status: FrameStatus) {
    assert!(
        eventually(|| future.status() == status),
        "status {status:?} not reached"
    );
}

fn refused_export(result: Result<impl std::fmt::Debug, VectorQueueError>) -> bool {
    matches!(
        result,
        Err(VectorQueueError::DmaBuf(GpuRenderError::Native(
            VulkanDmaBufError::Unsupported(_)
        )))
    )
}

#[test]
fn mixed_outputs_share_three_fifo_slots_and_return_the_exact_rejected_scene() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_renderer_queue(FrameQueueMode::Fifo, &gate);
    let profile = srgb_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let readback_scene = opaque(4);
    let export_scene = translucent(3);
    let icc_scene = opaque(5);
    let mut readback = queue.submit(Arc::clone(&readback_scene)).unwrap();
    let mut export = queue
        .submit_dma_buf_with_format(Arc::clone(&export_scene), VulkanDmaBufFormat::Bgra8888)
        .unwrap();
    let mut gpu = queue
        .submit_gpu_icc(Arc::clone(&icc_scene), output.clone())
        .unwrap();
    assert_eq!(MAX_VECTOR_FRAMES, 3);
    let managed_scene = opaque(6);
    let rejected = queue
        .submit_managed_icc(
            Arc::clone(&managed_scene),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .err()
        .expect("three unfinished jobs fill every slot");
    assert!(matches!(rejected.error, VectorQueueError::Backpressure));
    assert!(Arc::ptr_eq(&rejected.scene, &managed_scene));
    let rejected_export = queue
        .submit_dma_buf_with_icc(
            Arc::clone(&export_scene),
            VulkanDmaBufFormat::Rgba8888,
            &output,
        )
        .err()
        .expect("exports count against the same slots");
    assert!(Arc::ptr_eq(&rejected_export.scene, &export_scene));
    drop(rejected_export);
    assert_eq!(
        Arc::strong_count(&managed_scene),
        2,
        "only the rejection holds it"
    );
    drop(rejected);
    assert_eq!(Arc::strong_count(&managed_scene), 1);
    let mut capacity = queue.wait_for_capacity().unwrap();
    let (woken, waker) = counting_waker();
    assert!(poll_once(&mut capacity, &waker).is_pending());
    assert!(export.cancel(), "queued exports cancel like any job");
    assert_eq!(woken.count(), 1, "the freed slot wakes the observer once");
    assert!(matches!(
        poll_once(&mut capacity, &waker),
        Poll::Ready(Ok(()))
    ));
    assert!(matches!(
        wait(&mut export),
        Err(VectorQueueError::Cancelled)
    ));
    assert_eq!(
        Arc::strong_count(&export_scene),
        1,
        "cancellation releases the scene"
    );
    let mut managed = queue
        .submit_managed_icc(
            Arc::clone(&managed_scene),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .unwrap();
    assert_eq!(managed.status(), FrameStatus::Queued);
    guard.release();
    let frame = wait(&mut readback).unwrap();
    assert_eq!(frame.frame.report.backend, RenderBackend::VulkanSoftware);
    assert_pixels_close(
        frame.frame.surface().pixels(),
        cpu(&readback_scene).pixels(),
        GPU_TOLERANCE,
    );
    let gpu = wait(&mut gpu).unwrap();
    assert!(Arc::ptr_eq(&gpu.output_profile, &profile));
    let reference = render_vector_cpu_with_icc(&icc_scene, Arc::clone(&profile)).unwrap();
    assert_pixels_close(gpu.surface.pixels(), reference.pixels(), GPU_TOLERANCE);
    match wait(&mut managed).unwrap() {
        ManagedVectorFinalFrame::Gpu(frame) => assert!(frame.device.software_device),
        other => panic!("required GPU final frame expected: {other:?}"),
    }
    for scene in [&readback_scene, &icc_scene, &managed_scene] {
        assert_eq!(
            Arc::strong_count(scene),
            1,
            "completed jobs release their scenes"
        );
    }
    drop(gpu);
    queue.request_shutdown();
    join(&queue);
    drop(output);
    assert_eq!(
        Arc::strong_count(&profile),
        1,
        "the worker cache died with the worker"
    );
}

#[test]
fn latest_pending_supersedes_queued_outputs_of_any_kind_and_releases_them() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_renderer_queue(FrameQueueMode::LatestPending, &gate);
    let profile = linear_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let first_scene = opaque(4);
    let mut readback = queue.submit(Arc::clone(&first_scene)).unwrap();
    let export_scene = translucent(4);
    let mut export = queue
        .submit_dma_buf_with_icc(
            Arc::clone(&export_scene),
            VulkanDmaBufFormat::Rgba8888,
            &output,
        )
        .unwrap();
    assert!(matches!(
        wait(&mut readback),
        Err(VectorQueueError::Superseded)
    ));
    assert_eq!(
        Arc::strong_count(&first_scene),
        1,
        "superseded jobs drop their scene"
    );
    let profile_holders = Arc::strong_count(&profile);
    let mut managed = queue
        .submit_managed_icc(
            opaque(5),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::PreferGpuFinal,
        )
        .unwrap();
    assert!(matches!(
        wait(&mut export),
        Err(VectorQueueError::Superseded)
    ));
    assert_eq!(Arc::strong_count(&export_scene), 1);
    assert_eq!(
        Arc::strong_count(&profile),
        profile_holders + 1,
        "the queued managed job retains its exact profile"
    );
    let latest_scene = opaque(6);
    let mut latest = queue
        .submit_gpu_icc(Arc::clone(&latest_scene), output.clone())
        .unwrap();
    assert!(matches!(
        wait(&mut managed),
        Err(VectorQueueError::Superseded)
    ));
    assert_eq!(
        Arc::strong_count(&profile),
        profile_holders,
        "supersession releases the managed job's profile"
    );
    for _ in 0..4 {
        assert!(
            queue.wait_for_capacity().is_ok(),
            "latest-pending always admits"
        );
    }
    guard.release();
    let frame = wait(&mut latest).unwrap();
    assert_eq!(frame.surface.dimensions(), dims(6, 4));
    assert!(matches!(
        wait(&mut latest),
        Err(VectorQueueError::AlreadyTaken)
    ));
    let mut refused = queue.submit_dma_buf(translucent(2)).unwrap();
    assert!(
        refused_export(wait(&mut refused)),
        "translucent exports refuse before allocation"
    );
    let mut after = queue.submit(opaque(3)).unwrap();
    assert!(
        wait(&mut after).is_ok(),
        "a refused export leaves the worker serving"
    );
    queue.request_shutdown();
    join(&queue);
    assert_eq!(Arc::strong_count(&latest_scene), 1);
    assert_no_gpu_node();
}

/// Waker that submits to the queue it observes, proving wakes run outside every queue lock.
struct ReentrantWake {
    queue: VectorFrameQueue,
    accepted: Mutex<Vec<bool>>,
}

impl Wake for ReentrantWake {
    fn wake(self: Arc<Self>) {
        let accepted = self.queue.submit(opaque(2)).is_ok();
        self.accepted.lock().unwrap().push(accepted);
    }
}

fn within_deadlock_limit(scenario: impl FnOnce() + Send + 'static) {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        scenario();
        done.send(()).unwrap();
    });
    finished
        .recv_timeout(DEADLOCK_LIMIT)
        .expect("scenario finished (a lock held across a wake would deadlock here)");
}

#[test]
fn completions_and_capacity_wake_outside_locks_and_ready_first_polls_need_no_waker() {
    within_deadlock_limit(|| {
        let gate = Arc::new(Gate::default());
        let guard = GateGuard(Arc::clone(&gate));
        let queue = gated_renderer_queue(FrameQueueMode::Fifo, &gate);
        let reentrant = Arc::new(ReentrantWake {
            queue: queue.clone(),
            accepted: Mutex::new(Vec::new()),
        });
        let reentrant_waker = Waker::from(Arc::clone(&reentrant));
        let mut first = queue.submit(opaque(4)).unwrap();
        let mut replaced = queue.submit_dma_buf(translucent(4)).unwrap();
        let mut third = queue.submit(opaque(5)).unwrap();
        assert!(poll_once(&mut first, &reentrant_waker).is_pending());
        let (stale, stale_waker) = counting_waker();
        let (current, current_waker) = counting_waker();
        assert!(poll_once(&mut replaced, &stale_waker).is_pending());
        assert!(poll_once(&mut replaced, &current_waker).is_pending());
        let mut capacity = queue.wait_for_capacity().unwrap();
        let capacity_wake = Arc::new(ReentrantWake {
            queue: queue.clone(),
            accepted: Mutex::new(Vec::new()),
        });
        assert!(poll_once(&mut capacity, &Waker::from(Arc::clone(&capacity_wake))).is_pending());
        guard.release();
        assert!(eventually(|| !reentrant
            .accepted
            .lock()
            .unwrap()
            .is_empty()));
        assert!(matches!(
            poll_once(&mut first, &reentrant_waker),
            Poll::Ready(Ok(_))
        ));
        assert!(eventually(|| current.count() == 1));
        assert_eq!(
            stale.count(),
            0,
            "only the latest registered waker is woken"
        );
        assert!(refused_export(wait(&mut replaced)));
        // Ready-first: completion before the first poll needs no wake at all.
        wait_status(&third, FrameStatus::Completed);
        let (late, late_waker) = counting_waker();
        assert!(matches!(
            poll_once(&mut third, &late_waker),
            Poll::Ready(Ok(_))
        ));
        assert!(matches!(
            poll_once(&mut third, &late_waker),
            Poll::Ready(Err(VectorQueueError::AlreadyTaken))
        ));
        assert_eq!(late.count(), 0);
        assert!(eventually(|| !capacity_wake
            .accepted
            .lock()
            .unwrap()
            .is_empty()));
        assert!(matches!(
            poll_once(&mut capacity, &Waker::from(Arc::clone(&capacity_wake))),
            Poll::Ready(Ok(()))
        ));
        queue.request_shutdown();
        drop((first, replaced, third, capacity, reentrant_waker));
        join(&queue);
        let accepted = reentrant.accepted.lock().unwrap().clone();
        assert_eq!(accepted.len(), 1, "one completion, one wake");
    });
}

#[test]
fn managed_packing_cache_keeps_three_profiles_by_identity_and_skips_cpu_or_refused_jobs() {
    let renderer = Renderer::new();
    let prepared = opaque(4);
    let profiles: Vec<Arc<IccProfile>> = vec![srgb_icc(), linear_icc(), srgb_icc(), linear_icc()];
    let mut cache = ManagedVectorFinalCache::new();
    assert!(cache.is_empty());
    for (index, profile) in profiles.iter().enumerate() {
        let frame = renderer
            .render_vector_with_icc_final_cached(
                &prepared,
                Arc::clone(profile),
                ManagedVectorFinalPolicy::PreferGpuFinal,
                &mut cache,
            )
            .unwrap();
        assert!(matches!(frame, ManagedVectorFinalFrame::Gpu(_)));
        assert_eq!(cache.len(), (index + 1).min(MAX_MANAGED_ICC_PROFILE_CACHE));
    }
    assert_eq!(
        Arc::strong_count(&profiles[0]),
        1,
        "the oldest entry was replaced"
    );
    for profile in &profiles[1..] {
        assert_eq!(
            Arc::strong_count(profile),
            2,
            "entries match by Arc identity"
        );
    }
    let hit = renderer
        .render_vector_with_icc_final_cached(
            &prepared,
            Arc::clone(&profiles[1]),
            ManagedVectorFinalPolicy::RequireGpuFinal,
            &mut cache,
        )
        .unwrap();
    match &hit {
        ManagedVectorFinalFrame::Gpu(frame) => {
            assert!(Arc::ptr_eq(&frame.output_profile, &profiles[1]))
        }
        other => panic!("cached GPU frame expected: {other:?}"),
    }
    drop(hit);
    assert_eq!(
        (cache.len(), Arc::strong_count(&profiles[1])),
        (3, 2),
        "hits add nothing"
    );
    let cpu_only = srgb_icc();
    let frame = renderer
        .render_vector_with_icc_final_cached(
            &prepared,
            Arc::clone(&cpu_only),
            ManagedVectorFinalPolicy::CpuFinal,
            &mut cache,
        )
        .unwrap();
    assert!(matches!(frame, ManagedVectorFinalFrame::Cpu(_)));
    assert_eq!(Arc::strong_count(&cpu_only), 1, "CpuFinal bypasses packing");
    let steep = Arc::new(
        IccProfile::parse(&icc_bytes(
            SRGB_D50_PRIMARIES,
            std::array::from_fn(|_| IccCurveSpec::Parametric(1, vec![1.0, 100.0, -99.0])),
        ))
        .unwrap(),
    );
    let refused = renderer
        .render_vector_with_icc_final_cached(
            &prepared,
            Arc::clone(&steep),
            ManagedVectorFinalPolicy::RequireGpuFinal,
            &mut cache,
        )
        .unwrap_err();
    assert!(refused.cpu_error.is_none());
    assert!(matches!(
        refused.gpu_refusal,
        Some(ManagedVectorGpuRefusal::Packing(_))
    ));
    let fallback = renderer
        .render_vector_with_icc_final_cached(
            &prepared,
            Arc::clone(&steep),
            ManagedVectorFinalPolicy::PreferGpuFinal,
            &mut cache,
        )
        .unwrap();
    assert!(matches!(fallback, ManagedVectorFinalFrame::Cpu(_)));
    assert_eq!(
        Arc::strong_count(&steep),
        1,
        "refused packing is never cached"
    );
    assert_eq!(cache.len(), MAX_MANAGED_ICC_PROFILE_CACHE);
    cache.clear();
    assert!(cache.is_empty());
    // The renderer's GPU resource cache shares the packed outputs until the renderer drops.
    drop(renderer);
    for profile in &profiles {
        assert_eq!(Arc::strong_count(profile), 1);
    }

    // The queue's worker keeps its own bounded cache for explicit final jobs only.
    let queue = VectorFrameQueue::new(FrameQueueMode::Fifo).unwrap();
    for profile in &profiles {
        let mut job = queue
            .submit_managed_icc(
                Arc::clone(&prepared),
                Arc::clone(profile),
                ManagedVectorFinalPolicy::PreferGpuFinal,
            )
            .unwrap();
        assert!(matches!(
            wait(&mut job).unwrap(),
            ManagedVectorFinalFrame::Gpu(_)
        ));
    }
    let mut cpu_job = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            Arc::clone(&cpu_only),
            ManagedVectorFinalPolicy::CpuFinal,
        )
        .unwrap();
    assert!(matches!(
        wait(&mut cpu_job).unwrap(),
        ManagedVectorFinalFrame::Cpu(_)
    ));
    let cached: usize = profiles
        .iter()
        .map(|profile| Arc::strong_count(profile) - 1)
        .sum();
    assert_eq!(cached, MAX_MANAGED_ICC_PROFILE_CACHE);
    assert_eq!(Arc::strong_count(&cpu_only), 1);
    queue.request_shutdown();
    join(&queue);
    for profile in &profiles {
        assert_eq!(
            Arc::strong_count(profile),
            1,
            "the worker's cache dies with it"
        );
    }
    assert_no_gpu_node();
}

#[test]
fn typed_factory_failures_and_panics_keep_causes_and_release_every_owned_input() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let failing = VectorFrameQueue::with_renderer_factory(FrameQueueMode::Fifo, move || {
        factory_gate.pass();
        Err(VectorQueueError::Backpressure)
    })
    .unwrap();
    let profile = srgb_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let scenes = [opaque(2), opaque(3), translucent(4)];
    let mut readback = failing.submit(Arc::clone(&scenes[0])).unwrap();
    let mut managed = failing
        .submit_managed_icc(
            Arc::clone(&scenes[1]),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::CpuFinal,
        )
        .unwrap();
    let mut export = failing
        .submit_dma_buf_with_icc(
            Arc::clone(&scenes[2]),
            VulkanDmaBufFormat::Rgba8888,
            &output,
        )
        .unwrap();
    guard.release();
    let causes = [
        wait(&mut readback).map(|_| ()).unwrap_err(),
        wait(&mut managed).map(|_| ()).unwrap_err(),
        wait(&mut export).map(|_| ()).unwrap_err(),
    ];
    let shared: Vec<_> = causes
        .iter()
        .map(|cause| match cause {
            VectorQueueError::InitializationFailed(original) => {
                assert!(matches!(**original, VectorQueueError::Backpressure));
                Arc::clone(original)
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert!(
        shared
            .windows(2)
            .all(|pair| Arc::ptr_eq(&pair[0], &pair[1])),
        "every observer shares the one original cause"
    );
    join(&failing);
    let late = failing
        .submit(Arc::clone(&scenes[0]))
        .err()
        .expect("closed");
    assert!(matches!(late.error, VectorQueueError::Closed));
    drop(late);
    for scene in &scenes {
        assert_eq!(
            Arc::strong_count(scene),
            1,
            "failed initialization releases every scene"
        );
    }

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let panicking =
        VectorFrameQueue::with_renderer_factory(FrameQueueMode::LatestPending, move || {
            factory_gate.pass();
            panic!("typed renderer factory panic injected by the test")
        })
        .unwrap();
    let mut gpu = panicking
        .submit_gpu_icc(Arc::clone(&scenes[1]), output.clone())
        .unwrap();
    guard.release();
    assert!(matches!(
        wait(&mut gpu),
        Err(VectorQueueError::WorkerPanicked)
    ));
    assert!(panicking.is_closed());
    join(&panicking);
    let refused = panicking
        .submit(Arc::clone(&scenes[1]))
        .err()
        .expect("closed");
    assert!(Arc::ptr_eq(&refused.scene, &scenes[1]));
    drop(refused);
    assert_eq!(Arc::strong_count(&scenes[1]), 1);
    drop(output);
    assert_eq!(
        Arc::strong_count(&profile),
        1,
        "no worker retains the profile after a panic"
    );
}

#[test]
fn shutdown_closes_queued_mixed_outputs_and_a_fresh_queue_serves_again() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_renderer_queue(FrameQueueMode::Fifo, &gate);
    let profile = linear_icc();
    let mut readback = queue.submit(opaque(4)).unwrap();
    let mut managed = queue
        .submit_managed_icc(
            opaque(4),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .unwrap();
    let mut gpu = queue
        .submit_gpu_icc(opaque(4), VulkanDmaBufIccOutput::new(&profile).unwrap())
        .unwrap();
    queue.request_shutdown();
    assert!(queue.is_closed());
    let refused = queue
        .submit_managed_icc(
            opaque(2),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::CpuFinal,
        )
        .err()
        .expect("closed");
    assert!(matches!(refused.error, VectorQueueError::Closed));
    guard.release();
    assert!(matches!(wait(&mut readback), Err(VectorQueueError::Closed)));
    assert!(matches!(wait(&mut managed), Err(VectorQueueError::Closed)));
    assert!(matches!(wait(&mut gpu), Err(VectorQueueError::Closed)));
    join(&queue);
    drop(refused);
    assert_eq!(Arc::strong_count(&profile), 1);

    let fresh = VectorFrameQueue::new(FrameQueueMode::LatestPending).unwrap();
    let mut frame = fresh.submit(opaque(5)).unwrap();
    let frame = wait(&mut frame).unwrap();
    assert!(frame.device.expect("lavapipe identity").software_device);
    let mut managed = fresh
        .submit_managed_icc(
            opaque(5),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .unwrap();
    assert!(matches!(
        wait(&mut managed).unwrap(),
        ManagedVectorFinalFrame::Gpu(_)
    ));
    drop(fresh);
    assert_no_gpu_node();
}

/// Waker whose wake panics, as a broken executor's might.
struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("waker panic injected by the test");
    }
}

#[test]
#[ignore = "open bug: vector_scheduling.diagnosis promises guarded wake bodies, but a panicking \
            waker unwinds the queue worker, closes admission and fails queued jobs"]
fn a_panicking_waker_neither_closes_the_queue_nor_fails_queued_work() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_renderer_queue(FrameQueueMode::Fifo, &gate);
    let mut first = queue.submit(opaque(4)).unwrap();
    let mut second = queue.submit(opaque(5)).unwrap();
    assert!(poll_once(&mut first, &Waker::from(Arc::new(PanickingWake))).is_pending());
    guard.release();
    assert!(
        wait(&mut second).is_ok(),
        "queued work survives a broken waker"
    );
    assert!(!queue.is_closed());
    assert!(matches!(
        poll_once(&mut first, &counting_waker().1),
        Poll::Ready(Ok(_))
    ));
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn capacity_observers_follow_owner_drop_latest_pending_and_reentrant_polls() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_renderer_queue(FrameQueueMode::Fifo, &gate);
    let futures: Vec<_> = (0..MAX_VECTOR_FRAMES)
        .map(|width| queue.submit(opaque(width as u32 + 1)).unwrap())
        .collect();
    let mut pending = queue.wait_for_capacity().unwrap();
    let (woken, waker) = counting_waker();
    assert!(poll_once(&mut pending, &waker).is_pending());
    assert!(
        poll_once(&mut pending, &waker).is_pending(),
        "repolling keeps one registration"
    );
    drop(queue);
    assert_eq!(
        woken.count(),
        1,
        "dropping the last owner closes and wakes observers"
    );
    assert!(matches!(
        poll_once(&mut pending, &waker),
        Poll::Ready(Err(hex_toolkit::vector_queue::VectorAdmissionError::Closed))
    ));
    assert!(matches!(
        poll_once(&mut pending, &waker),
        Poll::Ready(Err(
            hex_toolkit::vector_queue::VectorAdmissionError::AlreadyTaken
        ))
    ));
    guard.release();
    for mut future in futures {
        assert!(matches!(wait(&mut future), Err(VectorQueueError::Closed)));
    }

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let latest = gated_renderer_queue(FrameQueueMode::LatestPending, &gate);
    let mut empty_ready = latest.wait_for_capacity().unwrap();
    assert!(matches!(
        poll_once(&mut empty_ready, &counting_waker().1),
        Poll::Ready(Ok(()))
    ));
    let mut kept = latest.submit(opaque(2)).unwrap();
    let mut replaceable = latest.wait_for_capacity().unwrap();
    assert!(
        matches!(
            poll_once(&mut replaceable, &counting_waker().1),
            Poll::Ready(Ok(()))
        ),
        "a queued scene can always be replaced"
    );
    guard.release();
    assert!(wait(&mut kept).is_ok());
    latest.request_shutdown();
    assert!(matches!(
        latest.wait_for_capacity(),
        Err(hex_toolkit::vector_queue::VectorAdmissionError::Closed)
    ));
    join(&latest);
}
