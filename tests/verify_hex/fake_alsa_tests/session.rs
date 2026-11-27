//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.session
//! Purpose: Prove AudioSession opening, paired controls, mixer writes and channel maps on the fake.
//! Created: 2026-11-25
//! Architecture: Sessions open through fake PCM factories (alone or paired with a ReadWrite
//! fake control node); mixer and channel-map work goes through the session's own worker or a
//! separate AudioDeviceWorker on the same fake card, and only the fake's state changes.

use crate::fake_alsa::call_names;
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::hex_fake_support::{
    BUFFER, CHMAP_FL, CHMAP_FR, MASTER_SWITCH, MASTER_VOLUME, PERIOD, RATE, STEREO, VOLUME_INITIAL,
    device_reply, endpoint, id_named, request, standard_card,
};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlOpenMode, AudioDeviceReply, AudioDeviceRequest,
    AudioDeviceWorker, AudioPcmDirection, AudioPcmFormat, AudioPcmState, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioSession, AudioSessionError, AudioSessionProposal, ChannelPosition,
    NativeMixerBinding, NativeMixerControlRole, NativeMixerGain, NativeMixerUpdate,
};

const NEW_LEVEL: i64 = 30;

fn proposal() -> AudioSessionProposal {
    AudioSessionProposal::new(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::Signed16Le),
    )
    .expect("valid proposal")
}

fn session_reply(session: &AudioSession, request: AudioPcmWorkerRequest) -> AudioPcmWorkerReply {
    block_on(session.pcm_operation(request)).expect("session PCM operation")
}

#[test]
fn pcm_only_session_opens_with_the_refinement_and_exact_configuration() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let session = block_on(proposal().open(pcm.factory())).expect("session opens on the fake");
    let configuration = session.configuration();
    assert_eq!(
        configuration.info().endpoint,
        endpoint(AudioPcmDirection::Playback)
    );
    assert_eq!(
        (
            configuration.accepted().buffer_frames,
            configuration.accepted().period_frames,
            configuration.accepted().rate
        ),
        (BUFFER, PERIOD, RATE)
    );
    assert_eq!(configuration.refinement().rate_numerator, RATE);
    assert_eq!(configuration.control_event_source(), None);
    assert_eq!(session.declared_positions(), STEREO);
    assert_eq!(
        call_names(&pcm.calls()),
        [
            "PVERSION",
            "INFO",
            "HW_REFINE",
            "HW_REFINE",
            "HW_PARAMS",
            "SW_PARAMS"
        ]
    );
    assert!(matches!(
        session_reply(&session, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let AudioPcmWorkerReply::StatusObserved(status) =
        session_reply(&session, AudioPcmWorkerRequest::Status)
    else {
        panic!("status reply");
    };
    assert_eq!(status.state, AudioPcmState::Prepared);
    let attach = block_on(session.attach_paired_mixer(card_info(&card), Vec::new(), true));
    assert!(
        matches!(attach, Err(AudioSessionError::InvalidMixerBinding)),
        "no paired control descriptor"
    );
    session.request_shutdown();
    let worker = session.into_pcm_worker().ok().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert!(!pcm.is_open());
    assert_clean_process();
}

fn card_info(card: &crate::fake_alsa::FakeCard) -> hex_toolkit::AudioDeviceCard {
    card.open_control(AudioControlOpenMode::ReadOnly)
        .expect("control")
        .card_info()
        .clone()
}

#[test]
fn paired_session_writes_the_master_volume_and_another_client_sees_it() {
    let card = standard_card();
    let session = block_on(proposal().open_with_controls(card.paired_factory(
        0,
        AudioPcmDirection::Playback,
        AudioControlOpenMode::ReadWrite,
    )))
    .expect("paired session");
    let source = session
        .configuration()
        .control_event_source()
        .expect("paired source");
    assert_eq!(source.card_index(), card.index());
    let AudioPcmWorkerReply::ControlCardInfo { card: info, .. } =
        session_reply(&session, AudioPcmWorkerRequest::ControlCardInfo)
    else {
        panic!("card reply");
    };
    let AudioPcmWorkerReply::Controls(Ok(ids)) =
        session_reply(&session, AudioPcmWorkerRequest::ListControls)
    else {
        panic!("controls reply");
    };
    let mut bindings = Vec::new();
    for (name, role) in [
        (MASTER_VOLUME, NativeMixerControlRole::Volume),
        (
            MASTER_SWITCH,
            NativeMixerControlRole::Mute { muted_value: false },
        ),
    ] {
        let AudioPcmWorkerReply::ControlInfo { outcome, .. } = session_reply(
            &session,
            AudioPcmWorkerRequest::ControlInfo(id_named(&ids, name)),
        ) else {
            panic!("info reply");
        };
        bindings.push(NativeMixerBinding::new(outcome.unwrap(), &STEREO, role).expect("binding"));
    }
    block_on(session.attach_paired_mixer(info, bindings, true)).expect("writable paired mixer");
    let observer = card.client().expect("foreign client");
    observer.subscribe(true).unwrap();
    let before = block_on(session.observe_mixer()).expect("mixer snapshot");
    assert_eq!(before.channels[0].volume.unwrap().raw_step, VOLUME_INITIAL);
    assert_eq!(before.channels[1].mute.unwrap().muted, false);
    let report = block_on(session.apply_mixer(vec![
        NativeMixerUpdate {
            position: ChannelPosition::FrontLeft,
            gain: Some(NativeMixerGain::RawStep(NEW_LEVEL)),
            muted: None,
        },
        NativeMixerUpdate {
            position: ChannelPosition::FrontRight,
            gain: None,
            muted: Some(true),
        },
    ]))
    .expect("mixer applied");
    assert!(
        report
            .confirmed
            .iter()
            .all(|commit| commit.matches_requested)
    );
    assert_eq!(card.values(MASTER_VOLUME), [NEW_LEVEL, VOLUME_INITIAL]);
    assert_eq!(card.values(MASTER_SWITCH), [1, 0]);
    let events = observer.events().unwrap();
    assert!(events.contains(&(
        crate::fake_alsa::abi::EVENT_MASK_VALUE,
        card.numid(MASTER_VOLUME)
    )));
    assert!(events.contains(&(
        crate::fake_alsa::abi::EVENT_MASK_VALUE,
        card.numid(MASTER_SWITCH)
    )));
    session.request_shutdown();
    drop(session);
    assert_clean_process();
}

#[test]
fn channel_map_follows_the_configured_pcm_and_accepts_a_prepared_write() {
    let card = standard_card();
    let session = block_on(proposal().open_with_controls(card.paired_factory(
        0,
        AudioPcmDirection::Playback,
        AudioControlOpenMode::ReadWrite,
    )))
    .expect("paired session");
    let reader = AudioDeviceWorker::new(card.control_factory(AudioControlOpenMode::ReadOnly))
        .expect("control worker");
    let AudioDeviceReply::Controls(ids) = device_reply(&reader, AudioDeviceRequest::ListControls)
    else {
        panic!("controls reply");
    };
    let map_id = id_named(&ids, "Playback Channel Map");
    let current =
        block_on(session.observe_channel_map(reader.clone(), map_id, 0)).expect("current map");
    let raw: Vec<u32> = current
        .positions()
        .iter()
        .map(|position| position.raw())
        .collect();
    assert_eq!(raw, [CHMAP_FL as u32, CHMAP_FR as u32]);
    let AudioPcmWorkerReply::Controls(Ok(paired_ids)) =
        session_reply(&session, AudioPcmWorkerRequest::ListControls)
    else {
        panic!("controls reply");
    };
    let paired_map = id_named(&paired_ids, "Playback Channel Map");
    let swapped = vec![
        AudioChannelMapPosition::from_raw(CHMAP_FR as u32),
        AudioChannelMapPosition::from_raw(CHMAP_FL as u32),
    ];
    let refused = session_reply(
        &session,
        AudioPcmWorkerRequest::SetChannelMap {
            id: paired_map,
            control_subdevice: 0,
            positions: swapped.clone(),
        },
    );
    let AudioPcmWorkerReply::ChannelMapWritten { outcome, .. } = refused else {
        panic!("map reply");
    };
    assert!(outcome.is_err(), "the library requires a Prepared PCM");
    assert!(matches!(
        session_reply(&session, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let AudioPcmWorkerReply::ChannelMapWritten { outcome, .. } = session_reply(
        &session,
        AudioPcmWorkerRequest::SetChannelMap {
            id: paired_map,
            control_subdevice: 0,
            positions: swapped.clone(),
        },
    ) else {
        panic!("map reply");
    };
    assert_eq!(
        outcome.expect("prepared map write").positions(),
        swapped.as_slice()
    );
    let reread = block_on(session.observe_channel_map(reader, map_id, 0)).expect("map after write");
    assert_eq!(reread.positions(), swapped.as_slice());
    session.request_shutdown();
    drop(session);
    assert_clean_process();
}
