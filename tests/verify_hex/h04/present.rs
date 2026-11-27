//! Module: hex_toolkit.tests.verify_hex.h04.present
//! Purpose: Prove the explicit native presenter on lavapipe's headless surface: catalog
//! identity, swapchain metadata, clears, vector admission and presentation, ticketed flights,
//! recreation and close, plus profile and ICC output selection refusals.
//! Created: 2026-11-18
//! Architecture: VK_EXT_headless_surface never displays anything, so reports are asserted as
//! submission and retirement metadata only. Extents stay tiny; every presenter is closed.

use crate::hex_h04_support::{BLUE, RED, dims, polygon, scene, solid, srgb_icc};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NATIVE_VECTOR_FRAME_SLOTS, NativePresentDeadline, NativePresentationTimingSubmission,
    PresentationError, PresentationSelection, PresentationState, PresentationSurfaceKind,
    PresentationTimingCapability, VulkanPresentationContext, VulkanPresenter,
};

fn selection(width: u32, height: u32) -> PresentationSelection {
    PresentationSelection {
        device_index: 0,
        display_index: 0,
        mode_index: 0,
        plane_index: 0,
        dimensions: dims(width, height),
    }
}

fn context() -> VulkanPresentationContext {
    VulkanPresentationContext::new(PresentationSurfaceKind::Headless)
        .expect("lavapipe provides the headless surface catalog")
}

pub fn headless(width: u32, height: u32) -> VulkanPresenter {
    context().create(selection(width, height)).unwrap()
}

pub fn opaque_scene(width: u32, height: u32) -> VectorScene {
    scene(
        width,
        height,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (7.0, 1.0), (3.0, 5.5)]), RED)],
    )
}

#[test]
fn headless_catalog_retains_software_identity_without_displays() {
    let catalog = context();
    assert_eq!(catalog.surface_kind(), PresentationSurfaceKind::Headless);
    assert!(catalog.device_count() >= 1);
    let device = catalog.device(0).unwrap().clone();
    assert!(device.software_device);
    assert_eq!(device.index, 0);
    assert_eq!((device.display_count, device.plane_count), (0, 0));
    assert!(device.name.to_ascii_lowercase().contains("llvmpipe"));
    assert!(catalog.device(catalog.device_count()).is_none());
    assert!(catalog.display(0, 0).is_none());
    assert!(catalog.mode(0, 0, 0).is_none());
    let foreign = PresentationSelection {
        device_index: catalog.device_count(),
        ..selection(4, 4)
    };
    assert!(matches!(
        catalog.create(foreign),
        Err(PresentationError::InvalidSelection)
    ));
    assert!(matches!(
        context().create(selection(8192, 4096)),
        Err(PresentationError::Capacity(_))
    ));
    match VulkanPresentationContext::new(PresentationSurfaceKind::DirectDisplay) {
        Ok(direct) => {
            eprintln!("direct display catalog: {} devices", direct.device_count());
            for index in 0..direct.device_count() {
                assert!(direct.device(index).unwrap().software_device);
            }
        }
        Err(error) => {
            eprintln!("direct display refused: {error}");
            assert!(matches!(
                error,
                PresentationError::Unsupported(_) | PresentationError::Driver { .. }
            ))
        }
    }
}

#[test]
fn headless_presenter_clears_recreates_and_closes_with_exact_metadata() {
    let mut presenter = headless(8, 6);
    assert_eq!(presenter.state(), PresentationState::Ready);
    assert_eq!(
        presenter.surface_kind(),
        Some(PresentationSurfaceKind::Headless)
    );
    assert_eq!(presenter.dimensions(), Some(dims(8, 6)));
    assert_eq!(presenter.image_dimensions(), Some(dims(8, 6)));
    assert_eq!(presenter.output_profile(), Some(RgbProfile::Srgb));
    assert_eq!(
        presenter.color_space(),
        Some(ash::vk::ColorSpaceKHR::SRGB_NONLINEAR)
    );
    assert!(presenter.icc_output().is_none());
    assert!(presenter.display_plane().is_none());
    assert!(presenter.device().unwrap().software_device);
    let report = presenter.present_clear(RED).unwrap();
    assert_eq!(report.surface_kind, PresentationSurfaceKind::Headless);
    assert_eq!(report.dimensions, dims(8, 6));
    assert!(report.graphics_completed);
    assert_eq!(report.output_profile, Some(RgbProfile::Srgb));
    assert!(matches!(
        report.timing_submission,
        NativePresentationTimingSubmission::Untracked(_)
    ));
    assert!(matches!(
        presenter.present_clear(RgbaPixel::new(1, 2, 3, 4)),
        Err(PresentationError::Unsupported(_))
    ));
    assert_eq!(
        presenter.state(),
        PresentationState::Ready,
        "refusal acquires nothing"
    );
    eprintln!(
        "timing capability: {:?}",
        presenter.presentation_timing_capability()
    );
    if presenter.presentation_timing_capability() == PresentationTimingCapability::Unavailable {
        assert!(
            presenter
                .present_clear_at(BLUE, NativePresentDeadline::MonotonicNanoseconds(1))
                .is_err()
        );
        assert!(matches!(
            presenter.refresh_cycle_duration(),
            Err(PresentationError::Unsupported(_))
        ));
    }
    assert_eq!(presenter.state(), PresentationState::Ready);
    presenter.recreate(dims(5, 3)).unwrap();
    assert_eq!(presenter.dimensions(), Some(dims(5, 3)));
    let second = presenter.present_clear(BLUE).unwrap();
    assert_eq!(second.dimensions, dims(5, 3));
    presenter.close().unwrap();
    assert_eq!(presenter.state(), PresentationState::Closed);
    presenter.close().unwrap();
    assert!(presenter.device().is_none() && presenter.dimensions().is_none());
    assert!(matches!(
        presenter.present_clear(RED),
        Err(PresentationError::State(PresentationState::Closed))
    ));
    assert!(matches!(
        presenter.recreate(dims(2, 2)),
        Err(PresentationError::State(PresentationState::Closed))
    ));
    let report = presenter.close_with_timings();
    assert!(report.closed());
    let dropped = headless(2, 2);
    drop(dropped);
    assert!(VulkanPresenter::monotonic_nanoseconds().unwrap() > 0);
}

#[test]
fn native_vector_frames_check_extent_and_alpha_before_acquiring_and_present_on_device() {
    let mut presenter = headless(8, 6);
    let wrong = opaque_scene(7, 6);
    assert!(matches!(
        presenter.present_vector(&wrong),
        Err(PresentationError::InvalidSelection)
    ));
    let translucent = scene(
        8,
        6,
        RgbaPixel::new(0, 0, 0, 10),
        VectorCoverage::Center,
        &[],
    );
    assert!(matches!(
        presenter.present_vector(&translucent),
        Err(PresentationError::Unsupported(_))
    ));
    assert_eq!(presenter.state(), PresentationState::Ready);
    let prepared = opaque_scene(8, 6);
    let report = presenter.present_vector(&prepared).unwrap();
    assert!(
        report.gpu_timestamps.is_none(),
        "the blocking path is not instrumented"
    );
    assert!(report.presentation.graphics_completed);
    assert_eq!(report.presentation.dimensions, dims(8, 6));
    let again = presenter.present_vector(&prepared).unwrap();
    assert_eq!(
        again.presentation.surface_kind,
        PresentationSurfaceKind::Headless
    );
    presenter.close().unwrap();
    assert!(matches!(
        presenter.present_vector(&prepared),
        Err(PresentationError::State(PresentationState::Closed))
    ));
}

#[test]
fn native_vector_tickets_transfer_outcomes_once_and_bound_flight_slots() {
    let mut presenter = headless(8, 6);
    let prepared = opaque_scene(8, 6);
    let empty = presenter.vector_flights();
    assert_eq!(empty.capacity, NATIVE_VECTOR_FRAME_SLOTS);
    assert_eq!((empty.leased, empty.unresolved), (0, 0));
    let tickets: Vec<_> = (0..NATIVE_VECTOR_FRAME_SLOTS)
        .map(|_| presenter.submit_vector(&prepared).unwrap())
        .collect();
    assert_eq!(presenter.vector_flights().leased, NATIVE_VECTOR_FRAME_SLOTS);
    assert!(matches!(
        presenter.submit_vector(&prepared),
        Err(PresentationError::VectorBackpressure)
    ));
    for ticket in &tickets {
        let report = presenter.wait_vector(*ticket).unwrap();
        assert!(report.presentation.graphics_completed);
    }
    assert!(matches!(
        presenter.wait_vector(tickets[0]),
        Err(PresentationError::MissingVectorTicket)
    ));
    assert_eq!(presenter.vector_flights().leased, 0);
    let mut other = headless(8, 6);
    let foreign = other.submit_vector(&prepared).unwrap();
    assert!(matches!(
        presenter.poll_vector(foreign),
        Err(PresentationError::ForeignVectorTicket)
    ));
    other.wait_vector(foreign).unwrap();
    let pending = presenter.submit_vector(&prepared).unwrap();
    presenter.present_clear(BLUE).unwrap();
    let collected = presenter.wait_vector(pending).unwrap();
    assert!(
        collected.presentation.graphics_completed,
        "clear barriers keep results"
    );
    presenter.close().unwrap();
    other.close().unwrap();
}

#[test]
fn output_profile_and_icc_selection_reject_unsupported_surfaces_without_substitution() {
    match context().create_with_profile(selection(4, 4), RgbProfile::DisplayP3) {
        Ok(mut presenter) => {
            eprintln!("headless Display P3 swapchain selected");
            assert_eq!(presenter.output_profile(), Some(RgbProfile::DisplayP3));
            presenter.close().unwrap();
        }
        Err(error) => {
            eprintln!("Display P3 refused: {error}");
            assert!(matches!(error, PresentationError::Unsupported(_)))
        }
    }
    match context().create_with_icc(selection(4, 4), srgb_icc()) {
        Ok(mut presenter) => {
            eprintln!("headless ICC pass-through swapchain selected");
            assert!(presenter.output_profile().is_none());
            assert!(presenter.icc_output().is_some());
            assert_eq!(
                presenter.color_space(),
                Some(ash::vk::ColorSpaceKHR::PASS_THROUGH_EXT)
            );
            presenter.close().unwrap();
        }
        Err(error) => {
            eprintln!("ICC output refused: {error}");
            assert!(matches!(error, PresentationError::Unsupported(_)))
        }
    }
    let mut srgb = context()
        .create_with_profile(selection(4, 4), RgbProfile::Srgb)
        .unwrap();
    assert_eq!(srgb.output_profile(), Some(RgbProfile::Srgb));
    srgb.close().unwrap();
}

#[test]
fn recreate_and_close_retire_pending_flights_while_keeping_collectable_results() {
    let mut presenter = headless(8, 6);
    let before = presenter.submit_vector(&opaque_scene(8, 6)).unwrap();
    presenter.recreate(dims(6, 4)).unwrap();
    let flights = presenter.vector_flights();
    assert_eq!(
        flights.graphics_pending, 0,
        "recreation is a retirement barrier"
    );
    assert_eq!(
        flights.leased, 1,
        "the old result is still owned by its ticket"
    );
    let collected = presenter
        .poll_vector(before)
        .unwrap()
        .expect("already retired");
    assert_eq!(collected.presentation.dimensions, dims(8, 6));
    assert_eq!(presenter.state(), PresentationState::Ready);
    assert!(matches!(
        presenter.submit_vector(&opaque_scene(8, 6)),
        Err(PresentationError::InvalidSelection)
    ));
    let after = presenter.submit_vector(&opaque_scene(6, 4)).unwrap();
    assert_ne!(after, before, "tickets are never reused");
    presenter.close().unwrap();
    assert!(matches!(
        presenter.wait_vector(after),
        Err(PresentationError::State(PresentationState::Closed))
    ));
    assert_eq!(presenter.vector_flights().leased, 0);
}
