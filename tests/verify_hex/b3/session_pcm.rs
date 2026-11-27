//! Module: hex_toolkit.tests.verify_hex.b3.session_pcm
//! Purpose: Prove AudioSession PCM forwarding on fake nodes: lifecycle commands in caller order,
//! owned sample transfers in every coded format, pure preflight and admission refusals that
//! return the request, cancellation before admission or behind a held request, and native
//! failures that keep their original typed errors.
//! Created: 2026-11-25
//! Architecture: Sessions open on fake device 0; the fake clock moves only through advance()
//! and a FakeGate holds one native call so a second request stays queued deterministically.

use crate::fake_alsa::abi::{PCM_PREPARE, PCM_STATUS, PCM_WRITEI};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_b3_support::{
    BUFFER, CHANNELS, EIO, PERIOD, SOURCE_DEVICE, card, finish, pcm_session, proposal,
    proposal_with, session_failure, session_reply,
};
use hex_toolkit::{
    AUDIO_PCM_PACKED24_SAMPLE_BYTES, AudioPcmAccess, AudioPcmDelayOutcome, AudioPcmDirection,
    AudioPcmDrainOutcome, AudioPcmError, AudioPcmFormat, AudioPcmPauseOutcome,
    AudioPcmPointerMoveKind, AudioPcmPointerQuery, AudioPcmRejection, AudioPcmResumeOutcome,
    AudioPcmSoftwareThresholds, AudioPcmState, AudioPcmThreshold, AudioPcmTransfer,
    AudioPcmWorkerError, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSessionPcmFailure,
};
use std::task::Poll;

const SAMPLE: i16 = 0x1234;
const REWIND: usize = 16;
const LAYOUT_CHANNEL: u32 = 1;
const S16_BITS: u32 = 16;

fn frames(reply: &AudioPcmWorkerReply) -> Option<usize> {
    let outcome = match reply {
        AudioPcmWorkerReply::IntegerTransferred { outcome, .. }
        | AudioPcmWorkerReply::Integer32Transferred { outcome, .. }
        | AudioPcmWorkerReply::Padded24Transferred { outcome, .. } => outcome,
        AudioPcmWorkerReply::Packed24Transferred { outcome, .. } => outcome,
        AudioPcmWorkerReply::FloatPlanarTransferred { outcome, .. } => outcome,
        AudioPcmWorkerReply::FloatTransferred { outcome, .. } => outcome,
        _ => return None,
    };
    match outcome {
        Ok(AudioPcmTransfer::Frames { frames, .. }) => Some(*frames),
        _ => None,
    }
}

fn state(session: &hex_toolkit::AudioSession) -> AudioPcmState {
    match session_reply(session, AudioPcmWorkerRequest::Status) {
        AudioPcmWorkerReply::StatusObserved(status) => status.state,
        other => panic!("status reply {other:?}"),
    }
}

#[test]
fn lifecycle_requests_forward_in_caller_order_without_implicit_prepare_or_start() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    pcm.clear_calls();
    let refused = session_failure(&session, R::Start);
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device {
            request: R::Start,
            ..
        })
    ));
    assert_eq!(state(&session), AudioPcmState::Setup, "no implicit prepare");
    assert!(matches!(
        session_reply(&session, R::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let fill = session_reply(&session, R::WriteInteger(vec![0; BUFFER * CHANNELS]));
    assert_eq!(frames(&fill), Some(BUFFER));
    assert_eq!(
        state(&session),
        AudioPcmState::Prepared,
        "no implicit start"
    );
    assert!(matches!(
        session_reply(&session, R::Start),
        AudioPcmWorkerReply::Started
    ));
    assert!(matches!(
        session_reply(&session, R::Delay),
        AudioPcmWorkerReply::DelayObserved(AudioPcmDelayOutcome::Frames(delay)) if delay == BUFFER as i64
    ));
    assert!(matches!(
        session_reply(&session, R::Pause(true)),
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Acknowledged)
    ));
    assert_eq!(state(&session), AudioPcmState::Paused);
    assert!(matches!(
        session_reply(&session, R::Pause(true)),
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::AlreadyInRequestedState)
    ));
    assert!(matches!(
        session_reply(&session, R::Pause(false)),
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Acknowledged)
    ));
    assert!(matches!(
        session_reply(&session, R::Drain),
        AudioPcmWorkerReply::DrainObserved(AudioPcmDrainOutcome::Pending)
    ));
    pcm.advance(BUFFER as u64);
    assert!(matches!(
        session_reply(&session, R::Drain),
        AudioPcmWorkerReply::DrainObserved(AudioPcmDrainOutcome::Complete)
    ));
    assert!(matches!(
        session_reply(&session, R::Resume),
        AudioPcmWorkerReply::ResumeObserved(AudioPcmResumeOutcome::NotSuspended)
    ));
    assert!(matches!(
        session_reply(&session, R::DropStream),
        AudioPcmWorkerReply::StreamDropped
    ));
    let names = call_names(&pcm.calls());
    let commands: Vec<&str> = names
        .into_iter()
        .filter(|name| matches!(*name, "PREPARE" | "START" | "PAUSE" | "DRAIN" | "DROP"))
        .collect();
    assert_eq!(
        commands,
        [
            "START", "PREPARE", "START", "PAUSE", "PAUSE", "DRAIN", "DROP"
        ],
        "a repeated pause and a finished drain are answered from the status preflight"
    );
    finish(session);
    assert!(!pcm.is_open());
    assert_clean_process();
}

#[test]
fn owned_sample_requests_return_their_buffers_with_native_partial_results() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    session_reply(&session, R::Prepare);
    let samples = vec![SAMPLE; BUFFER * CHANNELS];
    let AudioPcmWorkerReply::IntegerTransferred {
        direction,
        buffer,
        outcome,
    } = session_reply(&session, R::WriteInteger(samples.clone()))
    else {
        panic!("integer transfer");
    };
    assert_eq!(direction, AudioPcmDirection::Playback);
    assert_eq!(buffer, samples, "the original storage comes back");
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: BUFFER,
            requested_frames: BUFFER
        }
    );
    session_reply(&session, R::Start);
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } =
        session_reply(&session, R::WriteInteger(samples.clone()))
    else {
        panic!("integer transfer");
    };
    assert_eq!(outcome.unwrap(), AudioPcmTransfer::WouldBlock);
    pcm.advance(PERIOD as u64);
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = session_reply(&session, R::WriteInteger(samples.clone()))
    else {
        panic!("integer transfer");
    };
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: PERIOD,
            requested_frames: BUFFER
        },
        "a partial transfer is reported, not retried"
    );
    assert_eq!(buffer.len(), samples.len());
    finish(session);

    let capture = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Capture);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    session_reply(&session, R::Prepare);
    session_reply(&session, R::Start);
    let pattern: Vec<i16> = (0..(PERIOD * CHANNELS) as i16).collect();
    capture.push_capture(
        &pattern
            .iter()
            .flat_map(|sample| sample.to_ne_bytes())
            .collect::<Vec<u8>>(),
    );
    capture.advance(PERIOD as u64);
    let AudioPcmWorkerReply::IntegerTransferred {
        direction,
        buffer,
        outcome,
    } = session_reply(&session, R::ReadInteger(vec![-1; BUFFER * CHANNELS]))
    else {
        panic!("capture transfer");
    };
    assert_eq!(direction, AudioPcmDirection::Capture);
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: PERIOD,
            requested_frames: BUFFER
        }
    );
    assert_eq!(&buffer[..PERIOD * CHANNELS], pattern.as_slice());
    finish(session);
    assert_clean_process();
}

#[test]
fn raw_integer_and_planar_requests_reach_the_node_as_literal_native_words() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let words: Vec<i32> = (0..(PERIOD * CHANNELS) as i32)
        .map(|index| index * 0x0101_0101 - 0x4000_0000)
        .collect();
    let cases: [(
        AudioPcmFormat,
        AudioPcmAccess,
        AudioPcmWorkerRequest,
        Vec<u8>,
    ); 4] = [
        (
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwInterleaved,
            R::WriteInteger32(words.clone()),
            words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        ),
        (
            AudioPcmFormat::Signed24Le,
            AudioPcmAccess::RwInterleaved,
            R::WritePadded24(words.iter().map(|word| word >> 8).collect()),
            words
                .iter()
                .flat_map(|word| (word >> 8).to_le_bytes())
                .collect(),
        ),
        (
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmAccess::RwInterleaved,
            R::WritePacked24(
                words
                    .iter()
                    .map(|word| {
                        let bytes = word.to_le_bytes();
                        [bytes[0], bytes[1], bytes[2]]
                    })
                    .collect(),
            ),
            words
                .iter()
                .flat_map(|word| word.to_le_bytes()[..AUDIO_PCM_PACKED24_SAMPLE_BYTES].to_vec())
                .collect(),
        ),
        (
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwNonInterleaved,
            R::WriteInteger32Planar(vec![
                words.iter().step_by(CHANNELS).copied().collect(),
                words.iter().skip(1).step_by(CHANNELS).copied().collect(),
            ]),
            words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        ),
    ];
    for (format, access, request, expected) in cases {
        let session = pcm_session(
            &card,
            proposal_with(AudioPcmDirection::Playback, format, access),
        );
        let start = pcm.written().len();
        pcm.clear_calls();
        session_reply(&session, R::Prepare);
        let reply = session_reply(&session, request);
        let accepted = match &reply {
            AudioPcmWorkerReply::Integer32Transferred { outcome, .. }
            | AudioPcmWorkerReply::Padded24Transferred { outcome, .. }
            | AudioPcmWorkerReply::Integer32PlanarTransferred { outcome, .. } => outcome,
            AudioPcmWorkerReply::Packed24Transferred { outcome, .. } => outcome,
            other => panic!("{format:?} transfer reply {other:?}"),
        };
        assert_eq!(
            accepted.as_ref().unwrap(),
            &AudioPcmTransfer::Frames {
                frames: PERIOD,
                requested_frames: PERIOD
            }
        );
        assert_eq!(pcm.written()[start..], expected, "{format:?} {access:?}");
        let wrong = session_failure(&session, R::WriteInteger(vec![0; PERIOD * CHANNELS]));
        assert!(
            matches!(
                wrong,
                AudioSessionPcmFailure::Preflight {
                    reason: AudioPcmRejection::WrongFormat | AudioPcmRejection::WrongAccess,
                    ..
                }
            ),
            "{wrong:?}"
        );
        let names = call_names(&pcm.calls());
        let writes = names
            .iter()
            .filter(|name| matches!(**name, "WRITEI" | "WRITEN"))
            .count();
        assert_eq!(writes, 1, "the refused request never reached the node");
        finish(session);
    }
    assert_clean_process();
}

#[test]
fn preflight_and_admission_refusals_return_the_exact_request_without_dispatch() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    session_reply(&session, R::Prepare);
    pcm.clear_calls();
    let floats = vec![0.25_f32; PERIOD * CHANNELS];
    let failure = session_failure(&session, R::WriteFloat(floats.clone()));
    assert!(matches!(
        &failure,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::WrongFormat,
            ..
        }
    ));
    assert!(matches!(failure.into_request(), Some(R::WriteFloat(samples)) if samples == floats));
    let odd = vec![SAMPLE; PERIOD * CHANNELS + 1];
    let failure = session_failure(&session, R::WriteInteger(odd.clone()));
    assert!(matches!(
        &failure,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidBuffer,
            ..
        }
    ));
    assert!(matches!(failure.into_request(), Some(R::WriteInteger(samples)) if samples == odd));
    let capture = vec![0_i16; PERIOD * CHANNELS];
    assert!(matches!(
        session_failure(&session, R::ReadInteger(capture)),
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::WrongDirection,
            ..
        }
    ));
    assert!(matches!(
        session_failure(&session, R::ListControls),
        AudioSessionPcmFailure::Preflight {
            request: R::ListControls,
            reason: AudioPcmRejection::ControlsUnavailable
        }
    ));
    assert!(pcm.calls().is_empty(), "no refusal reached the node");

    let clone = session.clone();
    session.request_shutdown();
    let samples = vec![SAMPLE; PERIOD * CHANNELS];
    let failure = session_failure(&clone, R::WriteInteger(samples.clone()));
    let AudioSessionPcmFailure::Submission(rejected) = failure else {
        panic!("closed admission");
    };
    assert!(matches!(rejected.reason(), AudioPcmRejection::Closed));
    assert!(matches!(rejected.into_parts().0, R::WriteInteger(returned) if returned == samples));
    assert!(pcm.calls().is_empty());
    drop(clone);
    let worker = session
        .into_pcm_worker()
        .expect("sole owner after the clone dropped");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}

#[test]
fn cancellation_before_poll_or_behind_a_held_request_returns_the_original_request() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    session_reply(&session, R::Prepare);
    pcm.clear_calls();
    let samples = vec![SAMPLE; PERIOD * CHANNELS];
    let mut unpolled = session.pcm_operation(R::WriteInteger(samples.clone()));
    assert!(unpolled.cancel());
    assert!(
        !unpolled.cancel(),
        "a cancelled future has nothing more to cancel"
    );
    let Poll::Ready(Err(AudioSessionPcmFailure::CancelledBeforeAdmission { request })) =
        poll_once(&mut unpolled)
    else {
        panic!("cancelled before admission");
    };
    assert!(matches!(request, R::WriteInteger(returned) if returned == samples));
    assert!(matches!(
        poll_once(&mut unpolled),
        Poll::Ready(Err(AudioSessionPcmFailure::AlreadyTaken))
    ));
    assert!(matches!(
        AudioSessionPcmFailure::AlreadyTaken.into_request(),
        None
    ));

    let gate = pcm.gate(PCM_STATUS, 0);
    let mut held = session.pcm_operation(R::Status);
    assert!(poll_once(&mut held).is_pending());
    assert!(gate.wait_held(), "the status ioctl is parked in the fake");
    let mut queued = session.pcm_operation(R::WriteInteger(samples.clone()));
    assert!(poll_once(&mut queued).is_pending());
    assert_eq!(session.worker_status().queued, 1);
    assert!(queued.cancel(), "a queued request can still be removed");
    let failure = block_on(&mut queued).expect_err("cancelled while queued");
    assert!(matches!(
        &failure,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Cancelled { .. })
    ));
    assert!(
        matches!(failure.into_request(), Some(R::WriteInteger(returned)) if returned == samples)
    );
    assert!(!held.cancel(), "running native work cannot be cancelled");
    gate.release();
    assert!(matches!(
        block_on(&mut held),
        Ok(AudioPcmWorkerReply::StatusObserved(_))
    ));
    assert!(!held.cancel(), "completed work cannot be cancelled");
    assert!(eventually(|| session.worker_status().outstanding == 0));
    assert!(
        !call_names(&pcm.calls()).contains(&"WRITEI"),
        "the cancelled write never dispatched"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn native_failures_and_partial_effects_keep_their_original_typed_errors() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    pcm.inject(PCM_PREPARE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let failure = session_failure(&session, R::Prepare);
    let AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device { request, source }) = failure
    else {
        panic!("worker device failure");
    };
    assert!(matches!(request, R::Prepare));
    assert!(matches!(
        &source,
        AudioPcmError::CommandIndeterminate { source, .. } | AudioPcmError::Io { source, .. }
            if source.raw_os_error() == Some(EIO)
    ));
    assert_eq!(
        state(&session),
        AudioPcmState::Prepared,
        "the dispatched prepare took effect and is not rolled back"
    );
    pcm.inject(
        PCM_WRITEI,
        FakeFault::ShortTransfer(PERIOD),
        FakeRepeat::Once,
    );
    let reply = session_reply(&session, R::WriteInteger(vec![SAMPLE; BUFFER * CHANNELS]));
    assert_eq!(frames(&reply), Some(PERIOD));
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EIO), FakeRepeat::Once);
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = session_reply(&session, R::WriteInteger(vec![SAMPLE; PERIOD * CHANNELS]))
    else {
        panic!("transfer reply");
    };
    assert_eq!(buffer, vec![SAMPLE; PERIOD * CHANNELS]);
    assert!(matches!(
        outcome,
        Err(AudioPcmError::TransferIndeterminate { ref source } | AudioPcmError::Io { ref source, .. })
            if source.raw_os_error() == Some(EIO)
    ));
    assert_eq!(
        pcm.written().len(),
        PERIOD * CHANNELS * std::mem::size_of::<i16>(),
        "only the short prefix reached the ring"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn reset_pointer_threshold_query_and_layout_requests_forward_through_the_session() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    session_reply(&session, R::Prepare);
    session_reply(&session, R::WriteInteger(vec![0; BUFFER * CHANNELS]));
    session_reply(&session, R::Start);
    pcm.advance(PERIOD as u64);
    assert!(matches!(
        session_reply(
            &session,
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::RewindPlayback,
                frames: REWIND
            }
        ),
        AudioPcmWorkerReply::PointerMoved(REWIND)
    ));
    let AudioPcmWorkerReply::PointersObserved(cached) =
        session_reply(&session, R::QueryPointers(AudioPcmPointerQuery::Cached))
    else {
        panic!("pointer snapshot");
    };
    assert_eq!(cached.application_pointer_frames, (BUFFER - REWIND) as u64);
    let AudioPcmWorkerReply::PointersObserved(fresh) = session_reply(
        &session,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    ) else {
        panic!("pointer snapshot");
    };
    assert_eq!(fresh.hardware_pointer_frames, PERIOD as u64);
    let thresholds = AudioPcmSoftwareThresholds {
        avail_min_frames: PERIOD / 2,
        start_threshold: AudioPcmThreshold::Frames(BUFFER),
        stop_threshold: AudioPcmThreshold::Frames(BUFFER),
    };
    assert!(matches!(
        session_reply(&session, R::SetSoftwareThresholds(thresholds)),
        AudioPcmWorkerReply::SoftwareUpdated
    ));
    let AudioPcmWorkerReply::Info {
        software_parameters,
        config,
        ..
    } = session_reply(&session, R::Info)
    else {
        panic!("info reply");
    };
    assert_eq!(
        software_parameters.unwrap().avail_min_frames,
        (PERIOD / 2) as u64
    );
    assert_eq!(
        session.configuration().accepted(),
        &config,
        "the session's opening evidence is unchanged"
    );
    let AudioPcmWorkerReply::ChannelLayoutObserved(layout) =
        session_reply(&session, R::ChannelLayout(LAYOUT_CHANNEL))
    else {
        panic!("layout reply");
    };
    assert_eq!(
        (layout.channel, layout.first_sample_bits),
        (LAYOUT_CHANNEL, S16_BITS)
    );
    assert!(matches!(
        session_reply(&session, R::ResetPosition),
        AudioPcmWorkerReply::PositionReset
    ));
    for (request, expected) in [
        (
            R::SetSoftwareThresholds(AudioPcmSoftwareThresholds {
                avail_min_frames: 0,
                ..thresholds
            }),
            AudioPcmRejection::InvalidSoftwareThresholds,
        ),
        (
            R::ChannelLayout(CHANNELS as u32),
            AudioPcmRejection::InvalidChannel,
        ),
        (
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::SkipCapture,
                frames: REWIND,
            },
            AudioPcmRejection::WrongDirection,
        ),
        (
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::RewindPlayback,
                frames: 0,
            },
            AudioPcmRejection::InvalidBuffer,
        ),
    ] {
        let failure = session_failure(&session, request);
        let AudioSessionPcmFailure::Preflight { reason, .. } = failure else {
            panic!("preflight refusal");
        };
        assert_eq!(
            std::mem::discriminant(&reason),
            std::mem::discriminant(&expected)
        );
    }
    finish(session);
    assert_clean_process();
}
