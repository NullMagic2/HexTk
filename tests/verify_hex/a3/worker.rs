//! Module: hex_toolkit.tests.verify_hex.a3.worker
//! Purpose: Prove the PCM worker's control, capability and paired-control requests on fake
//! nodes: typed native observations, admission preflights, one owned control descriptor for
//! queries, writes, TLVs, discovery, channel maps and events, and once-owned replies.
//! Created: 2026-11-25
//! Architecture: A PCM-only worker on an a3 fake endpoint and paired workers on the fake
//! self-test card (Master volume, speaker-mode enum, jack, writable playback channel map). A
//! foreign fake client and a second control descriptor provide outside changes and identities.

use crate::fake_alsa::abi::{
    CTL_READ_EVENTS, CTL_SUBSCRIBE_EVENTS, EINVAL, PCM_HW_REFINE, PCM_STATUS,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat};
use crate::hex_a3_support::{BUFFER, CHANNELS, PERIOD, finish, pcm, reply, worker};
use crate::hex_fake_support::{
    CHMAP_FL, CHMAP_FR, HEADPHONE_JACK, MASTER_VOLUME, SPEAKER_ITEMS, SPEAKER_MODE, VOLUME_MAX,
    endpoint as card_endpoint, id_named, request as card_request, standard_card,
};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlEvent, AudioControlEventRead, AudioControlId,
    AudioControlInterface, AudioControlOpenMode, AudioControlPcmProbe, AudioControlValues,
    AudioDeviceError, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker, AudioPcmAccess,
    AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDirection, AudioPcmDrainOutcome,
    AudioPcmError, AudioPcmFormat, AudioPcmMaskParameter, AudioPcmNativeMask, AudioPcmPauseOutcome,
    AudioPcmPointerMoveKind, AudioPcmPointerQuery, AudioPcmRefineRequest, AudioPcmRejection,
    AudioPcmResumeOutcome, AudioPcmSoftwareThresholds, AudioPcmState, AudioPcmThreshold,
    AudioPcmTimestampOutcome, AudioPcmTimestampRequest, AudioPcmTimestampUnavailable,
    AudioPcmWorker, AudioPcmWorkerError, AudioPcmWorkerReply, AudioPcmWorkerRequest,
    MAX_AUDIO_CONTROL_EVENTS, MAX_AUDIO_CONTROL_VALUES,
};

const REWIND: usize = 100;
const LEVEL: i64 = 33;
const OUTSIDE_LEVEL: i64 = 12;
const CHANNEL_MAP: &str = "Playback Channel Map";
const FLOAT_BITS: u32 = 32;

fn paired(card: &FakeCard) -> AudioPcmWorker {
    AudioPcmWorker::new_with_controls(
        card_endpoint(AudioPcmDirection::Playback),
        card_request(AudioPcmFormat::Signed16Le),
        card.paired_factory(
            0,
            AudioPcmDirection::Playback,
            AudioControlOpenMode::ReadWrite,
        ),
    )
    .expect("paired worker")
}

fn controls(worker: &AudioPcmWorker) -> Vec<AudioControlId> {
    let AudioPcmWorkerReply::Controls(Ok(ids)) = reply(worker, AudioPcmWorkerRequest::ListControls)
    else {
        panic!("controls reply");
    };
    ids
}

fn rejection(worker: &AudioPcmWorker, request: AudioPcmWorkerRequest) -> AudioPcmRejection {
    worker.submit(request).map(drop).unwrap_err().into_parts().1
}

fn positions(raw: &[i64]) -> Vec<AudioChannelMapPosition> {
    raw.iter()
        .map(|&position| AudioChannelMapPosition::from_raw(position as u32))
        .collect()
}

#[test]
fn control_requests_return_typed_native_observations_from_the_worker_thread() {
    use AudioPcmWorkerRequest as R;
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    let AudioPcmWorkerReply::StatusObserved(status) = reply(&worker, R::Status) else {
        panic!("status");
    };
    assert_eq!(status.state, AudioPcmState::Setup);
    let failed = block_on(worker.submit(R::Start).unwrap()).unwrap_err();
    assert!(matches!(
        failed,
        AudioPcmWorkerError::Device {
            request: R::Start,
            source: AudioPcmError::Io { .. }
        }
    ));
    reply(&worker, R::Prepare);
    reply(&worker, R::WriteFloat(vec![0.0; BUFFER * CHANNELS]));
    reply(&worker, R::Start);
    assert!(
        matches!(reply(&worker, R::Delay), AudioPcmWorkerReply::DelayObserved(AudioPcmDelayOutcome::Frames(frames)) if frames == BUFFER as i64)
    );
    let timestamp = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: false,
    };
    assert!(matches!(
        reply(&worker, R::StatusExt(timestamp)),
        AudioPcmWorkerReply::TimestampObserved(AudioPcmTimestampOutcome::Unavailable(
            AudioPcmTimestampUnavailable::Disabled
        ))
    ));
    let AudioPcmWorkerReply::PointersObserved(pointers) =
        reply(&worker, R::QueryPointers(AudioPcmPointerQuery::Cached))
    else {
        panic!("pointers");
    };
    assert_eq!(pointers.application_pointer_frames, BUFFER as u64);
    let AudioPcmWorkerReply::ChannelLayoutObserved(layout) = reply(&worker, R::ChannelLayout(1))
    else {
        panic!("layout");
    };
    assert_eq!((layout.channel, layout.first_sample_bits), (1, FLOAT_BITS));
    assert!(matches!(
        reply(&worker, R::Pause(true)),
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Acknowledged)
    ));
    assert!(matches!(
        reply(&worker, R::Pause(false)),
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Acknowledged)
    ));
    pcm.advance(PERIOD as u64);
    assert!(matches!(
        reply(
            &worker,
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::RewindPlayback,
                frames: REWIND
            }
        ),
        AudioPcmWorkerReply::PointerMoved(REWIND)
    ));
    let thresholds = AudioPcmSoftwareThresholds {
        avail_min_frames: PERIOD / 2,
        start_threshold: AudioPcmThreshold::PointerBoundary,
        stop_threshold: AudioPcmThreshold::Frames(BUFFER),
    };
    assert!(matches!(
        reply(&worker, R::SetSoftwareThresholds(thresholds)),
        AudioPcmWorkerReply::SoftwareUpdated
    ));
    let AudioPcmWorkerReply::Info {
        software_parameters,
        config,
        ..
    } = reply(&worker, R::Info)
    else {
        panic!("info");
    };
    assert_eq!(
        software_parameters.unwrap().avail_min_frames,
        (PERIOD / 2) as u64
    );
    assert_eq!(
        config.avail_min_frames, PERIOD as u64,
        "the accepted setup is unchanged"
    );
    assert!(matches!(
        reply(&worker, R::ResetPosition),
        AudioPcmWorkerReply::PositionReset
    ));
    assert!(matches!(
        reply(&worker, R::Drain),
        AudioPcmWorkerReply::DrainObserved(AudioPcmDrainOutcome::Pending)
    ));
    pcm.advance(PERIOD as u64);
    assert!(matches!(
        reply(&worker, R::Drain),
        AudioPcmWorkerReply::DrainObserved(AudioPcmDrainOutcome::Complete)
    ));
    assert!(matches!(
        reply(&worker, R::Resume),
        AudioPcmWorkerReply::ResumeObserved(AudioPcmResumeOutcome::NotSuspended)
    ));
    assert!(matches!(
        reply(&worker, R::DropStream),
        AudioPcmWorkerReply::StreamDropped
    ));
    let invalid = AudioPcmSoftwareThresholds {
        avail_min_frames: 0,
        ..thresholds
    };
    assert!(matches!(
        rejection(&worker, R::SetSoftwareThresholds(invalid)),
        AudioPcmRejection::InvalidSoftwareThresholds
    ));
    assert!(matches!(
        rejection(&worker, R::ChannelLayout(CHANNELS as u32)),
        AudioPcmRejection::InvalidChannel
    ));
    assert!(matches!(
        rejection(
            &worker,
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::SkipCapture,
                frames: PERIOD
            }
        ),
        AudioPcmRejection::WrongDirection
    ));
    assert!(matches!(
        rejection(
            &worker,
            R::MoveApplicationPointer {
                kind: AudioPcmPointerMoveKind::RewindPlayback,
                frames: 0
            }
        ),
        AudioPcmRejection::InvalidBuffer
    ));
    assert!(matches!(
        rejection(&worker, R::ListControls),
        AudioPcmRejection::ControlsUnavailable
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn capability_requests_preflight_endpoint_and_query_then_return_one_snapshot() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let worker = worker(
        &pcm,
        AudioPcmFormat::Signed16Le,
        AudioPcmAccess::RwInterleaved,
    );
    let query = AudioPcmRefineRequest::new(pcm.endpoint());
    reply(&worker, AudioPcmWorkerRequest::Info);
    let mark = pcm.calls().len();
    let AudioPcmWorkerReply::Capabilities(capabilities) =
        reply(&worker, AudioPcmWorkerRequest::RefineCapabilities(query))
    else {
        panic!("capabilities");
    };
    let refines: Vec<u32> = pcm.calls()[mark..]
        .iter()
        .map(|call| call.command)
        .collect();
    assert_eq!(refines, [PCM_HW_REFINE], "one refine, no configuration");
    assert_eq!(capabilities.request, query);
    assert!(
        capabilities
            .parameters
            .mask(AudioPcmMaskParameter::Format)
            .contains(AudioPcmFormat::Signed24PackedLe.native_identity())
    );
    let mut foreign = query;
    foreign.endpoint.direction = AudioPcmDirection::Playback;
    assert!(matches!(
        rejection(&worker, AudioPcmWorkerRequest::RefineCapabilities(foreign)),
        AudioPcmRejection::WrongEndpoint
    ));
    let mut empty = query;
    empty.parameters.set_mask(
        AudioPcmMaskParameter::Access,
        AudioPcmNativeMask::from_words([0; 8]),
    );
    assert!(matches!(
        rejection(&worker, AudioPcmWorkerRequest::RefineCapabilities(empty)),
        AudioPcmRejection::InvalidCapabilityQuery
    ));
    assert_eq!(
        worker.status().outstanding,
        0,
        "refused queries never queued"
    );
    assert_eq!(pcm.calls().len(), mark + 1);
    let AudioPcmWorkerReply::Info { config, .. } = reply(&worker, AudioPcmWorkerRequest::Info)
    else {
        panic!("info");
    };
    assert_eq!(
        config.format,
        AudioPcmFormat::Signed16Le,
        "the stream setup is unchanged"
    );
    pcm.inject(PCM_HW_REFINE, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = block_on(
        worker
            .submit(AudioPcmWorkerRequest::RefineCapabilities(query))
            .unwrap(),
    )
    .unwrap_err();
    assert!(matches!(
        failed,
        AudioPcmWorkerError::Device {
            request: AudioPcmWorkerRequest::RefineCapabilities(returned),
            source: AudioPcmError::CapabilityQueryRejected { .. },
        } if returned == query
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn paired_workers_own_both_descriptors_and_answer_discovery_on_the_control_side() {
    let card = standard_card();
    let worker = paired(&card);
    let AudioPcmWorkerReply::ControlCardInfo {
        card: info,
        protocol,
        source,
    } = reply(&worker, AudioPcmWorkerRequest::ControlCardInfo)
    else {
        panic!("card info");
    };
    assert_eq!(info.card_index, card.index());
    assert_eq!(source.card_index(), card.index());
    assert!(protocol.major >= 2);
    let ids = controls(&worker);
    assert!(
        ids.iter().all(|id| source.owns(id)),
        "identities are sealed to this descriptor"
    );
    let AudioPcmWorkerReply::PcmEndpoints {
        source: listed_by,
        outcome,
    } = reply(&worker, AudioPcmWorkerRequest::ListPcmEndpoints)
    else {
        panic!("endpoints");
    };
    assert!(listed_by.same_owner(source));
    let probes = outcome.unwrap();
    let present: Vec<_> = probes
        .iter()
        .filter_map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => Some(info.clone()),
            AudioControlPcmProbe::Absent { .. } => None,
        })
        .collect();
    let playback = present
        .iter()
        .find(|info| info.info().endpoint == card_endpoint(AudioPcmDirection::Playback))
        .expect("the paired playback endpoint is listed");
    assert_eq!(
        playback.info().subdevices_available,
        0,
        "held by this worker's PCM descriptor"
    );
    let id = *playback.id();
    let AudioPcmWorkerReply::PcmEndpointInfo {
        id: echoed,
        subdevice,
        source: checked,
        outcome,
    } = reply(
        &worker,
        AudioPcmWorkerRequest::PcmEndpointInfo { id, subdevice: 0 },
    )
    else {
        panic!("endpoint info");
    };
    assert_eq!((echoed, subdevice), (id, 0));
    assert!(checked.same_owner(source));
    assert_eq!(outcome.unwrap().info().endpoint, id.endpoint());
    let AudioPcmWorkerReply::PcmEndpointInfo { outcome, .. } = reply(
        &worker,
        AudioPcmWorkerRequest::PcmEndpointInfo { id, subdevice: 1 },
    ) else {
        panic!("endpoint info");
    };
    assert!(
        outcome.is_err(),
        "a missing subdevice is reported, no stream is opened"
    );
    let plain = AudioPcmWorker::new(
        card_endpoint(AudioPcmDirection::Capture),
        card_request(AudioPcmFormat::Signed16Le),
        card.pcm(0, AudioPcmDirection::Capture).factory(),
    )
    .unwrap();
    for request in [
        AudioPcmWorkerRequest::ControlCardInfo,
        AudioPcmWorkerRequest::ListPcmEndpoints,
        AudioPcmWorkerRequest::PcmEndpointInfo { id, subdevice: 0 },
        AudioPcmWorkerRequest::SubscribeEvents(true),
    ] {
        assert!(matches!(
            rejection(&plain, request),
            AudioPcmRejection::ControlsUnavailable
        ));
    }
    assert_eq!(plain.status().outstanding, 0);
    finish(plain);
    finish(worker);
    assert!(!card.pcm(0, AudioPcmDirection::Playback).is_open());
    assert_clean_process();
}

#[test]
fn paired_mixer_requests_validate_before_admission_and_keep_requested_values() {
    use AudioPcmWorkerRequest as R;
    let card = standard_card();
    let worker = paired(&card);
    let ids = controls(&worker);
    let volume = id_named(&ids, MASTER_VOLUME);
    let speaker = id_named(&ids, SPEAKER_MODE);
    let map = id_named(&ids, CHANNEL_MAP);
    let jack = id_named(&ids, HEADPHONE_JACK);
    assert_eq!(map.interface(), AudioControlInterface::Pcm);
    let AudioPcmWorkerReply::ControlInfo { id, outcome } = reply(&worker, R::ControlInfo(volume))
    else {
        panic!("info");
    };
    assert_eq!(id, volume);
    let info = outcome.unwrap();
    assert_eq!(info.integer_range().unwrap().maximum, VOLUME_MAX);
    let requested = AudioControlValues::Integer(vec![LEVEL; CHANNELS]);
    let AudioPcmWorkerReply::MixerControlWritten {
        id,
        requested: kept,
        outcome,
    } = reply(
        &worker,
        R::WriteMixerControl {
            id: volume,
            values: requested.clone(),
        },
    )
    else {
        panic!("write");
    };
    assert_eq!(
        (id, kept),
        (volume, requested.clone()),
        "the original request returns"
    );
    assert_eq!(
        outcome.unwrap(),
        requested,
        "acknowledged write with readback"
    );
    assert_eq!(card.values(MASTER_VOLUME), vec![LEVEL; CHANNELS]);
    let too_high = AudioControlValues::Integer(vec![VOLUME_MAX + 1; CHANNELS]);
    let AudioPcmWorkerReply::MixerControlWritten {
        requested: kept,
        outcome,
        ..
    } = reply(
        &worker,
        R::WriteMixerControl {
            id: volume,
            values: too_high.clone(),
        },
    )
    else {
        panic!("write");
    };
    assert_eq!(kept, too_high);
    assert!(
        outcome.is_err(),
        "native refusal is returned beside the original values"
    );
    assert_eq!(card.values(MASTER_VOLUME), vec![LEVEL; CHANNELS]);
    let client = card.client().unwrap();
    client
        .write(MASTER_VOLUME, &[OUTSIDE_LEVEL; CHANNELS])
        .unwrap();
    let AudioPcmWorkerReply::ControlRead { outcome, .. } = reply(&worker, R::ReadControl(volume))
    else {
        panic!("read");
    };
    assert_eq!(
        outcome.unwrap(),
        AudioControlValues::Integer(vec![OUTSIDE_LEVEL; CHANNELS])
    );
    let AudioPcmWorkerReply::EnumeratedItem { id, index, outcome } = reply(
        &worker,
        R::EnumeratedItem {
            id: speaker,
            index: 1,
        },
    ) else {
        panic!("item");
    };
    assert_eq!((id, index), (speaker, 1));
    assert_eq!(outcome.unwrap().name(), SPEAKER_ITEMS[1]);
    let AudioPcmWorkerReply::EnumeratedItem { index, outcome, .. } = reply(
        &worker,
        R::EnumeratedItem {
            id: speaker,
            index: SPEAKER_ITEMS.len() as u32,
        },
    ) else {
        panic!("item");
    };
    assert_eq!(index, SPEAKER_ITEMS.len() as u32);
    assert!(outcome.is_err());
    let AudioPcmWorkerReply::ControlTlv { outcome, .. } = reply(&worker, R::ReadControlTlv(volume))
    else {
        panic!("tlv");
    };
    let tlv = outcome.unwrap();
    assert_eq!(
        tlv.words(),
        crate::fake_alsa::FakeTlv::db_scale(
            crate::hex_fake_support::DB_MIN,
            crate::hex_fake_support::DB_STEP,
            true,
        )
    );
    let AudioPcmWorkerReply::ChannelMapTlv { outcome, .. } =
        reply(&worker, R::ReadChannelMapTlv(map))
    else {
        panic!("map tlv");
    };
    assert!(!outcome.unwrap().words().is_empty());
    let AudioPcmWorkerReply::JackObserved { outcome, .. } = reply(&worker, R::ReadJack(jack))
    else {
        panic!("jack");
    };
    assert_eq!(outcome.unwrap().info().id(), &jack);
    for request in [
        R::ReadControl(map),
        R::ReadControlTlv(map),
        R::EnumeratedItem { id: map, index: 0 },
        R::ReadChannelMapTlv(volume),
        R::ReadJack(volume),
    ] {
        assert!(matches!(
            rejection(&worker, request),
            AudioPcmRejection::UnsupportedControlInterface
        ));
    }
    for values in [
        AudioControlValues::Integer(Vec::new()),
        AudioControlValues::Integer(vec![0; MAX_AUDIO_CONTROL_VALUES + 1]),
    ] {
        let refused = worker
            .submit(R::WriteMixerControl {
                id: volume,
                values: values.clone(),
            })
            .map(drop)
            .unwrap_err();
        assert!(matches!(
            refused.reason(),
            AudioPcmRejection::InvalidControlValues
        ));
        let (request, _) = refused.into_parts();
        assert!(
            matches!(request, R::WriteMixerControl { values: returned, .. } if returned == values)
        );
    }
    let reader =
        AudioDeviceWorker::new(card.control_factory(AudioControlOpenMode::ReadOnly)).unwrap();
    let AudioDeviceReply::Controls(foreign_ids) =
        block_on(reader.submit(AudioDeviceRequest::ListControls).unwrap()).unwrap()
    else {
        panic!("foreign controls");
    };
    let foreign = id_named(&foreign_ids, MASTER_VOLUME);
    let AudioPcmWorkerReply::ControlRead { outcome, .. } = reply(&worker, R::ReadControl(foreign))
    else {
        panic!("read");
    };
    assert!(
        matches!(outcome, Err(AudioDeviceError::ForeignControl)),
        "another descriptor's identity is refused by fresh source qualification"
    );
    drop(reader);
    finish(worker);
    assert_clean_process();
}

#[test]
fn paired_channel_map_writes_need_a_prepared_pcm_and_return_the_readback() {
    use AudioPcmWorkerRequest as R;
    let card = standard_card();
    let worker = paired(&card);
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let map = id_named(&controls(&worker), CHANNEL_MAP);
    let AudioPcmWorkerReply::AssociatedChannelMapTlv { outcome, .. } = reply(
        &worker,
        R::ReadAssociatedChannelMapTlv {
            id: map,
            control_subdevice: 0,
        },
    ) else {
        panic!("associated tlv");
    };
    assert!(
        !outcome.unwrap().words().is_empty(),
        "qualified against the configured PCM"
    );
    let AudioPcmWorkerReply::AssociatedChannelMapTlv { outcome, .. } = reply(
        &worker,
        R::ReadAssociatedChannelMapTlv {
            id: map,
            control_subdevice: 1,
        },
    ) else {
        panic!("associated tlv");
    };
    assert!(outcome.is_err(), "another subdevice does not qualify");
    let swapped = positions(&[CHMAP_FR, CHMAP_FL]);
    let mark = pcm.calls().len();
    let AudioPcmWorkerReply::ChannelMapWritten {
        id,
        control_subdevice,
        positions: kept,
        outcome,
    } = reply(
        &worker,
        R::SetChannelMap {
            id: map,
            control_subdevice: 0,
            positions: swapped.clone(),
        },
    )
    else {
        panic!("map write");
    };
    assert_eq!(
        (id, control_subdevice, kept.clone()),
        (map, 0, swapped.clone())
    );
    assert!(matches!(
        outcome,
        Err(hex_toolkit::AudioPcmChannelMapWriteError::Pcm(
            AudioPcmError::InvalidState {
                state: AudioPcmState::Setup,
                ..
            }
        ))
    ));
    assert_eq!(
        pcm.calls()[mark].command,
        PCM_STATUS,
        "the PCM state is read first"
    );
    reply(&worker, R::Prepare);
    let AudioPcmWorkerReply::ChannelMapWritten { outcome, .. } = reply(
        &worker,
        R::SetChannelMap {
            id: map,
            control_subdevice: 0,
            positions: swapped.clone(),
        },
    ) else {
        panic!("map write");
    };
    assert_eq!(outcome.unwrap().positions(), swapped.as_slice());
    let AudioPcmWorkerReply::ChannelMapObserved(observed) = reply(
        &worker,
        R::ReadChannelMap {
            id: map,
            control_subdevice: 0,
        },
    ) else {
        panic!("map read");
    };
    assert_eq!(observed.unwrap().positions(), swapped.as_slice());
    let refused = worker
        .submit(R::SetChannelMap {
            id: map,
            control_subdevice: 0,
            positions: positions(&[CHMAP_FL]),
        })
        .map(drop)
        .unwrap_err();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::InvalidChannelMap
    ));
    let (request, _) = refused.into_parts();
    assert!(
        matches!(request, R::SetChannelMap { positions, .. } if positions == self::positions(&[CHMAP_FL]))
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn paired_events_subscribe_and_read_on_the_same_descriptor_with_bounded_limits() {
    use AudioPcmWorkerRequest as R;
    let card = standard_card();
    let worker = paired(&card);
    let volume = id_named(&controls(&worker), MASTER_VOLUME);
    assert!(matches!(
        reply(&worker, R::SubscribeEvents(true)),
        AudioPcmWorkerReply::EventsSubscribed {
            requested: true,
            outcome: Ok(true)
        }
    ));
    assert!(matches!(
        reply(
            &worker,
            R::ReadEvents {
                limit: MAX_AUDIO_CONTROL_EVENTS
            }
        ),
        AudioPcmWorkerReply::EventsRead {
            outcome: Ok(AudioControlEventRead::WouldBlock),
            ..
        }
    ));
    card.set_values(MASTER_VOLUME, &[OUTSIDE_LEVEL; CHANNELS]);
    let AudioPcmWorkerReply::EventsRead { limit, outcome } =
        reply(&worker, R::ReadEvents { limit: 1 })
    else {
        panic!("events");
    };
    assert_eq!(limit, 1);
    let Ok(AudioControlEventRead::Events(events)) = outcome else {
        panic!("one event");
    };
    assert!(matches!(
        events.as_slice(),
        [AudioControlEvent::Element { id, changes }] if *id == volume && changes.value
    ));
    for limit in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        assert!(matches!(
            rejection(&worker, R::ReadEvents { limit }),
            AudioPcmRejection::InvalidEventLimit
        ));
    }
    card.set_values(MASTER_VOLUME, &[LEVEL; CHANNELS]);
    card.inject(CTL_READ_EVENTS, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let AudioPcmWorkerReply::EventsRead { outcome, .. } = reply(
        &worker,
        R::ReadEvents {
            limit: MAX_AUDIO_CONTROL_EVENTS,
        },
    ) else {
        panic!("events");
    };
    assert!(outcome.is_err(), "a failed event read is a control outcome");
    let AudioPcmWorkerReply::StatusObserved(status) = reply(&worker, R::Status) else {
        panic!("status");
    };
    assert_eq!(
        status.state,
        AudioPcmState::Setup,
        "the PCM side is unaffected"
    );
    card.inject(
        CTL_SUBSCRIBE_EVENTS,
        FakeFault::Errno(EINVAL),
        FakeRepeat::Once,
    );
    assert!(
        matches!(
            reply(&worker, R::SubscribeEvents(false)),
            AudioPcmWorkerReply::EventsSubscribed {
                requested: false,
                outcome: Err(_)
            }
        ),
        "a failed subscription change is reported with the requested state"
    );
    assert!(matches!(
        reply(&worker, R::SubscribeEvents(false)),
        AudioPcmWorkerReply::EventsSubscribed {
            requested: false,
            outcome: Ok(false)
        }
    ));
    card.disconnect();
    let AudioPcmWorkerReply::EventsRead { outcome, .. } =
        reply(&worker, R::ReadEvents { limit: 1 })
    else {
        panic!("events");
    };
    assert!(
        matches!(outcome, Ok(AudioControlEventRead::Disconnected) | Err(_)),
        "removal is an explicit control outcome: {outcome:?}"
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn paired_control_factory_failure_fails_queued_requests_with_the_original_error() {
    let card = standard_card();
    card.set_control_protocol(crate::fake_alsa::abi::protocol_version(3, 0, 0));
    let worker = paired(&card);
    let queued = worker.submit(AudioPcmWorkerRequest::ListControls).unwrap();
    let failure = block_on(queued).unwrap_err();
    let AudioPcmWorkerError::ControlInitializationFailed { request, source } = failure else {
        panic!("control initialization failure, got {failure:?}");
    };
    assert!(matches!(request, AudioPcmWorkerRequest::ListControls));
    assert!(!matches!(*source, AudioDeviceError::ForeignControl));
    assert!(matches!(
        rejection(&worker, AudioPcmWorkerRequest::Status),
        AudioPcmRejection::ControlInitializationFailed(_)
    ));
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert!(
        !card.pcm(0, AudioPcmDirection::Playback).is_open(),
        "the PCM descriptor closed"
    );
    assert_clean_process();
}

#[test]
fn paired_requests_behind_a_busy_fifo_return_unchanged_when_shutdown_cancels_them() {
    use AudioPcmWorkerRequest as R;
    let card = standard_card();
    let worker = paired(&card);
    let ids = controls(&worker);
    let (volume, speaker, map) = (
        id_named(&ids, MASTER_VOLUME),
        id_named(&ids, SPEAKER_MODE),
        id_named(&ids, CHANNEL_MAP),
    );
    let AudioPcmWorkerReply::PcmEndpoints { outcome, .. } = reply(&worker, R::ListPcmEndpoints)
    else {
        panic!("endpoints");
    };
    let endpoint_id = outcome
        .unwrap()
        .iter()
        .find_map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => Some(*info.id()),
            AudioControlPcmProbe::Absent { .. } => None,
        })
        .unwrap();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let buffer = card_request(AudioPcmFormat::Signed16Le).buffer_frames;
    reply(&worker, R::Prepare);
    reply(&worker, R::WriteInteger(vec![0; buffer * CHANNELS]));
    reply(&worker, R::Start);
    let blocking = worker
        .submit_streaming(R::WriteInteger(vec![0; buffer * CHANNELS]))
        .unwrap();
    let values = AudioControlValues::Integer(vec![LEVEL; CHANNELS]);
    let map_positions = positions(&[CHMAP_FR, CHMAP_FL]);
    let queued: Vec<_> = [
        R::ReadControlTlv(volume),
        R::ReadChannelMapTlv(map),
        R::ReadAssociatedChannelMapTlv {
            id: map,
            control_subdevice: 0,
        },
        R::EnumeratedItem {
            id: speaker,
            index: 0,
        },
        R::PcmEndpointInfo {
            id: endpoint_id,
            subdevice: 0,
        },
        R::WriteMixerControl {
            id: volume,
            values: values.clone(),
        },
        R::SetChannelMap {
            id: map,
            control_subdevice: 0,
            positions: map_positions.clone(),
        },
    ]
    .into_iter()
    .map(|request| worker.submit(request).unwrap())
    .collect();
    assert_eq!(
        worker.status().outstanding,
        hex_toolkit::MAX_AUDIO_PCM_REQUESTS
    );
    let full = worker
        .submit(R::ReadEvents { limit: 1 })
        .map(drop)
        .unwrap_err();
    assert!(matches!(full.reason(), AudioPcmRejection::Backpressure));
    assert!(matches!(full.into_parts().0, R::ReadEvents { limit: 1 }));
    assert!(crate::fake_alsa::harness::eventually(|| {
        pcm.calls()
            .iter()
            .rev()
            .find(|call| call.command == crate::fake_alsa::abi::PCM_WRITEI)
            .is_some_and(|call| call.errno == Some(crate::fake_alsa::abi::EAGAIN))
    }));
    let control_calls = card.calls().len();
    worker.request_shutdown();
    for future in queued {
        let AudioPcmWorkerError::Cancelled { request } = block_on(future).unwrap_err() else {
            panic!("queued requests are cancelled before dispatch");
        };
        match request {
            R::WriteMixerControl {
                values: returned, ..
            } => assert_eq!(returned, values),
            R::SetChannelMap {
                positions: returned,
                ..
            } => assert_eq!(returned, map_positions),
            R::PcmEndpointInfo { id, subdevice } => assert_eq!((id, subdevice), (endpoint_id, 0)),
            R::EnumeratedItem { id, index } => assert_eq!((id, index), (speaker, 0)),
            _ => {}
        }
    }
    let stopped = block_on(blocking).unwrap();
    assert_eq!(
        stopped.progress.termination,
        hex_toolkit::AudioPcmStreamingTermination::WorkerStopped
    );
    assert_eq!(
        card.calls().len(),
        control_calls,
        "no cancelled request touched the control node"
    );
    assert_eq!(
        card.values(MASTER_VOLUME)[0],
        crate::hex_fake_support::VOLUME_INITIAL
    );
    let refused = worker
        .submit(R::WriteMixerControl {
            id: volume,
            values: values.clone(),
        })
        .map(drop)
        .unwrap_err();
    assert!(matches!(refused.reason(), AudioPcmRejection::Closed));
    assert!(
        matches!(refused.into_parts().0, R::WriteMixerControl { values: returned, .. } if returned == values)
    );
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
