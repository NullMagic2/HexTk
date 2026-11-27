//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.mixer
//! Purpose: Prove NativeMixer and NativeRoutes read, write and react to events on a fake card.
//! Created: 2026-11-25
//! Architecture: Standalone attachments run on an AudioDeviceWorker over a ReadWrite fake
//! control node; paired routes run on a paired AudioPcmWorker. Foreign FakeControlClient writes
//! stand in for another process; every write lands only in the fake's element table.

use crate::fake_alsa::abi::{
    EVENT_MASK_INFO, EVENT_MASK_VALUE, TLV_CONTAINER, TLV_DB_LINEAR, TLV_DB_RANGE,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeElement, FakeTlv};
use crate::hex_fake_support::{
    DB_MIN, DB_STEP, MASTER_SWITCH, MASTER_VOLUME, SPEAKER_ITEMS, SPEAKER_MODE, STEREO,
    VOLUME_INITIAL, VOLUME_MAX, device_reply, endpoint, id_named, pcm_reply, request,
    standard_card,
};
use hex_toolkit::{
    AudioControlDbFormat, AudioControlDbGain, AudioControlDbRounding, AudioControlEvent,
    AudioControlEventRead, AudioControlId, AudioControlOpenMode, AudioDeviceCard, AudioDeviceError,
    AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker, AudioPcmDirection, AudioPcmFormat,
    AudioPcmWorker, AudioPcmWorkerReply, AudioPcmWorkerRequest, ChannelPosition, NativeMixer,
    NativeMixerBinding, NativeMixerControlRole, NativeMixerGain, NativeMixerUpdate,
    NativeRouteBinding, NativeRouteChoice, NativeRoutes, SoundMode,
};

const LEFT_LEVEL: i64 = 40;
const FOREIGN_LEVEL: i64 = 12;
const TARGET_DB: i64 = -1_000;
const MINMAX_VOLUME: &str = "Mic Boost Volume";
const RANGE_VOLUME: &str = "Line Ranged Volume";
const LINEAR_VOLUME: &str = "Line Linear Volume";
const CONTAINER_VOLUME: &str = "Line Container Volume";
const BOOST_MAX: i64 = 3;
const BOOST_MIN_DB: i32 = -1_200;
const BOOST_MAX_DB: i32 = 3_000;
const EVENT_LIMIT: usize = 8;

fn control_worker(card: &FakeCard) -> AudioDeviceWorker {
    AudioDeviceWorker::new(card.control_factory(AudioControlOpenMode::ReadWrite))
        .expect("control worker")
}

fn identity(worker: &AudioDeviceWorker) -> (AudioDeviceCard, Vec<AudioControlId>) {
    let AudioDeviceReply::CardInfo { card, .. } =
        device_reply(worker, AudioDeviceRequest::CardInfo)
    else {
        panic!("card reply");
    };
    let AudioDeviceReply::Controls(ids) = device_reply(worker, AudioDeviceRequest::ListControls)
    else {
        panic!("controls reply");
    };
    (card, ids)
}

fn info(worker: &AudioDeviceWorker, id: AudioControlId) -> hex_toolkit::AudioControlInfo {
    let AudioDeviceReply::ControlInfo(info) =
        device_reply(worker, AudioDeviceRequest::ControlInfo(id))
    else {
        panic!("info reply");
    };
    info
}

fn mixer(worker: &AudioDeviceWorker) -> NativeMixer {
    let (card, ids) = identity(worker);
    let volume = NativeMixerBinding::new(
        info(worker, id_named(&ids, MASTER_VOLUME)),
        &STEREO,
        NativeMixerControlRole::Volume,
    )
    .unwrap();
    let mute = NativeMixerBinding::new(
        info(worker, id_named(&ids, MASTER_SWITCH)),
        &STEREO,
        NativeMixerControlRole::Mute { muted_value: false },
    )
    .unwrap();
    block_on(NativeMixer::attach(
        worker.clone(),
        card,
        vec![volume, mute],
    ))
    .expect("standalone mixer")
}

#[test]
fn standalone_mixer_writes_only_the_fake_and_foreign_writes_reach_subscribers() {
    let card = standard_card();
    let worker = control_worker(&card);
    let mixer = mixer(&worker);
    assert!(!mixer.is_read_only());
    let observer = card.client().unwrap();
    observer.subscribe(true).unwrap();
    let snapshot = block_on(mixer.read()).unwrap();
    assert_eq!(
        snapshot
            .channels
            .iter()
            .map(|state| state.volume.unwrap().raw_step)
            .collect::<Vec<_>>(),
        [VOLUME_INITIAL; 2]
    );
    let report = block_on(mixer.apply(vec![
        NativeMixerUpdate {
            position: ChannelPosition::FrontLeft,
            gain: Some(NativeMixerGain::RawStep(LEFT_LEVEL)),
            muted: Some(true),
        },
        NativeMixerUpdate {
            position: ChannelPosition::FrontRight,
            gain: None,
            muted: Some(true),
        },
    ]))
    .expect("applied");
    assert_eq!(report.confirmed.len(), 2);
    assert_eq!(card.values(MASTER_VOLUME), [LEFT_LEVEL, VOLUME_INITIAL]);
    assert_eq!(card.values(MASTER_SWITCH), [0, 0]);
    let seen = observer.events().unwrap();
    assert_eq!(
        seen.len(),
        2,
        "one coalesced VALUE event per written element: {seen:?}"
    );
    assert!(seen.iter().all(|(mask, _)| *mask == EVENT_MASK_VALUE));

    let AudioDeviceReply::EventsSubscribed(true) =
        device_reply(&worker, AudioDeviceRequest::SubscribeEvents(true))
    else {
        panic!("subscription reply");
    };
    observer
        .write(MASTER_VOLUME, &[FOREIGN_LEVEL, FOREIGN_LEVEL])
        .expect("foreign write");
    let AudioDeviceReply::Events(AudioControlEventRead::Events(events)) = device_reply(
        &worker,
        AudioDeviceRequest::ReadEvents { limit: EVENT_LIMIT },
    ) else {
        panic!("events reply");
    };
    let [AudioControlEvent::Element { id, changes }] = events.as_slice() else {
        panic!("one event: {events:?}");
    };
    assert_eq!(
        (id.numid(), changes.value, changes.info),
        (card.numid(MASTER_VOLUME), true, false)
    );
    let after = block_on(mixer.read()).unwrap();
    assert_eq!(after.channels[0].volume.unwrap().raw_step, FOREIGN_LEVEL);
    observer
        .write(MASTER_VOLUME, &[FOREIGN_LEVEL, FOREIGN_LEVEL])
        .expect("unchanged write");
    assert!(
        matches!(
            device_reply(
                &worker,
                AudioDeviceRequest::ReadEvents { limit: EVENT_LIMIT }
            ),
            AudioDeviceReply::Events(AudioControlEventRead::WouldBlock)
        ),
        "an unchanged value notifies nobody"
    );
    assert_clean_process();
}

#[test]
fn db_metadata_maps_gains_and_unsupported_tlv_kinds_stay_typed() {
    let card = FakeCard::new(crate::hex_fake_support::CARD)
        .with_mixer(
            "Master",
            crate::fake_alsa::FakeVolume {
                channels: 2,
                minimum: 0,
                maximum: VOLUME_MAX,
                step: 1,
                initial: VOLUME_INITIAL,
                tlv: Some(FakeTlv::db_scale(DB_MIN, DB_STEP, true)),
            },
        )
        .with_element(
            FakeElement::integer(MINMAX_VOLUME, 1, 0, BOOST_MAX, 1).tlv(FakeTlv::db_minmax(
                BOOST_MIN_DB,
                BOOST_MAX_DB,
                true,
            )),
        )
        .with_element(FakeElement::integer(RANGE_VOLUME, 1, 0, BOOST_MAX, 1).tlv(
            FakeTlv::db_range(&[(
                0,
                BOOST_MAX as u32,
                FakeTlv::db_scale(BOOST_MIN_DB, DB_STEP, false),
            )]),
        ))
        .with_element(
            FakeElement::integer(LINEAR_VOLUME, 1, 0, BOOST_MAX, 1)
                .tlv(FakeTlv::db_linear(BOOST_MIN_DB, 0)),
        )
        .with_element(
            FakeElement::integer(CONTAINER_VOLUME, 1, 0, BOOST_MAX, 1).tlv(FakeTlv::container(&[
                FakeTlv::db_scale(DB_MIN, DB_STEP, false),
            ])),
        )
        .build();
    let worker = control_worker(&card);
    let mixer = mixer(&worker);
    let metadata = block_on(mixer.read_db_metadata(ChannelPosition::FrontLeft)).expect("dB scale");
    assert_eq!(metadata.format(), AudioControlDbFormat::Scale);
    assert!(metadata.has_mute());
    assert_eq!(metadata.gain_at(0).unwrap(), AudioControlDbGain::Mute);
    assert_eq!(
        metadata.gain_at(VOLUME_MAX).unwrap(),
        AudioControlDbGain::HundredthsDb(i64::from(DB_MIN) + VOLUME_MAX * i64::from(DB_STEP))
    );
    let raw = metadata
        .raw_for_gain(
            AudioControlDbGain::HundredthsDb(TARGET_DB),
            AudioControlDbRounding::Nearest,
        )
        .unwrap();
    block_on(mixer.apply(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::Decibels {
            gain: AudioControlDbGain::HundredthsDb(TARGET_DB),
            rounding: AudioControlDbRounding::Nearest,
        }),
        muted: None,
    }]))
    .expect("dB write");
    assert_eq!(card.values(MASTER_VOLUME)[0], raw);
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let ids = device.list_controls().unwrap();
    let boost = device
        .read_control_tlv(&id_named(&ids, MINMAX_VOLUME))
        .unwrap()
        .parse_db_metadata()
        .unwrap();
    assert_eq!(boost.format(), AudioControlDbFormat::MinMaxMute);
    assert_eq!(
        boost.gain_at(BOOST_MAX).unwrap(),
        AudioControlDbGain::HundredthsDb(i64::from(BOOST_MAX_DB))
    );
    for (name, kind) in [
        (RANGE_VOLUME, TLV_DB_RANGE),
        (LINEAR_VOLUME, TLV_DB_LINEAR),
        (CONTAINER_VOLUME, TLV_CONTAINER),
    ] {
        let tlv = device
            .read_control_tlv(&id_named(&ids, name))
            .expect("raw TLV words");
        assert_eq!(tlv.words()[0], kind);
        assert!(
            matches!(tlv.parse_db_metadata(), Err(AudioDeviceError::UnsupportedTlv { kind: found }) if found == kind)
        );
    }
    assert_clean_process();
}

fn route_binding(route_info: hex_toolkit::AudioControlInfo) -> NativeRouteBinding {
    let choices = vec![
        NativeRouteChoice {
            mode: SoundMode::Stereo,
            item_index: 0,
        },
        NativeRouteChoice {
            mode: SoundMode::Surround51,
            item_index: 1,
        },
        NativeRouteChoice {
            mode: SoundMode::Surround71,
            item_index: 2,
        },
    ];
    NativeRouteBinding::new(route_info, 0, choices).expect("route recipe")
}

#[test]
fn routes_select_enum_items_and_paired_events_taint_the_baseline() {
    let card = standard_card();
    let worker = control_worker(&card);
    let (card_info, ids) = identity(&worker);
    let routes = block_on(NativeRoutes::attach(
        worker.clone(),
        card_info.clone(),
        route_binding(info(&worker, id_named(&ids, SPEAKER_MODE))),
    ))
    .unwrap();
    let selection = block_on(routes.select(SoundMode::Surround51)).expect("selection");
    assert!(selection.wrote_control && selection.matches_requested);
    assert_eq!(
        (selection.observation.item_index, selection.observation.mode),
        (1, Some(SoundMode::Surround51))
    );
    assert_eq!(card.values(SPEAKER_MODE), [1]);
    let again = block_on(routes.select(SoundMode::Surround51)).unwrap();
    assert!(!again.wrote_control, "an observed no-op skips the write");
    let label = block_on(routes.enumerated_item(2)).unwrap();
    assert_eq!(label.name(), SPEAKER_ITEMS[2]);
    card.set_values(SPEAKER_MODE, &[2]);
    assert_eq!(
        block_on(routes.read()).unwrap().mode,
        Some(SoundMode::Surround71)
    );

    let paired = AudioPcmWorker::new_with_controls(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::Signed16Le),
        card.paired_factory(
            0,
            AudioPcmDirection::Playback,
            AudioControlOpenMode::ReadWrite,
        ),
    )
    .unwrap();
    let AudioPcmWorkerReply::ControlCardInfo {
        card: paired_card,
        source,
        ..
    } = pcm_reply(&paired, AudioPcmWorkerRequest::ControlCardInfo)
    else {
        panic!("card reply");
    };
    let AudioPcmWorkerReply::Controls(Ok(paired_ids)) =
        pcm_reply(&paired, AudioPcmWorkerRequest::ListControls)
    else {
        panic!("controls reply");
    };
    let AudioPcmWorkerReply::ControlInfo { outcome, .. } = pcm_reply(
        &paired,
        AudioPcmWorkerRequest::ControlInfo(id_named(&paired_ids, SPEAKER_MODE)),
    ) else {
        panic!("info reply");
    };
    let paired_routes = block_on(NativeRoutes::attach_paired_writable(
        paired.clone(),
        source,
        paired_card,
        route_binding(outcome.unwrap()),
    ))
    .unwrap();
    assert!(!paired_routes.is_baseline_invalidated());
    assert!(matches!(
        pcm_reply(&paired, AudioPcmWorkerRequest::SubscribeEvents(true)),
        AudioPcmWorkerReply::EventsSubscribed {
            outcome: Ok(true),
            ..
        }
    ));
    card.notify(SPEAKER_MODE, EVENT_MASK_INFO);
    let AudioPcmWorkerReply::EventsRead { outcome, .. } = pcm_reply(
        &paired,
        AudioPcmWorkerRequest::ReadEvents { limit: EVENT_LIMIT },
    ) else {
        panic!("events reply");
    };
    assert_eq!(
        paired_routes.observe_control_events(&outcome).unwrap(),
        true
    );
    assert!(paired_routes.is_baseline_invalidated());
    paired.request_shutdown();
    assert_eq!(block_on(paired.completion()), Ok(()));
    assert_clean_process();
}
