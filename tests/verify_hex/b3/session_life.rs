//! Module: hex_toolkit.tests.verify_hex.b3.session_life
//! Purpose: Prove AudioSession ownership on fake nodes: clones share one worker and bound
//! attachments, a sole-owner handoff ends session coordination and leaves a caller-owned worker,
//! shutdown cancels queued work while dispatched calls finish, unpolled control futures do
//! nothing, every paired descriptor is a fresh owner, and removal keeps typed outcomes.
//! Created: 2026-11-25
//! Architecture: PCM-only and paired sessions on fake device 0; a FakeGate parks one STATUS so a
//! request stays queued behind it; card drivers model hot-unplug.

use crate::fake_alsa::abi::{ENODEV, PCM_STATUS};
use crate::fake_alsa::call_names;
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::hex_a3_support::poll_once;
use crate::hex_b3_support::{
    BUFFER, CHANNELS, MASTER_SWITCH, MASTER_VOLUME, PERIOD, SOURCE_DEVICE, card, finish,
    paired_card, paired_ids, paired_info, paired_session, pcm_session, proposal, session_failure,
    session_reply, switch_binding, volume_binding,
};
use hex_toolkit::{
    AudioPcmDirection, AudioPcmError, AudioPcmRejection, AudioPcmState, AudioPcmWorkerError,
    AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioPcmWorkerState, AudioSessionError,
    AudioSessionPcmFailure,
};

#[test]
fn clones_share_one_coordinator_and_only_a_sole_owner_hands_its_worker_over() {
    let card = card();
    let session = paired_session(&card);
    let clone = session.clone();
    assert!(clone.is_same_session(&session));
    assert!(format!("{session:?}").starts_with("AudioSession"));
    let other = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    assert!(!other.is_same_session(&session));
    let bindings = vec![
        volume_binding(paired_info(&session, MASTER_VOLUME)),
        switch_binding(paired_info(&session, MASTER_SWITCH)),
    ];
    block_on(clone.attach_paired_mixer(paired_card(&session), bindings, false)).unwrap();
    assert!(session.mixer_bound(), "clones share the bound mixer");
    let status = session.worker_status();
    assert_eq!(status.state, AudioPcmWorkerState::Ready);
    assert_eq!(status.outstanding, 0);
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let calls = pcm.calls().len();
    let pending = clone.pcm_operation(AudioPcmWorkerRequest::Status);
    let Err(session) = session.into_pcm_worker() else {
        panic!("a clone is still alive");
    };
    drop(clone);
    let Err(session) = session.into_pcm_worker() else {
        panic!("an unpolled future still shares the session");
    };
    drop(pending);
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(
        pcm.calls().len(),
        calls,
        "neither refusal nor handoff sends anything"
    );
    let AudioPcmWorkerReply::StatusObserved(state) =
        block_on(worker.submit(AudioPcmWorkerRequest::Status).unwrap()).unwrap()
    else {
        panic!("status");
    };
    assert_eq!(state.state, AudioPcmState::Setup);
    assert!(
        matches!(
            block_on(worker.submit(AudioPcmWorkerRequest::ListControls).unwrap()).unwrap(),
            AudioPcmWorkerReply::Controls(Ok(_))
        ),
        "the caller now owns the paired descriptor too"
    );
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert!(!pcm.is_open());
    assert_eq!(card.clients(), 0);
    finish(other);
    assert_clean_process();
}

#[test]
fn shutdown_cancels_queued_requests_while_the_dispatched_call_finishes() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut running = session.pcm_operation(R::Status);
    assert!(poll_once(&mut running).is_pending());
    assert!(gate.wait_held());
    let samples = vec![1_i16; PERIOD * CHANNELS];
    let mut queued = session.pcm_operation(R::WriteInteger(samples.clone()));
    assert!(poll_once(&mut queued).is_pending());
    session.request_shutdown();
    let failure = block_on(&mut queued).expect_err("shutdown cancels queued work");
    assert!(matches!(
        &failure,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Cancelled { .. })
    ));
    assert!(
        matches!(failure.into_request(), Some(R::WriteInteger(returned)) if returned == samples)
    );
    assert!(matches!(
        session_failure(&session, R::Prepare),
        AudioSessionPcmFailure::Submission(rejected) if matches!(rejected.reason(), AudioPcmRejection::Closed)
    ));
    gate.release();
    assert!(matches!(
        block_on(&mut running),
        Ok(AudioPcmWorkerReply::StatusObserved(_))
    ));
    drop(running);
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert!(!call_names(&pcm.calls()).contains(&"WRITEI"));
    assert!(!pcm.is_open());
    assert_clean_process();
}

#[test]
fn unpolled_control_futures_have_no_effect_and_paired_owners_are_never_reused() {
    let card = card();
    let session = paired_session(&card);
    let source = session.configuration().control_event_source().unwrap();
    let ids = paired_ids(&session);
    let bindings = vec![volume_binding(paired_info(&session, MASTER_VOLUME))];
    let identity = paired_card(&session);
    card.clear_calls();
    drop(session.attach_paired_mixer(identity.clone(), bindings.clone(), true));
    drop(session.observe_routes());
    drop(session.select_route(hex_toolkit::SoundMode::Stereo));
    drop(session.pcm_operation(AudioPcmWorkerRequest::ReadControl(ids[0])));
    drop(session.recover_pcm(Default::default()));
    assert!(card.calls().is_empty(), "lazy futures dispatch nothing");
    assert!(!session.mixer_bound());
    let mut attach = session.attach_paired_mixer(identity, bindings, true);
    block_on(&mut attach).unwrap();
    assert!(matches!(
        poll_once(&mut attach),
        std::task::Poll::Ready(Err(AudioSessionError::AlreadyTaken))
    ));
    finish(session);
    assert_eq!(card.clients(), 0);
    let reopened = paired_session(&card);
    let fresh = reopened.configuration().control_event_source().unwrap();
    assert_eq!(fresh.card_index(), source.card_index());
    assert!(
        !fresh.same_owner(source),
        "a new descriptor is a new local owner"
    );
    assert!(
        !fresh.owns(&ids[0]),
        "identities of the closed descriptor stay foreign"
    );
    let AudioPcmWorkerReply::ControlInfo { outcome, .. } =
        session_reply(&reopened, AudioPcmWorkerRequest::ControlInfo(ids[0]))
    else {
        panic!("info reply");
    };
    assert!(matches!(
        outcome,
        Err(hex_toolkit::AudioDeviceError::ForeignControl)
    ));
    finish(reopened);
    assert_clean_process();
}

#[test]
fn hot_unplug_keeps_typed_native_errors_until_the_session_is_shut_down() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    session_reply(&session, R::Prepare);
    session_reply(&session, R::WriteInteger(vec![0; BUFFER * CHANNELS]));
    session_reply(&session, R::Start);
    card.disconnect();
    let failure = session_failure(&session, R::Status);
    let AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device { request, source }) = failure
    else {
        panic!("status after removal");
    };
    assert!(matches!(request, R::Status));
    assert!(matches!(
        source,
        AudioPcmError::Io { source, .. } if source.raw_os_error() == Some(ENODEV)
    ));
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = session_reply(&session, R::WriteInteger(vec![3; PERIOD * CHANNELS]))
    else {
        panic!("transfer reply");
    };
    assert_eq!(buffer, vec![3; PERIOD * CHANNELS]);
    assert_eq!(
        outcome.unwrap(),
        hex_toolkit::AudioPcmTransfer::Disconnected,
        "an ENODEV transfer is classified, not an I/O error"
    );
    let AudioPcmWorkerReply::ControlRead { outcome, .. } =
        session_reply(&session, R::ReadControl(ids[0]))
    else {
        panic!("control reply");
    };
    assert!(outcome.is_err());
    assert!(matches!(
        block_on(session.recover_pcm(Default::default())),
        Err(AudioSessionPcmFailure::Worker(
            AudioPcmWorkerError::Device { .. }
        ))
    ));
    finish(session);
    assert!(eventually(|| !pcm.is_open() && card.clients() == 0));
    assert_clean_process();
}
