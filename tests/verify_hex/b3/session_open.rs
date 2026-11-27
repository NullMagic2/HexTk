//! Module: hex_toolkit.tests.verify_hex.b3.session_open
//! Purpose: Prove AudioSessionProposal opening on fake nodes: lazy setup, exact refinement and
//! configuration evidence, the paired control source, opt-in timestamps, planar access and the
//! original PCM or control causes of failed setups.
//! Created: 2026-11-25
//! Architecture: Proposals open through fake PCM factories (alone or paired with a fake control
//! node); assertions read the session's configuration and the fake's call logs, which show that
//! opening never prepares, starts, discovers or writes.

use crate::fake_alsa::abi::{EBUSY, EINVAL, PCM_HW_REFINE, PCM_STATUS_EXT};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_b3_support::{
    BUFFER, CARD, CHANNELS, PERIOD, RATE, SOURCE_DEVICE, STEREO, TARGET_DEVICE, card, endpoint,
    finish, paired_ids, pcm_session, proposal, proposal_with, request, session_failure,
    session_reply,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceError, AudioPcmAccess, AudioPcmAudioTimestampType,
    AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmRejection, AudioPcmState,
    AudioPcmTimestampClock, AudioPcmTimestampOutcome, AudioPcmTimestampRequest,
    AudioPcmWorkerDeviceFactoryError, AudioPcmWorkerDevices, AudioPcmWorkerError,
    AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSessionError, AudioSessionPcmFailure,
    AudioSessionProposal, ChannelPosition,
};
use std::task::Poll;

/// A second card index whose control descriptor must not pair with CARD's PCM.
const OTHER_CARD: u32 = CARD + 1;
const SETUP_CALLS: [&str; 6] = [
    "PVERSION",
    "INFO",
    "HW_REFINE",
    "HW_REFINE",
    "HW_PARAMS",
    "SW_PARAMS",
];

#[test]
fn pcm_only_and_paired_opening_retain_the_exact_refinement_and_accepted_setup() {
    let card = card();
    let capture = proposal_with(
        AudioPcmDirection::Capture,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwInterleaved,
    );
    let query = capture.refinement_request();
    let session = pcm_session(&card, capture);
    let configuration = session.configuration();
    assert_eq!(
        configuration.info().endpoint,
        endpoint(SOURCE_DEVICE, AudioPcmDirection::Capture)
    );
    assert_eq!(
        configuration.requested(),
        &request(AudioPcmFormat::Signed32Le)
    );
    assert_eq!(
        configuration.requested_access(),
        AudioPcmAccess::RwInterleaved
    );
    assert_eq!(configuration.refinement().request, query);
    assert_eq!(
        configuration.refinement().subdevice,
        configuration.info().subdevice
    );
    assert_eq!(configuration.refinement().rate_numerator, RATE);
    let accepted = configuration.accepted();
    assert_eq!(
        (
            accepted.format,
            accepted.channels,
            accepted.period_frames,
            accepted.buffer_frames
        ),
        (AudioPcmFormat::Signed32Le, CHANNELS, PERIOD, BUFFER)
    );
    assert_eq!(accepted.timestamp_clock, None);
    assert_eq!(configuration.control_event_source(), None);
    assert_eq!(session.declared_positions(), STEREO);
    let capture_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Capture);
    assert_eq!(call_names(&capture_pcm.calls()), SETUP_CALLS);
    finish(session);

    let playback = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let paired = crate::hex_b3_support::paired_session(&card);
    let source = paired
        .configuration()
        .control_event_source()
        .expect("paired sessions seal their control source");
    assert_eq!(source.card_index(), CARD);
    let ids = paired_ids(&paired);
    assert!(ids.iter().all(|id| source.owns(id)));
    assert_eq!(call_names(&playback.calls()), SETUP_CALLS);
    let control_calls = call_names(&card.calls());
    assert!(
        control_calls
            .iter()
            .all(|name| !matches!(*name, "ELEM_WRITE" | "PCM_NEXT_DEVICE" | "ELEM_LOCK")),
        "opening neither writes nor discovers: {control_calls:?}"
    );
    let AudioPcmWorkerReply::StatusObserved(status) =
        session_reply(&paired, AudioPcmWorkerRequest::Status)
    else {
        panic!("status reply");
    };
    assert_eq!(status.state, AudioPcmState::Setup, "opening never prepares");
    assert_eq!(card.clients(), 1, "one paired control descriptor");
    finish(paired);
    assert!(!playback.is_open());
    assert_eq!(card.clients(), 0);
    assert_clean_process();
}

#[test]
fn opening_is_lazy_and_a_finished_open_future_transfers_its_session_once() {
    let card = card();
    let playback = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    drop(proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open(playback.factory()));
    drop(
        proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open_with_controls(
            card.paired_factory(
                SOURCE_DEVICE,
                AudioPcmDirection::Playback,
                AudioControlOpenMode::ReadWrite,
            ),
        ),
    );
    assert!(!playback.is_open() && playback.calls().is_empty());
    assert!(card.calls().is_empty() && card.clients() == 0);

    let mut opening = proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open(playback.factory());
    let session = block_on(&mut opening).expect("session");
    assert!(matches!(
        poll_once(&mut opening),
        Poll::Ready(Err(AudioSessionError::AlreadyTaken))
    ));
    assert_eq!(call_names(&playback.calls()), SETUP_CALLS);
    finish(session);
    assert_clean_process();
}

fn init_source(error: AudioSessionError) -> AudioPcmError {
    match error {
        AudioSessionError::PcmWorker(AudioPcmWorkerError::InitializationFailed {
            request: AudioPcmWorkerRequest::Info,
            source,
        }) => std::sync::Arc::try_unwrap(source).expect("sole owner of the setup error"),
        other => panic!("PCM setup failure expected, got {other:?}"),
    }
}

fn control_init_source(error: AudioSessionError) -> std::sync::Arc<AudioDeviceError> {
    match error {
        AudioSessionError::PcmWorker(AudioPcmWorkerError::ControlInitializationFailed {
            request: AudioPcmWorkerRequest::Info,
            source,
        }) => source,
        other => panic!("control setup failure expected, got {other:?}"),
    }
}

#[test]
fn setup_failures_keep_the_original_pcm_and_control_causes_and_close_both_nodes() {
    let card = card();
    let playback = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let held = playback.open_node().expect("another opener");
    let busy =
        block_on(proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open(playback.factory()))
            .expect_err("busy substream");
    assert!(matches!(
        init_source(busy),
        AudioPcmError::Io { source, .. } if source.raw_os_error() == Some(EBUSY)
    ));
    drop(held);

    playback.inject(PCM_HW_REFINE, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let refused =
        block_on(proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open(playback.factory()))
            .expect_err("refinement refused");
    assert!(matches!(
        init_source(refused),
        AudioPcmError::CapabilityQueryRejected { source } if source.raw_os_error() == Some(EINVAL)
    ));
    assert!(!call_names(&playback.calls()).contains(&"HW_PARAMS"));
    assert!(!playback.is_open());

    let other = FakeCard::new(OTHER_CARD).build();
    let (pcm_card, control_card) = (card.clone(), other.clone());
    let foreign = block_on(
        proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open_with_controls(move || {
            Ok(AudioPcmWorkerDevices {
                pcm: pcm_card
                    .pcm(SOURCE_DEVICE, AudioPcmDirection::Playback)
                    .open_device()
                    .map_err(AudioPcmWorkerDeviceFactoryError::Pcm)?,
                control: control_card
                    .open_control(AudioControlOpenMode::ReadWrite)
                    .map_err(AudioPcmWorkerDeviceFactoryError::Control)?,
            })
        }),
    )
    .expect_err("control of another card");
    assert!(matches!(
        *control_init_source(foreign),
        AudioDeviceError::ChannelMapAssociationMismatch
    ));
    assert_eq!(
        (playback.is_open(), other.clients()),
        (false, 0),
        "both refused descriptors are closed"
    );

    let wrong_pcm = block_on(
        proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open_with_controls(
            card.paired_factory(
                TARGET_DEVICE,
                AudioPcmDirection::Playback,
                AudioControlOpenMode::ReadWrite,
            ),
        ),
    )
    .expect_err("PCM of another device");
    assert!(matches!(
        init_source(wrong_pcm),
        AudioPcmError::IdentityChanged
    ));
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    assert!(!call_names(&target.calls()).contains(&"HW_REFINE"));

    let failing = block_on(
        proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open_with_controls(|| {
            Err(AudioPcmWorkerDeviceFactoryError::Control(
                AudioDeviceError::InvalidCardIndex,
            ))
        }),
    )
    .expect_err("control factory failure");
    assert!(matches!(
        *control_init_source(failing),
        AudioDeviceError::InvalidCardIndex
    ));
    assert_eq!(card.clients(), 0);
    assert!(!target.is_open() && !playback.is_open());
    assert_clean_process();
}

#[test]
fn invalid_proposals_are_refused_before_any_factory_runs() {
    let mut zero_rate = request(AudioPcmFormat::Signed16Le);
    zero_rate.rate = 0;
    let mut uneven = request(AudioPcmFormat::Signed16Le);
    uneven.buffer_frames = PERIOD + 1;
    let mut duplicate = request(AudioPcmFormat::Signed16Le);
    duplicate.positions = vec![ChannelPosition::FrontLeft; CHANNELS];
    let mut empty = request(AudioPcmFormat::Signed16Le);
    empty.positions.clear();
    for invalid in [zero_rate, uneven, duplicate, empty] {
        let refused = AudioSessionProposal::new(
            endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
            invalid,
        );
        assert!(
            matches!(refused, Err(AudioSessionError::Pcm(_))),
            "{refused:?}"
        );
    }
    let valid = proposal(SOURCE_DEVICE, AudioPcmDirection::Playback);
    assert_eq!(valid.access(), AudioPcmAccess::RwInterleaved);
    assert_eq!(valid.timestamp_clock(), None);
    assert_eq!(valid.refinement_request().endpoint, valid.endpoint());
    assert_eq!(valid.configuration(), &request(AudioPcmFormat::Signed16Le));
    assert_clean_process();
}

#[test]
fn opt_in_timestamps_and_planar_access_survive_refinement_and_configuration() {
    let card = card();
    let timed = proposal(SOURCE_DEVICE, AudioPcmDirection::Playback)
        .with_timestamps(AudioPcmTimestampClock::MonotonicRaw);
    assert_eq!(
        timed.timestamp_clock(),
        Some(AudioPcmTimestampClock::MonotonicRaw)
    );
    let session = pcm_session(&card, timed);
    assert_eq!(
        session.configuration().accepted().timestamp_clock,
        Some(AudioPcmTimestampClock::MonotonicRaw)
    );
    assert!(matches!(
        session_reply(&session, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let request = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: false,
    };
    let AudioPcmWorkerReply::TimestampObserved(AudioPcmTimestampOutcome::Observed(snapshot)) =
        session_reply(&session, AudioPcmWorkerRequest::StatusExt(request))
    else {
        panic!("timestamp snapshot through the session");
    };
    assert_eq!(snapshot.clock, AudioPcmTimestampClock::MonotonicRaw);
    assert_eq!(snapshot.request, request);
    assert_eq!(snapshot.status.state, AudioPcmState::Prepared);
    let playback = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    assert_eq!(
        playback
            .calls()
            .iter()
            .filter(|call| call.command == PCM_STATUS_EXT)
            .count(),
        1
    );
    finish(session);

    let planar = proposal_with(
        AudioPcmDirection::Playback,
        AudioPcmFormat::Signed16Le,
        AudioPcmAccess::RwNonInterleaved,
    );
    let query = planar.refinement_request();
    let session = pcm_session(&card, planar);
    let configuration = session.configuration();
    assert_eq!(
        (
            configuration.requested_access(),
            configuration.accepted().access
        ),
        (
            AudioPcmAccess::RwNonInterleaved,
            AudioPcmAccess::RwNonInterleaved
        )
    );
    assert_eq!(configuration.refinement().request, query);
    session_reply(&session, AudioPcmWorkerRequest::Prepare);
    let planes = vec![vec![7_i16; PERIOD]; CHANNELS];
    let AudioPcmWorkerReply::IntegerPlanarTransferred {
        planes: returned,
        outcome,
        ..
    } = session_reply(
        &session,
        AudioPcmWorkerRequest::WriteIntegerPlanar(planes.clone()),
    )
    else {
        panic!("planar transfer");
    };
    assert_eq!(returned, planes);
    assert!(outcome.is_ok());
    let interleaved = vec![0_i16; PERIOD * CHANNELS];
    let AudioSessionPcmFailure::Preflight { request, reason } = session_failure(
        &session,
        AudioPcmWorkerRequest::WriteInteger(interleaved.clone()),
    ) else {
        panic!("interleaved request refused by the planar session");
    };
    assert!(matches!(reason, AudioPcmRejection::WrongAccess));
    assert!(
        matches!(request, AudioPcmWorkerRequest::WriteInteger(samples) if samples == interleaved)
    );
    finish(session);
    assert_clean_process();
}
