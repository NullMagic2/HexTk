//! Module: hex_toolkit.tests.verify_hex.b3.session_edges
//! Purpose: Prove the session's boundary forwarding on fake nodes: unsupported pause, delay and
//! timestamp unavailability classified without dispatch or zero values, xrun and suspension
//! transfer outcomes that return the caller's buffers, and partial capture reads in float and
//! planar layouts that keep only the confirmed prefix meaningful.
//! Created: 2026-11-25
//! Architecture: Sessions open on fake device 0 of the standard hex3-b card or of a card whose
//! endpoint advertises neither pause nor resume; the fake's drivers force xrun and suspension
//! and push capture bytes, and the clock moves only through advance().

use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, call_names};
use crate::hex_b3_support::{
    BUFFER, CARD, CHANNELS, PERIOD, SOURCE_DEVICE, card, finish, pcm_session, proposal,
    proposal_with, session_reply, spec,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDelayUnavailable,
    AudioPcmDirection, AudioPcmFormat, AudioPcmPauseOutcome, AudioPcmState,
    AudioPcmTimestampOutcome, AudioPcmTimestampRequest, AudioPcmTimestampUnavailable,
    AudioPcmTransfer, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSession,
};

const NO_PAUSE_INFO: u32 = crate::fake_alsa::abi::PCM_INFO_MMAP
    | crate::fake_alsa::abi::PCM_INFO_MMAP_VALID
    | crate::fake_alsa::abi::PCM_INFO_INTERLEAVED
    | crate::fake_alsa::abi::PCM_INFO_NONINTERLEAVED;
const SAMPLE: f32 = 0.5;

fn delay(session: &AudioSession) -> AudioPcmDelayOutcome {
    match session_reply(session, AudioPcmWorkerRequest::Delay) {
        AudioPcmWorkerReply::DelayObserved(outcome) => outcome,
        other => panic!("delay reply {other:?}"),
    }
}

fn pause(session: &AudioSession, enable: bool) -> AudioPcmPauseOutcome {
    match session_reply(session, AudioPcmWorkerRequest::Pause(enable)) {
        AudioPcmWorkerReply::PauseObserved(outcome) => outcome,
        other => panic!("pause reply {other:?}"),
    }
}

fn start(session: &AudioSession) {
    session_reply(session, AudioPcmWorkerRequest::Prepare);
    session_reply(
        session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    session_reply(session, AudioPcmWorkerRequest::Start);
}

#[test]
fn unsupported_pause_and_unavailable_delay_or_timestamps_are_classified_without_zero_values() {
    let plain = FakeCard::new(CARD)
        .with_pcm(spec(SOURCE_DEVICE, AudioPcmDirection::Playback).info(NO_PAUSE_INFO))
        .build();
    let pcm = plain.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&plain, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    assert!(matches!(
        delay(&session),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::InvalidState)
    ));
    start(&session);
    assert_eq!(pause(&session, true), AudioPcmPauseOutcome::Unsupported);
    assert!(
        !call_names(&pcm.calls()).contains(&"PAUSE"),
        "never dispatched"
    );
    let request = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: true,
    };
    assert!(matches!(
        session_reply(&session, AudioPcmWorkerRequest::StatusExt(request)),
        AudioPcmWorkerReply::TimestampObserved(AudioPcmTimestampOutcome::Unavailable(
            AudioPcmTimestampUnavailable::Disabled
        ))
    ));
    pcm.force_xrun().unwrap();
    assert!(matches!(
        delay(&session),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Xrun)
    ));
    finish(session);

    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start(&session);
    pcm.force_xrun().unwrap();
    assert_eq!(pause(&session, true), AudioPcmPauseOutcome::Xrun);
    session_reply(&session, AudioPcmWorkerRequest::Prepare);
    start_after_prepare(&session);
    pcm.suspend().unwrap();
    assert!(matches!(
        delay(&session),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Suspended)
    ));
    let AudioPcmWorkerReply::StatusObserved(status) =
        session_reply(&session, AudioPcmWorkerRequest::Status)
    else {
        panic!("status");
    };
    assert_eq!(
        status.state,
        AudioPcmState::Suspended,
        "observations change nothing"
    );
    finish(session);
    assert_clean_process();
}

fn start_after_prepare(session: &AudioSession) {
    session_reply(
        session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    session_reply(session, AudioPcmWorkerRequest::Start);
}

#[test]
fn xrun_and_suspension_transfer_outcomes_return_the_original_buffers() {
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start(&session);
    pcm.force_xrun().unwrap();
    let samples = vec![9_i16; PERIOD * CHANNELS];
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = session_reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(samples.clone()),
    )
    else {
        panic!("transfer");
    };
    assert_eq!(
        (buffer, outcome.unwrap()),
        (samples.clone(), AudioPcmTransfer::Xrun)
    );
    session_reply(&session, AudioPcmWorkerRequest::Prepare);
    start_after_prepare(&session);
    pcm.suspend().unwrap();
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = session_reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(samples.clone()),
    )
    else {
        panic!("transfer");
    };
    assert_eq!(
        (buffer, outcome.unwrap()),
        (samples, AudioPcmTransfer::Suspended)
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn partial_float_and_planar_capture_reads_report_the_confirmed_prefix() {
    let card = card();
    let capture = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Capture);
    let bytes: Vec<u8> = (0..PERIOD * CHANNELS)
        .flat_map(|index| (SAMPLE * (index % 2) as f32).to_ne_bytes())
        .collect();
    for access in [
        AudioPcmAccess::RwInterleaved,
        AudioPcmAccess::RwNonInterleaved,
    ] {
        let session = pcm_session(
            &card,
            proposal_with(AudioPcmDirection::Capture, AudioPcmFormat::FloatLe, access),
        );
        session_reply(&session, AudioPcmWorkerRequest::Prepare);
        session_reply(&session, AudioPcmWorkerRequest::Start);
        capture.push_capture(&bytes);
        capture.advance(PERIOD as u64);
        let request = match access {
            AudioPcmAccess::RwInterleaved => {
                AudioPcmWorkerRequest::ReadFloat(vec![-1.0; BUFFER * CHANNELS])
            }
            _ => AudioPcmWorkerRequest::ReadFloatPlanar(vec![vec![-1.0; BUFFER]; CHANNELS]),
        };
        match session_reply(&session, request) {
            AudioPcmWorkerReply::FloatTransferred {
                direction,
                buffer,
                outcome,
            } => {
                assert_eq!(direction, AudioPcmDirection::Capture);
                assert_eq!(
                    outcome.unwrap(),
                    AudioPcmTransfer::Frames {
                        frames: PERIOD,
                        requested_frames: BUFFER
                    }
                );
                assert!(
                    buffer[..PERIOD * CHANNELS]
                        .chunks(CHANNELS)
                        .all(|frame| frame == [0.0, SAMPLE])
                );
                assert_eq!(buffer.len(), BUFFER * CHANNELS);
            }
            AudioPcmWorkerReply::FloatPlanarTransferred {
                planes, outcome, ..
            } => {
                assert_eq!(
                    outcome.unwrap(),
                    AudioPcmTransfer::Frames {
                        frames: PERIOD,
                        requested_frames: BUFFER
                    }
                );
                assert!(planes[0][..PERIOD].iter().all(|sample| *sample == 0.0));
                assert!(planes[1][..PERIOD].iter().all(|sample| *sample == SAMPLE));
                assert_eq!(
                    planes[1].len(),
                    BUFFER,
                    "the whole plane storage comes back"
                );
            }
            other => panic!("capture reply {other:?}"),
        }
        let (AudioPcmWorkerReply::FloatTransferred { outcome, .. }
        | AudioPcmWorkerReply::FloatPlanarTransferred { outcome, .. }) = session_reply(
            &session,
            match access {
                AudioPcmAccess::RwInterleaved => {
                    AudioPcmWorkerRequest::ReadFloat(vec![0.0; PERIOD * CHANNELS])
                }
                _ => AudioPcmWorkerRequest::ReadFloatPlanar(vec![vec![0.0; PERIOD]; CHANNELS]),
            },
        )
        else {
            panic!("capture reply");
        };
        assert_eq!(outcome.unwrap(), AudioPcmTransfer::WouldBlock);
        finish(session);
    }
    assert_clean_process();
}
