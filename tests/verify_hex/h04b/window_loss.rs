//! Module: hex_toolkit.tests.verify_hex.h04b.window_loss
//! Purpose: Prove window presentation failure paths: refused vector frames present nothing and
//! keep clears available, a worker reports a failed recreation in Info and recovers, and a
//! destroyed X window drives the presenter and worker into their documented terminal handling.
//! Created: 2026-11-25
//! Architecture: Windows live on the runner's Xvfb; destroying one keeps its xcb connection (and
//! the Vulkan surface built on it) alive, as a closed client window would for a real app.

use crate::hex_h04b_support::*;
use hex_toolkit::presentation_worker::{
    PresentationReply, PresentationRequest, PresentationWorker, PresentationWorkerError,
};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::{
    PresentationError, PresentationState, VulkanPresentationContext,
};
use std::sync::Arc;

const WIDTH: u16 = 20;
const HEIGHT: u16 = 12;

fn frame(width: u16, height: u16, background: RgbaPixel) -> VectorScene {
    scene(
        u32::from(width),
        u32::from(height),
        background,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(1.0, 1.0), (18.0, 3.0), (6.0, 11.0)]), RED)],
    )
}

fn join(worker: &PresentationWorker) {
    assert!(
        eventually(|| worker.try_join()),
        "presentation worker did not exit"
    );
}

#[test]
fn refused_native_vectors_present_nothing_and_clears_stay_available() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = VulkanPresentationContext::for_window(window.native())
        .unwrap()
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    presenter.present_clear(GREEN).unwrap();
    assert!(all_close(
        &window.wait_pixels(WIDTH, HEIGHT, |p| all_close(p, GREEN, 0)),
        GREEN,
        0
    ));
    let wrong_extent = frame(WIDTH - 1, HEIGHT, BLUE);
    let translucent = frame(WIDTH, HEIGHT, RgbaPixel::new(0, 0, 255, 254));
    for _ in 0..2 {
        assert!(matches!(
            presenter.present_vector(&wrong_extent),
            Err(PresentationError::InvalidSelection)
        ));
        assert!(matches!(
            presenter.submit_vector(&translucent),
            Err(PresentationError::Unsupported(_))
        ));
    }
    assert_eq!(presenter.state(), PresentationState::Ready);
    let flights = presenter.vector_flights();
    assert_eq!(
        (flights.leased, flights.unresolved),
        (0, 0),
        "no slot was touched"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        all_close(&window.pixels(WIDTH, HEIGHT).unwrap(), GREEN, 0),
        "nothing was acquired"
    );
    presenter.present_clear(BLUE).unwrap();
    assert!(all_close(
        &window.wait_pixels(WIDTH, HEIGHT, |p| all_close(p, BLUE, 0)),
        BLUE,
        0
    ));
    let good = frame(WIDTH, HEIGHT, BLUE);
    presenter.present_vector(&good).unwrap();
    let reference = cpu(&good);
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |p| {
        rgb_close(p, reference.pixels(), GPU_TOLERANCE)
    });
    assert!(rgb_close(&pixels, reference.pixels(), GPU_TOLERANCE));
    presenter.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn worker_info_reports_a_failed_recreation_and_the_worker_recovers() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let owner = Arc::clone(&window);
    let worker = PresentationWorker::with_factory(move || {
        VulkanPresentationContext::for_window(owner.native())?
            .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
    })
    .unwrap();
    let mut wrong = worker
        .submit(PresentationRequest::Recreate(dims(
            u32::from(WIDTH) + 4,
            u32::from(HEIGHT),
        )))
        .unwrap();
    assert!(matches!(
        wait(&mut wrong),
        Err(PresentationWorkerError::Native {
            error: PresentationError::Unsupported(_),
            state: PresentationState::NeedsRecreation
        })
    ));
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    assert_eq!(snapshot.state, PresentationState::NeedsRecreation);
    assert!(snapshot.dimensions.is_none() && snapshot.image_dimensions.is_none());
    assert!(snapshot.surface_transform.is_none() && snapshot.composite_alpha.is_none());
    let device = snapshot
        .device
        .expect("the presenter still owns its device");
    assert!(device.software_device && device.name.to_ascii_lowercase().contains("llvmpipe"));
    let mut refused = worker
        .submit(PresentationRequest::Vector(Arc::new(frame(
            WIDTH, HEIGHT, BLUE,
        ))))
        .unwrap();
    assert!(
        matches!(
            wait(&mut refused),
            Err(PresentationWorkerError::Native {
                error: PresentationError::State(PresentationState::NeedsRecreation),
                ..
            })
        ),
        "a recoverable state refuses work without terminating the worker"
    );
    assert!(!worker.is_closed());
    let mut fixed = worker
        .submit(PresentationRequest::Recreate(dims(
            u32::from(WIDTH),
            u32::from(HEIGHT),
        )))
        .unwrap();
    assert!(matches!(
        wait(&mut fixed),
        Ok(PresentationReply::Recreated {
            state: PresentationState::Ready,
            ..
        })
    ));
    let content = Arc::new(frame(WIDTH, HEIGHT, GREEN));
    let mut presented = worker
        .submit(PresentationRequest::Vector(Arc::clone(&content)))
        .unwrap();
    assert!(matches!(
        wait(&mut presented),
        Ok(PresentationReply::VectorPresented(_))
    ));
    let reference = cpu(&content);
    let pixels = window.wait_pixels(WIDTH, HEIGHT, |p| {
        rgb_close(p, reference.pixels(), GPU_TOLERANCE)
    });
    assert!(rgb_close(&pixels, reference.pixels(), GPU_TOLERANCE));
    worker.request_shutdown();
    join(&worker);
    assert_eq!(
        Arc::strong_count(&window),
        1,
        "shutdown closed the presenter and its surface"
    );
    assert_no_gpu_node();
}

#[test]
fn destroyed_windows_stop_presentation_until_the_presenter_closes() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let mut presenter = VulkanPresentationContext::for_window(window.native())
        .unwrap()
        .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))
        .unwrap();
    presenter.present_clear(GREEN).unwrap();
    window.destroy_window();
    let mut outcome = presenter.present_clear(RED);
    let mut attempts = 1;
    for _ in 0..3 {
        if outcome.is_err() || presenter.state() != PresentationState::Ready {
            break;
        }
        outcome = presenter.present_clear(RED);
        attempts += 1;
    }
    eprintln!(
        "after window destruction ({attempts}): {outcome:?} -> {:?}",
        presenter.state()
    );
    match presenter.state() {
        PresentationState::SurfaceLost => {
            assert!(matches!(outcome, Err(PresentationError::Driver { .. })));
            assert!(matches!(
                presenter.recreate(dims(u32::from(WIDTH), u32::from(HEIGHT))),
                Err(PresentationError::State(PresentationState::SurfaceLost))
            ));
        }
        PresentationState::NeedsRecreation => {
            assert!(
                presenter
                    .recreate(dims(u32::from(WIDTH), u32::from(HEIGHT)))
                    .is_err()
            );
            assert_ne!(presenter.state(), PresentationState::Ready);
        }
        other => panic!("a destroyed window cannot stay presentable: {other:?}"),
    }
    assert!(
        presenter
            .present_vector(&frame(WIDTH, HEIGHT, BLUE))
            .is_err()
    );
    assert!(matches!(
        presenter.submit_vector(&frame(WIDTH, HEIGHT, BLUE)),
        Err(PresentationError::State(_))
    ));
    let report = presenter.close_with_timings();
    assert!(
        report.closed(),
        "close still retires and releases everything: {:?}",
        report.error
    );
    assert_no_gpu_node();
}

#[test]
fn surface_loss_terminates_the_worker_but_still_runs_an_accepted_close() {
    let window = XcbWindow::open(WIDTH, HEIGHT);
    let owner = Arc::clone(&window);
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let (created, presenter_ready) = std::sync::mpsc::channel();
    let worker = PresentationWorker::with_factory(move || {
        let mut presenter = VulkanPresentationContext::for_window(owner.native())?
            .create(selection(u32::from(WIDTH), u32::from(HEIGHT)))?;
        // One frame before the loss: the WSI learns of a destroyed window from that frame.
        presenter.present_clear(GREEN)?;
        created.send(()).unwrap();
        factory_gate.pass();
        // Lavapipe's xcb WSI reports the loss from the second frame after the destruction.
        let _ = presenter.present_clear(GREEN);
        Ok(presenter)
    })
    .unwrap();
    let mut doomed = worker.submit(PresentationRequest::Clear(RED)).unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    presenter_ready
        .recv_timeout(POLL_LIMIT)
        .expect("the factory created the presenter");
    window.destroy_window();
    guard.release();
    let doomed = wait(&mut doomed);
    assert!(
        matches!(
            doomed,
            Err(PresentationWorkerError::Native {
                error: PresentationError::Driver { .. },
                state: PresentationState::SurfaceLost
            }) | Err(PresentationWorkerError::LifecycleTerminated(
                PresentationState::SurfaceLost
            ))
        ),
        "{doomed:?}"
    );
    assert!(matches!(
        wait(&mut info),
        Err(PresentationWorkerError::LifecycleTerminated(
            PresentationState::SurfaceLost
        ))
    ));
    assert!(
        matches!(wait(&mut close), Ok(PresentationReply::Closed)),
        "an accepted Close still releases the lost surface's resources"
    );
    join(&worker);
    let late = worker
        .submit(PresentationRequest::Clear(BLUE))
        .err()
        .expect("terminal");
    assert!(matches!(
        late.error,
        PresentationWorkerError::LifecycleTerminated(PresentationState::SurfaceLost)
    ));
    assert!(matches!(late.request, PresentationRequest::Clear(pixel) if pixel == BLUE));
    assert!(worker.take_retired_timings().is_some());
    assert_eq!(Arc::strong_count(&window), 1);
    assert_no_gpu_node();
}
