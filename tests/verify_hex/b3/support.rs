//! Module: hex_toolkit.tests.verify_hex.b3.support
//! Purpose: Shared fixtures for the hex3-b session, route, mixer and control tests on the fake.
//! Created: 2026-11-25
//! Architecture: One fake card with PCM device 0 (playback and capture) and a route-target
//! playback device 1, two stereo mixers with dB scales, a four-choice speaker selector, a
//! two-slot line selector, one-slot volume and switch, a read-only selector and channel maps for
//! both playback devices. Helpers open PCM-only and paired sessions, standalone control workers,
//! bindings and route-plan specifications, and finish sessions with a join.

use crate::fake_alsa::abi::ACCESS_READ;
use crate::fake_alsa::harness::block_on;
use crate::fake_alsa::{FakeCard, FakeElement, FakePcmSpec, FakeTlv, FakeVolume};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlId, AudioControlInfo, AudioControlOpenMode,
    AudioDeviceCard, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker, AudioPcmAccess,
    AudioPcmDirection, AudioPcmEndpoint, AudioPcmFormat, AudioPcmRequest, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioRouteChannelMapRequirement, AudioRouteMixerRecipe,
    AudioRoutePlanSpecification, AudioSession, AudioSessionPcmFailure, AudioSessionProposal,
    ChannelPosition, NativeMixerBinding, NativeMixerControlRole, NativeMixerGain,
    NativeMixerUpdate, NativeRouteBinding, NativeRouteChoice, SoundMode,
};

pub const CARD: u32 = 7;
pub const SOURCE_DEVICE: u32 = 0;
pub const TARGET_DEVICE: u32 = 1;
pub const RATE: u32 = 48_000;
pub const PERIOD: usize = 64;
pub const BUFFER: usize = 256;
pub const STEREO: [ChannelPosition; 2] = [ChannelPosition::FrontLeft, ChannelPosition::FrontRight];
pub const CHANNELS: usize = STEREO.len();
pub const FORMATS: [AudioPcmFormat; 5] = [
    AudioPcmFormat::Signed16Le,
    AudioPcmFormat::Signed32Le,
    AudioPcmFormat::Signed24Le,
    AudioPcmFormat::Signed24PackedLe,
    AudioPcmFormat::FloatLe,
];
pub const MASTER_VOLUME: &str = "Master Playback Volume";
pub const MASTER_SWITCH: &str = "Master Playback Switch";
pub const HEADPHONE_VOLUME: &str = "Headphone Playback Volume";
pub const SPEAKER_MODE: &str = "Speaker Mode";
/// Choice 3 is mapped to no SoundMode by route_binding.
pub const SPEAKER_ITEMS: [&str; 4] = ["Stereo", "5.1", "7.1", "Auto"];
pub const UNMAPPED_ITEM: u32 = 3;
pub const LINE_MODE: &str = "Line Mode";
pub const LINE_SLOTS: usize = 2;
pub const SOURCE_MAP: &str = "Playback Channel Map";
/// One-slot volume without a dB scale and one-slot switch, for slot-sharing recipes.
pub const MONO_VOLUME: &str = "Mono Playback Volume";
pub const MONO_SWITCH: &str = "Mono Playback Switch";
/// A readable but not writable selector.
pub const LOCKED_MODE: &str = "Locked Mode";
pub const VOLUME_MAX: i64 = 87;
pub const VOLUME_INITIAL: i64 = 60;
pub const HEADPHONE_INITIAL: i64 = 20;
/// The raw Master level route plans apply to the left speaker.
pub const PLAN_LEVEL: i64 = 33;
/// -65.25 dB at raw 0, 0.75 dB per raw step, mute at the minimum.
pub const DB_MIN: i32 = -6_525;
pub const DB_STEP: u32 = 75;
/// SNDRV_CHMAP_MONO, FL and FR.
pub const CHMAP_MONO: i64 = 2;
pub const CHMAP_FL: i64 = 3;
pub const CHMAP_FR: i64 = 4;
/// asm-generic errno EIO, which fake_alsa::abi does not list.
pub const EIO: i32 = 5;

pub fn endpoint(device: u32, direction: AudioPcmDirection) -> AudioPcmEndpoint {
    AudioPcmEndpoint {
        card_index: CARD,
        device_index: device,
        direction,
    }
}

pub fn spec(device: u32, direction: AudioPcmDirection) -> FakePcmSpec {
    FakePcmSpec::new(device, direction)
        .names("FakeB3", "Fake hex3-b PCM")
        .formats(&FORMATS)
        .channels(1, CHANNELS as u32)
}

fn volume(initial: i64) -> FakeVolume {
    FakeVolume {
        channels: CHANNELS,
        minimum: 0,
        maximum: VOLUME_MAX,
        step: 1,
        initial,
        tlv: Some(FakeTlv::db_scale(DB_MIN, DB_STEP, true)),
    }
}

/// The hex3-b card, optionally with extra elements appended after the standard ones.
pub fn card_with(extra: Vec<FakeElement>) -> FakeCard {
    let maps: [&[i64]; 2] = [&[CHMAP_MONO], &[CHMAP_FL, CHMAP_FR]];
    let mut builder = FakeCard::new(CARD)
        .with_pcm(spec(SOURCE_DEVICE, AudioPcmDirection::Playback))
        .with_pcm(spec(SOURCE_DEVICE, AudioPcmDirection::Capture))
        .with_pcm(spec(TARGET_DEVICE, AudioPcmDirection::Playback))
        .with_mixer("Master", volume(VOLUME_INITIAL))
        .with_mixer("Headphone", volume(HEADPHONE_INITIAL))
        .with_element(FakeElement::enumerated(SPEAKER_MODE, 1, &SPEAKER_ITEMS))
        .with_element(FakeElement::enumerated(
            LINE_MODE,
            LINE_SLOTS,
            &SPEAKER_ITEMS,
        ))
        .with_element(FakeElement::integer(MONO_VOLUME, 1, 0, VOLUME_MAX, 1))
        .with_element(FakeElement::boolean(MONO_SWITCH, 1).values(&[1]))
        .with_element(FakeElement::enumerated(LOCKED_MODE, 1, &SPEAKER_ITEMS).access(ACCESS_READ))
        .with_channel_map(SOURCE_DEVICE, AudioPcmDirection::Playback, &maps, true)
        .with_channel_map(TARGET_DEVICE, AudioPcmDirection::Playback, &maps, false);
    for element in extra {
        builder = builder.with_element(element);
    }
    builder.build()
}

pub fn card() -> FakeCard {
    card_with(Vec::new())
}

pub fn request(format: AudioPcmFormat) -> AudioPcmRequest {
    AudioPcmRequest {
        format,
        rate: RATE,
        positions: STEREO.to_vec(),
        period_frames: PERIOD,
        buffer_frames: BUFFER,
    }
}

pub fn proposal(device: u32, direction: AudioPcmDirection) -> AudioSessionProposal {
    AudioSessionProposal::new(
        endpoint(device, direction),
        request(AudioPcmFormat::Signed16Le),
    )
    .expect("valid proposal")
}

pub fn proposal_with(
    direction: AudioPcmDirection,
    format: AudioPcmFormat,
    access: AudioPcmAccess,
) -> AudioSessionProposal {
    AudioSessionProposal::new_with_access(
        endpoint(SOURCE_DEVICE, direction),
        request(format),
        access,
    )
    .expect("valid proposal")
}

/// A PCM-only session on device 0 of direction.
pub fn pcm_session(card: &FakeCard, proposal: AudioSessionProposal) -> AudioSession {
    let pcm = card.pcm(SOURCE_DEVICE, proposal.endpoint().direction);
    block_on(proposal.open(pcm.factory())).expect("PCM-only session")
}

/// A paired playback session on device 0 with a ReadWrite fake control descriptor.
pub fn paired_session(card: &FakeCard) -> AudioSession {
    let factory = card.paired_factory(
        SOURCE_DEVICE,
        AudioPcmDirection::Playback,
        AudioControlOpenMode::ReadWrite,
    );
    block_on(proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open_with_controls(factory))
        .expect("paired session")
}

pub fn session_reply(
    session: &AudioSession,
    request: AudioPcmWorkerRequest,
) -> AudioPcmWorkerReply {
    block_on(session.pcm_operation(request)).expect("session PCM operation")
}

pub fn session_failure(
    session: &AudioSession,
    request: AudioPcmWorkerRequest,
) -> AudioSessionPcmFailure {
    block_on(session.pcm_operation(request)).expect_err("session PCM failure")
}

/// Shut a session down and observe its worker's normal return.
pub fn finish(session: AudioSession) {
    session.request_shutdown();
    let worker = session.into_pcm_worker().expect("sole session owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
}

pub fn paired_card(session: &AudioSession) -> AudioDeviceCard {
    match session_reply(session, AudioPcmWorkerRequest::ControlCardInfo) {
        AudioPcmWorkerReply::ControlCardInfo { card, .. } => card,
        other => panic!("card reply {other:?}"),
    }
}

pub fn paired_ids(session: &AudioSession) -> Vec<AudioControlId> {
    match session_reply(session, AudioPcmWorkerRequest::ListControls) {
        AudioPcmWorkerReply::Controls(Ok(ids)) => ids,
        other => panic!("controls reply {other:?}"),
    }
}

pub fn paired_info(session: &AudioSession, name: &str) -> AudioControlInfo {
    let id = id_named(&paired_ids(session), name);
    match session_reply(session, AudioPcmWorkerRequest::ControlInfo(id)) {
        AudioPcmWorkerReply::ControlInfo {
            outcome: Ok(info), ..
        } => info,
        other => panic!("info reply {other:?}"),
    }
}

pub fn control_worker(card: &FakeCard, mode: AudioControlOpenMode) -> AudioDeviceWorker {
    AudioDeviceWorker::new(card.control_factory(mode)).expect("control worker")
}

pub fn device_reply(worker: &AudioDeviceWorker, request: AudioDeviceRequest) -> AudioDeviceReply {
    block_on(worker.submit(request).expect("control request admitted"))
        .expect("control request completed")
}

pub fn worker_card(worker: &AudioDeviceWorker) -> AudioDeviceCard {
    match device_reply(worker, AudioDeviceRequest::CardInfo) {
        AudioDeviceReply::CardInfo { card, .. } => card,
        other => panic!("card reply {other:?}"),
    }
}

pub fn worker_ids(worker: &AudioDeviceWorker) -> Vec<AudioControlId> {
    match device_reply(worker, AudioDeviceRequest::ListControls) {
        AudioDeviceReply::Controls(ids) => ids,
        other => panic!("controls reply {other:?}"),
    }
}

pub fn worker_info(worker: &AudioDeviceWorker, name: &str) -> AudioControlInfo {
    let id = id_named(&worker_ids(worker), name);
    match device_reply(worker, AudioDeviceRequest::ControlInfo(id)) {
        AudioDeviceReply::ControlInfo(info) => info,
        other => panic!("info reply {other:?}"),
    }
}

pub fn id_named(ids: &[AudioControlId], name: &str) -> AudioControlId {
    *ids.iter()
        .find(|id| id.name() == name)
        .unwrap_or_else(|| panic!("no control {name}"))
}

pub fn volume_binding(info: AudioControlInfo) -> NativeMixerBinding {
    NativeMixerBinding::new(info, &STEREO, NativeMixerControlRole::Volume).expect("volume binding")
}

/// Native false means muted, as for ALSA "Playback Switch" controls.
pub fn switch_binding(info: AudioControlInfo) -> NativeMixerBinding {
    NativeMixerBinding::new(
        info,
        &STEREO,
        NativeMixerControlRole::Mute { muted_value: false },
    )
    .expect("switch binding")
}

pub fn choices() -> Vec<NativeRouteChoice> {
    [
        SoundMode::Stereo,
        SoundMode::Surround51,
        SoundMode::Surround71,
    ]
    .into_iter()
    .zip(0..)
    .map(|(mode, item_index)| NativeRouteChoice { mode, item_index })
    .collect()
}

/// Stereo, 5.1 and 7.1 on items 0..3 of slot; item 3 stays unmapped.
pub fn route_binding(info: AudioControlInfo, slot: usize) -> NativeRouteBinding {
    NativeRouteBinding::new(info, slot, choices()).expect("route recipe")
}

/// Gain for the left speaker and mute for the right one: one write per Master control.
pub fn plan_updates() -> Vec<NativeMixerUpdate> {
    vec![
        NativeMixerUpdate {
            position: ChannelPosition::FrontLeft,
            gain: Some(NativeMixerGain::RawStep(PLAN_LEVEL)),
            muted: None,
        },
        NativeMixerUpdate {
            position: ChannelPosition::FrontRight,
            gain: None,
            muted: Some(true),
        },
    ]
}

/// The target playback channel map (device 1) of the descriptor worker owns.
pub fn target_map_info(worker: &AudioDeviceWorker) -> AudioControlInfo {
    let id = *worker_ids(worker)
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == TARGET_DEVICE)
        .expect("target map");
    match device_reply(worker, AudioDeviceRequest::ControlInfo(id)) {
        AudioDeviceReply::ControlInfo(info) => info,
        other => panic!("info reply {other:?}"),
    }
}

/// Stereo route to device 1 with the speaker selector, the exact target map prefix and the
/// Master mixer, all from worker's descriptor.
pub fn full_specification(worker: &AudioDeviceWorker) -> AudioRoutePlanSpecification {
    AudioRoutePlanSpecification {
        target_card: worker_card(worker),
        target_endpoint: endpoint(TARGET_DEVICE, AudioPcmDirection::Playback),
        mode: SoundMode::Stereo,
        pcm: request(AudioPcmFormat::Signed16Le),
        route: Some(route_binding(worker_info(worker, SPEAKER_MODE), 0)),
        channel_map: Some(AudioRouteChannelMapRequirement {
            control: target_map_info(worker),
            control_subdevice: 0,
            expected_native_positions: [CHMAP_FL, CHMAP_FR]
                .iter()
                .map(|position| AudioChannelMapPosition::from_raw(*position as u32))
                .collect(),
        }),
        mixer: Some(AudioRouteMixerRecipe {
            bindings: vec![
                volume_binding(worker_info(worker, MASTER_VOLUME)),
                switch_binding(worker_info(worker, MASTER_SWITCH)),
            ],
            updates: plan_updates(),
        }),
    }
}

/// The same target without route, map or mixer stages.
pub fn bare_specification(worker: &AudioDeviceWorker) -> AudioRoutePlanSpecification {
    AudioRoutePlanSpecification {
        route: None,
        channel_map: None,
        mixer: None,
        ..full_specification(worker)
    }
}
