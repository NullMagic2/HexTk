//! Module: hex_toolkit.tests.verify_hex.h04b.present_life
//! Purpose: Prove headless presenter lifecycles and bounds: independent catalogs consumed by
//! create, selection index refusals, recreate failures that keep the presenter recoverable,
//! swapchain generations, close/drop in every order, vector ticket qualification across
//! barriers, and unsupported native timing that rejects deadlines before any work.
//! Created: 2026-11-25
//! Architecture: VK_EXT_headless_surface on lavapipe; reports are submission and retirement
//! metadata only. Swapchain generations are observed through timing batches, which carry the
//! exact queried generation even when the timing extension is unavailable.

use crate::hex_h04b_support::*;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NATIVE_VECTOR_FRAME_SLOTS, NativePresentDeadline, NativePresentationTimingSubmission,
    NativePresentationTimingUntracked, PresentationError, PresentationSelection, PresentationState,
    PresentationSurfaceKind, PresentationTimingCapability, VulkanPresentationContext,
    VulkanPresenter,
};

fn context() -> VulkanPresentationContext {
    VulkanPresentationContext::new(PresentationSurfaceKind::Headless)
        .expect("lavapipe headless catalog")
}

fn headless(width: u32, height: u32) -> VulkanPresenter {
    context().create(selection(width, height)).unwrap()
}

fn frame(width: u32, height: u32) -> VectorScene {
    scene(
        width,
        height,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (7.0, 1.0), (3.0, 5.5)]), RED)],
    )
}

fn generation(presenter: &mut VulkanPresenter) -> Option<u64> {
    presenter
        .take_presentation_timings()
        .unwrap()
        .queried_generation
}

#[test]
fn headless_catalogs_are_independent_consumed_by_create_and_bound_every_index() {
    let first = context();
    let second = context();
    assert_eq!(first.device_count(), second.device_count());
    assert_eq!(
        first.device(0).unwrap().name,
        second.device(0).unwrap().name
    );
    assert!(first.device(0).unwrap().api_version >= ash::vk::API_VERSION_1_1);
    drop(second);
    assert!(
        first.device(0).unwrap().software_device,
        "dropping a sibling changes nothing"
    );
    for indexed in [
        PresentationSelection {
            display_index: 1,
            ..selection(4, 4)
        },
        PresentationSelection {
            mode_index: 1,
            ..selection(4, 4)
        },
        PresentationSelection {
            plane_index: 1,
            ..selection(4, 4)
        },
        PresentationSelection {
            device_index: usize::MAX,
            ..selection(4, 4)
        },
    ] {
        assert!(matches!(
            context().create(indexed),
            Err(PresentationError::InvalidSelection)
        ));
    }
    assert!(matches!(
        context().create(selection(16_384, 1_025)),
        Err(PresentationError::Capacity(_))
    ));
    let mut presenter = first.create(selection(4, 4)).unwrap();
    assert_eq!(presenter.device().unwrap().index, 0);
    presenter.close().unwrap();
    match VulkanPresentationContext::new(PresentationSurfaceKind::DirectDisplay) {
        Ok(direct) => {
            assert_eq!(
                direct.surface_kind(),
                PresentationSurfaceKind::DirectDisplay
            );
            let displays = direct.device(0).map_or(0, |device| device.display_count);
            eprintln!(
                "direct catalog: {} devices, {displays} displays",
                direct.device_count()
            );
            assert!(direct.display(0, displays).is_none());
            assert!(direct.mode(0, displays, 0).is_none());
            if displays == 0 {
                assert!(matches!(
                    direct.create(selection(4, 4)),
                    Err(PresentationError::InvalidSelection)
                ));
            }
        }
        Err(error) => {
            eprintln!("direct display refused: {error}");
            assert!(matches!(error, PresentationError::Unsupported(_)));
        }
    }
    assert_no_gpu_node();
}

#[test]
fn recreate_failures_keep_the_presenter_recoverable_and_generations_advance() {
    let mut presenter = headless(8, 6);
    assert_eq!(generation(&mut presenter), Some(1));
    presenter.present_clear(RED).unwrap();
    assert!(matches!(
        presenter.recreate(dims(16_384, 1_025)),
        Err(PresentationError::Capacity(_))
    ));
    assert_eq!(
        presenter.state(),
        PresentationState::Ready,
        "extent refusal retires nothing"
    );
    assert_eq!(presenter.dimensions(), Some(dims(8, 6)));
    assert_eq!(generation(&mut presenter), Some(1));
    presenter.recreate(dims(8, 6)).unwrap();
    assert_eq!(
        generation(&mut presenter),
        Some(2),
        "same extent still builds a new swapchain"
    );
    presenter.recreate(dims(3, 2)).unwrap();
    assert_eq!(generation(&mut presenter), Some(3));
    assert_eq!(presenter.image_dimensions(), Some(dims(3, 2)));
    presenter.present_clear(BLUE).unwrap();
    presenter.present_vector(&frame(3, 2)).unwrap();
    presenter.close().unwrap();
    assert_eq!(
        generation(&mut presenter),
        None,
        "no swapchain is queried after close"
    );
    assert_eq!(
        presenter.presentation_timing_capability(),
        PresentationTimingCapability::Unavailable,
        "the historical capability survives close"
    );
    assert!(matches!(
        presenter.recreate(dims(3, 2)),
        Err(PresentationError::State(PresentationState::Closed))
    ));
    assert_no_gpu_node();
}

#[test]
fn presenters_close_and_drop_in_every_order_without_frames_or_with_pending_tickets() {
    let mut idle = headless(4, 4);
    idle.close().unwrap();
    idle.close().unwrap();
    let report = idle.close_with_timings();
    assert!(report.closed() && report.error.is_none() && report.unobserved.is_empty());
    assert!(idle.discard_pending_presentation_timings().is_empty());
    assert!(idle.device().is_none() && idle.surface_kind().is_none());
    assert!(idle.surface_transform().is_none() && idle.composite_alpha().is_none());
    assert!(idle.output_profile().is_none() && idle.color_space().is_none());
    assert_eq!(idle.vector_flights().leased, 0);

    drop(headless(4, 4));
    let mut cleared = headless(4, 4);
    cleared.present_clear(GREEN).unwrap();
    drop(cleared);

    let mut pending = headless(8, 6);
    let ticket = pending.submit_vector(&frame(8, 6)).unwrap();
    assert_eq!(pending.vector_flights().leased, 1);
    drop(pending);

    let mut closing = headless(8, 6);
    let tickets: Vec<_> = (0..NATIVE_VECTOR_FRAME_SLOTS)
        .map(|_| closing.submit_vector(&frame(8, 6)).unwrap())
        .collect();
    let report = closing.close_with_timings();
    assert!(
        report.closed(),
        "close retires every flight before releasing the device"
    );
    for ticket in tickets.into_iter().chain([ticket]) {
        assert!(matches!(
            closing.poll_vector(ticket),
            Err(PresentationError::State(PresentationState::Closed))
        ));
    }
    let flights = closing.vector_flights();
    assert_eq!(
        (flights.leased, flights.unresolved, flights.capacity),
        (0, 0, NATIVE_VECTOR_FRAME_SLOTS)
    );
    assert!(matches!(
        closing.submit_vector(&frame(8, 6)),
        Err(PresentationError::State(PresentationState::Closed))
    ));
    assert_no_gpu_node();
}

#[test]
fn vector_flights_qualify_completion_once_and_survive_blocking_barriers() {
    let mut presenter = headless(8, 6);
    let mut stranger = headless(8, 6);
    let foreign = stranger.submit_vector(&frame(8, 6)).unwrap();
    assert!(
        matches!(
            presenter.poll_vector(foreign),
            Err(PresentationError::MissingVectorTicket)
        ),
        "a presenter without flights knows no ticket at all"
    );
    let tickets: Vec<_> = (0..NATIVE_VECTOR_FRAME_SLOTS)
        .map(|_| presenter.submit_vector(&frame(8, 6)).unwrap())
        .collect();
    assert!(matches!(
        presenter.poll_vector(foreign),
        Err(PresentationError::ForeignVectorTicket)
    ));
    let state = presenter.vector_flights();
    assert_eq!(state.leased, NATIVE_VECTOR_FRAME_SLOTS);
    assert!(state.unresolved <= NATIVE_VECTOR_FRAME_SLOTS);
    // The blocking path qualifies earlier flights first; their results stay leased.
    presenter.present_vector(&frame(8, 6)).unwrap();
    let after = presenter.vector_flights();
    assert_eq!(after.leased, NATIVE_VECTOR_FRAME_SLOTS);
    assert_eq!((after.graphics_pending, after.presentation_pending), (0, 0));
    assert_eq!(after.completed, NATIVE_VECTOR_FRAME_SLOTS);
    assert!(matches!(
        presenter.submit_vector(&frame(8, 6)),
        Err(PresentationError::VectorBackpressure)
    ));
    for (index, ticket) in tickets.iter().enumerate() {
        let report = presenter.poll_vector(*ticket).unwrap().expect("qualified");
        assert!(report.presentation.graphics_completed);
        assert!(
            report.gpu_timestamps.is_some(),
            "ticket frames are instrumented"
        );
        assert_eq!(
            presenter.vector_flights().leased,
            NATIVE_VECTOR_FRAME_SLOTS - index - 1
        );
        assert!(matches!(
            presenter.poll_vector(*ticket),
            Err(PresentationError::MissingVectorTicket)
        ));
    }
    let next = presenter.submit_vector(&frame(8, 6)).unwrap();
    assert!(!tickets.contains(&next), "sequences never repeat");
    let mut polled = None;
    assert!(eventually(|| {
        polled = presenter.poll_vector(next).unwrap();
        polled.is_some()
    }));
    stranger.wait_vector(foreign).unwrap();
    presenter.close().unwrap();
    stranger.close().unwrap();
    assert_no_gpu_node();
}

#[test]
fn unsupported_native_timing_rejects_deadlines_before_work_and_keeps_no_identities() {
    assert_eq!(
        NativePresentDeadline::default(),
        NativePresentDeadline::Immediate
    );
    assert_eq!(NativePresentDeadline::Immediate.nanoseconds(), 0);
    assert_eq!(
        NativePresentDeadline::MonotonicNanoseconds(5).nanoseconds(),
        5
    );
    let before = VulkanPresenter::monotonic_nanoseconds().unwrap();
    let mut presenter = headless(8, 6);
    assert_eq!(
        presenter.presentation_timing_capability(),
        PresentationTimingCapability::Unavailable
    );
    let later = VulkanPresenter::monotonic_nanoseconds().unwrap();
    assert!(later >= before);
    let deadline = NativePresentDeadline::MonotonicNanoseconds(later + 1_000_000);
    assert!(matches!(
        presenter.present_clear_at(RED, deadline),
        Err(PresentationError::Unsupported(_))
    ));
    assert!(matches!(
        presenter.present_vector_at(&frame(8, 6), deadline),
        Err(PresentationError::Unsupported(_))
    ));
    assert!(matches!(
        presenter.submit_vector_at(&frame(8, 6), deadline),
        Err(PresentationError::Unsupported(_))
    ));
    let untouched = presenter.vector_flights();
    assert_eq!((untouched.leased, untouched.unresolved), (0, 0));
    assert_eq!(presenter.state(), PresentationState::Ready);
    // An explicit zero deadline is the immediate request and needs no timing extension.
    let zero = NativePresentDeadline::MonotonicNanoseconds(0);
    let report = presenter.present_clear_at(GREEN, zero).unwrap();
    assert_eq!(
        report.timing_submission,
        NativePresentationTimingSubmission::Untracked(
            NativePresentationTimingUntracked::Unsupported
        )
    );
    let vector = presenter.present_vector_at(&frame(8, 6), zero).unwrap();
    assert_eq!(
        vector.presentation.timing_submission,
        report.timing_submission
    );
    let ticket = presenter.submit_vector_at(&frame(8, 6), zero).unwrap();
    let flight = presenter.wait_vector(ticket).unwrap();
    assert_eq!(
        flight.presentation.timing_submission,
        report.timing_submission
    );
    assert!(matches!(
        presenter.refresh_cycle_duration(),
        Err(PresentationError::Unsupported(_))
    ));
    let batch = presenter.take_presentation_timings().unwrap();
    assert!(batch.records.is_empty() && batch.unobserved.is_empty());
    assert!(batch.failure.is_none() && !batch.incomplete && batch.available_count.is_none());
    presenter.recreate(dims(4, 4)).unwrap();
    let retired = presenter.take_presentation_timings().unwrap();
    assert!(
        retired.unobserved.is_empty(),
        "nothing was tracked, so nothing retires"
    );
    let closed = presenter.close_with_timings();
    assert!(closed.closed() && closed.unobserved.is_empty());
    assert_eq!(closed.capability, PresentationTimingCapability::Unavailable);
    assert_eq!(closed.state, PresentationState::Closed);
    assert_no_gpu_node();
}

#[test]
fn reports_keep_profile_output_and_extent_metadata_through_recreation() {
    let mut presenter = context()
        .create_with_profile(selection(8, 6), RgbProfile::Srgb)
        .unwrap();
    let p3_frame = VectorScene::prepare(
        dims(8, 6),
        RgbaPixel::new(90, 140, 200, 255),
        RgbProfile::DisplayP3,
        VectorCoverage::Center,
        &[],
    )
    .unwrap();
    for _ in 0..2 {
        let blocking = presenter.present_vector(&p3_frame).unwrap();
        assert_eq!(blocking.presentation.output_profile, Some(RgbProfile::Srgb));
        assert!(blocking.presentation.icc_output.is_none());
        assert_eq!(
            blocking.presentation.color_space,
            ash::vk::ColorSpaceKHR::SRGB_NONLINEAR
        );
        let ticket = presenter.submit_vector(&p3_frame).unwrap();
        let flight = presenter.wait_vector(ticket).unwrap();
        assert_eq!(flight.presentation.output_profile, Some(RgbProfile::Srgb));
        assert_eq!(flight.presentation.format, blocking.presentation.format);
        let srgb = presenter.present_vector(&frame(8, 6)).unwrap();
        assert_eq!(srgb.presentation.format, blocking.presentation.format);
        presenter.recreate(dims(8, 6)).unwrap();
        assert_eq!(
            presenter.output_profile(),
            Some(RgbProfile::Srgb),
            "recreation keeps policy"
        );
    }
    presenter.close().unwrap();
    assert_no_gpu_node();
}
