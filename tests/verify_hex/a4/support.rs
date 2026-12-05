//! Module: hex_toolkit.tests.verify_hex.a4.support
//! Purpose: Share round-four helpers for the X11 GPU output pipeline: negotiated Present
//! selections on the runner's Xvfb, CPU vector queues that refuse DMA-BUF export, gated queues
//! that hold render capacity, and bounded context pumps.
//! Created: 2026-11-29
//! Architecture: Builds on the h03b/h04 kits. Every task ends at the documented export refusal,
//! so no GPU, DRI3 or udmabuf work runs; every wait is bounded by NATIVE_WAIT or the gate limit.

pub use crate::hex_h03b_support::{NATIVE_WAIT, POLL_STEP, wait};
use crate::hex_h04_support::{BLUE, RED, rectangle, scene, solid};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::renderer::Renderer;
use hex_toolkit::vector_queue::{VectorFrame, VectorFrameQueue, VectorQueueError};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11::{
    X11EventMask, X11GpuProtocol, X11GpuProtocolVersion, X11PresentEventMask,
    X11PresentMscSchedule, X11PresentSelection, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_output::{X11GpuOutput, X11GpuOutputError};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use crate::hex_h01_support::{Gate, GateGuard, counting_waker, poll_once};

const PRESENT_OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const SELECTION_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 8,
    height: 8,
};
/// Unfinished GPU output tasks and vector queue jobs share the toolkit's three-frame bound.
pub const SLOTS: usize = 3;
/// Context iterations long enough to prove that a held task stays parked.
pub const SETTLE: Duration = Duration::from_millis(150);

pub fn run(worker: &X11Worker, operation: X11Operation) -> X11OperationResult {
    wait(&mut worker.submit(operation).unwrap()).unwrap()
}

pub fn create_window(worker: &X11Worker) -> X11Window {
    match run(
        worker,
        X11Operation::Create {
            geometry: SELECTION_GEOMETRY,
            events: X11EventMask::DEFAULT,
        },
    ) {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("unexpected {other:?}"),
    }
}

/// Worker with a negotiated Present selection on its own Xvfb window.
pub fn selection(mask: X11PresentEventMask) -> (X11Worker, X11PresentSelection) {
    let worker = X11Worker::with_factory(|| Ok(crate::hex_h03b_support::connect())).unwrap();
    let window = create_window(&worker);
    run(
        &worker,
        X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Present,
            offered: PRESENT_OFFER,
        },
    );
    match run(&worker, X11Operation::SelectPresentEvents { window, mask }) {
        X11OperationResult::PresentEventsSelected(selection) => (worker, selection),
        other => panic!("unexpected {other:?}"),
    }
}

pub fn both() -> X11PresentEventMask {
    X11PresentEventMask::COMPLETE.union(X11PresentEventMask::IDLE)
}

/// CPU queue whose readback renders first pass the gate; DMA-BUF jobs are refused at once.
pub fn gated_queue(mode: FrameQueueMode, gate: Arc<Gate>) -> VectorFrameQueue {
    VectorFrameQueue::with_factory(mode, move || {
        let renderer = Renderer::software();
        Ok(move |scene: &VectorScene| {
            gate.pass();
            let frame = renderer
                .render_vector(scene)
                .map_err(VectorQueueError::Render)?;
            Ok(VectorFrame {
                frame,
                device: None,
            })
        })
    })
    .unwrap()
}

/// CPU queue whose backend refuses DMA-BUF export before rendering.
pub fn refusing_queue(mode: FrameQueueMode) -> VectorFrameQueue {
    let open = Arc::new(Gate::default());
    open.open();
    gated_queue(mode, open)
}

pub fn output_on(
    context: &MainContext,
    queue: VectorFrameQueue,
    format: VulkanDmaBufFormat,
) -> (X11GpuOutput, X11Worker) {
    let (worker, selection) = selection(both());
    let output = X11GpuOutput::with_queue(
        context.clone(),
        queue,
        worker.clone(),
        selection,
        format,
        None,
    )
    .unwrap();
    (output, worker)
}

pub fn gpu_output(context: &MainContext) -> (X11GpuOutput, X11Worker) {
    output_on(
        context,
        refusing_queue(FrameQueueMode::Fifo),
        VulkanDmaBufFormat::Bgra8888,
    )
}

pub fn frame() -> Arc<VectorScene> {
    Arc::new(scene(
        2,
        2,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(0.0, 0.0, 1.0, 1.0), RED)],
    ))
}

pub fn schedule() -> X11PresentMscSchedule {
    X11PresentMscSchedule::new(0, 0, 0).unwrap()
}

/// Iterates the context until the condition holds or the native bound expires.
pub fn pump(context: &MainContext, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        context.iteration().unwrap();
        if done() {
            return true;
        }
        std::thread::sleep(POLL_STEP);
    }
    done()
}

/// Iterates the context for a fixed settle period, for states that must not change.
pub fn settle(context: &MainContext) {
    let deadline = Instant::now() + SETTLE;
    while Instant::now() < deadline {
        context.iteration().unwrap();
        std::thread::sleep(POLL_STEP);
    }
}

pub fn render_refused<T: std::fmt::Debug>(result: Result<T, X11GpuOutputError>) -> bool {
    matches!(
        result,
        Err(X11GpuOutputError::Render(
            VectorQueueError::DmaBufBackendUnsupported
        ))
    )
}
