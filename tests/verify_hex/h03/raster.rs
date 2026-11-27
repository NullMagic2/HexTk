//! Module: hex_toolkit.tests.verify_hex.h03.raster
//! Purpose: Prove the raster-to-X11 output coordinator: FIFO render and upload, optional core
//! barrier confirmation, admission bounds, cancellation, shutdown and typed stage failures.
//! Created: 2026-11-18
//! Architecture: The coordinator renders on a FrameQueue whose factory uses the CPU software
//! renderer (no GPU work), optionally held at a test gate, and uploads through a real X11Worker
//! to a mapped Xvfb window. An observer connection reads the uploaded pixels back.

use crate::hex_h03_support::{
    Gate, GateGuard, NATIVE_WAIT, connect, next_event, peer, wait, window,
};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::frame_queue::{FrameQueue, RenderRequest};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::renderer::{FillMode, RenderBackend, RenderFill, RenderSettings, Renderer};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::x11::{
    X11Connection, X11EventKind, X11EventMask, X11ImagePosition, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_output::{
    MAX_X11_OUTPUT_FRAMES, X11Output, X11OutputConfirmation, X11OutputError, X11OutputStage,
    X11OutputStatus, X11OutputTarget,
};
use hex_toolkit::x11_worker::{X11Worker, X11WorkerError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RED: RgbaPixel = RgbaPixel::new(220, 30, 20, 255);
const BLUE: RgbaPixel = RgbaPixel::new(10, 40, 230, 255);
const STATUS_POLL: Duration = Duration::from_millis(5);

fn software_queue(gate: Option<Arc<Gate>>) -> FrameQueue {
    FrameQueue::with_factory(move || {
        let renderer = Renderer::software();
        move |request: RenderRequest| {
            if let Some(gate) = &gate {
                gate.pass();
            }
            renderer.render(
                request.logical_dimensions,
                request.background,
                &request.fills,
                request.settings,
            )
        }
    })
    .unwrap()
}

fn request(width: u32, height: u32, scale: ScaleFactor, color: RgbaPixel) -> RenderRequest {
    RenderRequest {
        logical_dimensions: PixelDimensions::new(width, height).unwrap(),
        background: ProfiledColor::from_pixel(BLUE, RgbProfile::Srgb),
        fills: vec![RenderFill {
            rectangle: PixelRect::new(0, 0, width / 2, height).unwrap(),
            color: ProfiledColor::from_pixel(color, RgbProfile::Srgb),
            mode: FillMode::Replace,
        }],
        settings: RenderSettings {
            scale,
            profile: RgbProfile::Srgb,
        },
    }
}

/// A mapped window, its Copy context and the worker that owns both.
fn mapped_target(confirmation: X11OutputConfirmation) -> (X11Worker, X11OutputTarget, X11Window) {
    let mut connection: X11Connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    connection.map_window(target).unwrap();
    let mut errors = Vec::new();
    next_event(
        &mut connection,
        &mut errors,
        |event| matches!(event.kind, X11EventKind::Expose { window, .. } if window == target.id()),
    )
    .expect("exposed");
    let (context, _) = connection.create_graphics_context(target).unwrap();
    let worker = X11Worker::from_connection(connection).unwrap();
    let output_target = X11OutputTarget {
        window: target,
        context,
        position: X11ImagePosition { x: 2, y: 3 },
        confirmation,
    };
    (worker, output_target, target)
}

fn wait_status(future: &hex_toolkit::x11_output::X11OutputFuture, status: X11OutputStatus) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_POLL);
    }
}

#[test]
fn raster_outputs_render_upload_and_confirm_through_the_worker_in_order() {
    let (worker, target, native) = mapped_target(X11OutputConfirmation::CoreBarrier);
    let output = X11Output::with_queue(software_queue(None), worker.clone(), target).unwrap();
    let doubled = ScaleFactor::new(2, 1).unwrap();
    let mut first = output.submit(request(8, 4, doubled, RED)).unwrap();
    let mut second = output
        .submit(request(4, 4, ScaleFactor::default(), RED))
        .unwrap();
    assert!(second.id() > first.id());
    let frame = wait(&mut first).unwrap();
    assert_eq!(frame.raster.backend, RenderBackend::Cpu);
    assert_eq!(frame.settings.scale, doubled);
    assert!(frame.upload.is_some());
    assert!(
        frame
            .core_barrier
            .expect("barrier requested")
            .errors
            .is_empty()
    );
    assert_eq!(first.status(), X11OutputStatus::Taken);
    assert!(matches!(
        wait(&mut first),
        Err(X11OutputError::AlreadyTaken)
    ));
    assert!(wait(&mut second).is_ok());
    let mut observer = connect();
    let readback = observer
        .read_image(
            peer(&observer, native),
            X11WindowGeometry {
                x: 2,
                y: 3,
                width: 16,
                height: 8,
            },
        )
        .unwrap();
    assert_eq!(readback.pixel(7, 7), Some(RED), "the doubled 4x4 red half");
    assert_eq!(readback.pixel(8, 0), Some(BLUE));

    let (worker, target, _) = mapped_target(X11OutputConfirmation::Sent);
    let plain = X11Output::with_queue(software_queue(None), worker, target).unwrap();
    let frame = wait(
        &mut plain
            .submit(request(2, 2, ScaleFactor::default(), RED))
            .unwrap(),
    )
    .unwrap();
    assert!(
        frame.core_barrier.is_none(),
        "Sent confirmation never adds a barrier"
    );
}

#[test]
fn raster_output_admission_cancellation_shutdown_and_stage_failures_stay_typed() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let (worker, target, _) = mapped_target(X11OutputConfirmation::Sent);
    let output = X11Output::with_queue(
        software_queue(Some(Arc::clone(&gate))),
        worker.clone(),
        target,
    )
    .unwrap();
    assert_eq!(MAX_X11_OUTPUT_FRAMES, 3);
    let mut running = output
        .submit(request(2, 2, ScaleFactor::default(), RED))
        .unwrap();
    let queued = output
        .submit(request(2, 2, ScaleFactor::default(), RED))
        .unwrap();
    let mut cancelled = output
        .submit(request(2, 2, ScaleFactor::default(), RED))
        .unwrap();
    wait_status(&running, X11OutputStatus::Rendering);
    let rejected = output
        .submit(request(3, 1, ScaleFactor::default(), BLUE))
        .err()
        .expect("bounded");
    assert!(matches!(rejected.error, X11OutputError::Backpressure));
    assert_eq!(
        rejected.request.logical_dimensions,
        PixelDimensions::new(3, 1).unwrap()
    );
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert!(!running.cancel(), "running work cannot be cancelled");
    drop(queued);
    guard.release();
    assert!(wait(&mut running).is_ok());
    assert!(matches!(
        wait(&mut cancelled),
        Err(X11OutputError::Cancelled)
    ));
    let deadline = Instant::now() + NATIVE_WAIT;
    let mut later = loop {
        match output.submit(request(2, 2, ScaleFactor::default(), RED)) {
            Ok(future) => break future,
            Err(rejection) => assert!(
                matches!(rejection.error, X11OutputError::Backpressure)
                    && Instant::now() < deadline,
                "cancelled slots were never released"
            ),
        }
        std::thread::sleep(STATUS_POLL);
    };
    assert!(wait(&mut later).is_ok());

    let huge = RenderRequest {
        logical_dimensions: PixelDimensions::new(8192, 8192).unwrap(),
        ..request(2, 2, ScaleFactor::default(), RED)
    };
    assert!(matches!(
        wait(&mut output.submit(huge).unwrap()),
        Err(X11OutputError::Raster(_))
    ));
    let mut stale = connect();
    let foreign_window = window(&mut stale, X11EventMask::DEFAULT);
    let (foreign_context, _) = stale.create_graphics_context(foreign_window).unwrap();
    let broken = X11Output::with_queue(
        software_queue(None),
        worker.clone(),
        X11OutputTarget {
            window: foreign_window,
            context: foreign_context,
            ..target
        },
    )
    .unwrap();
    match wait(
        &mut broken
            .submit(request(2, 2, ScaleFactor::default(), RED))
            .unwrap(),
    ) {
        Err(X11OutputError::Native {
            stage: X11OutputStage::Upload,
            error: X11WorkerError::Connection(_),
        }) => {}
        other => panic!("foreign target accepted: {other:?}"),
    }

    output.request_shutdown();
    assert!(output.is_closed());
    let refused = output
        .submit(request(2, 2, ScaleFactor::default(), RED))
        .err()
        .expect("closed");
    assert!(matches!(refused.error, X11OutputError::Closed));
    let deadline = Instant::now() + NATIVE_WAIT;
    while !output.try_join().unwrap() {
        assert!(Instant::now() < deadline, "coordinator did not finish");
        std::thread::sleep(STATUS_POLL);
    }
    worker.request_shutdown();
    let closed = X11Output::with_queue(software_queue(None), worker, target).unwrap();
    match wait(
        &mut closed
            .submit(request(2, 2, ScaleFactor::default(), RED))
            .unwrap(),
    ) {
        Err(X11OutputError::Native {
            stage: X11OutputStage::Upload,
            error: X11WorkerError::Closed,
        }) => {}
        other => panic!("closed worker accepted: {other:?}"),
    }
}
