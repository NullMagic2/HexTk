//! Module: hex_toolkit.tests.verify_hex.b3.session_controls
//! Purpose: Prove the paired session's control forwarding on the fake card: metadata, values,
//! labels, TLVs and raw Mixer writes keep the original requests and replies; channel maps and
//! associated map TLVs are qualified against the configured substream; events and discovery run
//! on the same sealed control descriptor without opening another PCM.
//! Created: 2026-11-25
//! Architecture: A paired playback session on fake device 0 forwards requests through
//! pcm_operation; a foreign fake client, card drivers and faults stand in for other processes,
//! hardware changes and malformed replies. Only the fake's element table ever changes.

use crate::fake_alsa::abi::{
    CTL_ELEM_WRITE, CTL_PCM_INFO, CTL_READ_EVENTS, EINTR, EINVAL, ENOENT, EPERM, PCM_INFO_NAME,
    PCM_INFO_NAME_BYTES, put_text,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FOREIGN_CLIENT_PID, FakeFault, FakeRepeat, call_names};
use crate::hex_b3_support::{
    CARD, CHANNELS, CHMAP_FL, CHMAP_FR, CHMAP_MONO, EIO, LINE_MODE, MASTER_SWITCH, MASTER_VOLUME,
    SOURCE_DEVICE, SOURCE_MAP, SPEAKER_ITEMS, SPEAKER_MODE, TARGET_DEVICE, VOLUME_INITIAL, card,
    control_worker, device_reply, endpoint, finish, id_named, paired_ids, paired_session,
    pcm_session, proposal, session_failure, session_reply,
};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlEvent, AudioControlEventRead, AudioControlId,
    AudioControlLockAction, AudioControlOpenMode, AudioControlPcmProbe, AudioControlValues,
    AudioDeviceError, AudioDeviceReply, AudioDeviceRequest, AudioPcmDirection, AudioPcmRejection,
    AudioPcmState, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSessionPcmFailure,
    MAX_AUDIO_CONTROL_EVENTS,
};

const NEW_LEVEL: i64 = 41;
const OUT_OF_RANGE: i64 = 200;
const EVENT_LIMIT: usize = 8;
const RENAMED: &str = "Renamed hex3-b PCM";
const OTHER_SUBDEVICE: u32 = 1;

fn renamed(record: &mut [u8]) {
    put_text(record, PCM_INFO_NAME, PCM_INFO_NAME_BYTES, RENAMED);
}

fn status_state(session: &hex_toolkit::AudioSession) -> AudioPcmState {
    match session_reply(session, AudioPcmWorkerRequest::Status) {
        AudioPcmWorkerReply::StatusObserved(status) => status.state,
        other => panic!("status {other:?}"),
    }
}

fn raw(values: &[i64]) -> Vec<AudioChannelMapPosition> {
    values
        .iter()
        .map(|value| AudioChannelMapPosition::from_raw(*value as u32))
        .collect()
}

#[test]
fn paired_session_forwards_control_reads_labels_tlvs_and_raw_writes_with_original_replies() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    let (volume, speaker) = (id_named(&ids, MASTER_VOLUME), id_named(&ids, SPEAKER_MODE));
    let AudioPcmWorkerReply::ControlRead { id, outcome } =
        session_reply(&session, R::ReadControl(volume))
    else {
        panic!("read reply");
    };
    assert_eq!(id, volume);
    assert_eq!(
        outcome.unwrap(),
        AudioControlValues::Integer(vec![VOLUME_INITIAL; CHANNELS])
    );
    for (index, label) in SPEAKER_ITEMS.iter().enumerate() {
        let AudioPcmWorkerReply::EnumeratedItem {
            id,
            index: echoed,
            outcome,
        } = session_reply(
            &session,
            R::EnumeratedItem {
                id: speaker,
                index: index as u32,
            },
        )
        else {
            panic!("item reply");
        };
        let item = outcome.unwrap();
        assert_eq!(
            (id, echoed, item.index()),
            (speaker, index as u32, index as u32)
        );
        assert_eq!(item.name(), *label);
    }
    let AudioPcmWorkerReply::ControlTlv { outcome, .. } =
        session_reply(&session, R::ReadControlTlv(volume))
    else {
        panic!("tlv reply");
    };
    let tlv = outcome.unwrap();
    assert_eq!(tlv.control_info().id(), &volume);
    assert!(tlv.parse_db_metadata().unwrap().has_mute());
    let requested = AudioControlValues::Integer(vec![NEW_LEVEL, VOLUME_INITIAL]);
    let AudioPcmWorkerReply::MixerControlWritten {
        id,
        requested: echoed,
        outcome,
    } = session_reply(
        &session,
        R::WriteMixerControl {
            id: volume,
            values: requested.clone(),
        },
    )
    else {
        panic!("write reply");
    };
    assert_eq!((id, &echoed), (volume, &requested));
    assert_eq!(outcome.unwrap(), requested, "the readback is returned");
    assert_eq!(card.values(MASTER_VOLUME), [NEW_LEVEL, VOLUME_INITIAL]);
    assert_eq!(
        status_state(&session),
        AudioPcmState::Setup,
        "control work leaves the PCM state alone"
    );
    assert_eq!(card.clients(), 1, "no second control descriptor is opened");
    finish(session);
    assert_clean_process();
}

#[test]
fn paired_control_refusals_and_native_failures_keep_requests_and_original_errors() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    let volume = id_named(&ids, MASTER_VOLUME);
    let map = id_named(&ids, SOURCE_MAP);
    card.clear_calls();
    let AudioSessionPcmFailure::Preflight { request, reason } = session_failure(
        &session,
        R::WriteMixerControl {
            id: volume,
            values: AudioControlValues::Integer(Vec::new()),
        },
    ) else {
        panic!("empty vector refused");
    };
    assert!(matches!(reason, AudioPcmRejection::InvalidControlValues));
    assert!(matches!(request, R::WriteMixerControl { id, .. } if id == volume));
    assert!(matches!(
        session_failure(&session, R::ReadControlTlv(map)),
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::UnsupportedControlInterface,
            ..
        }
    ));
    assert!(matches!(
        session_failure(&session, R::ReadEvents { limit: 0 }),
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidEventLimit,
            ..
        }
    ));
    assert!(card.calls().is_empty(), "preflight refusals touch no node");
    let AudioPcmWorkerReply::MixerControlWritten { outcome, .. } = session_reply(
        &session,
        R::WriteMixerControl {
            id: volume,
            values: AudioControlValues::Integer(vec![OUT_OF_RANGE; CHANNELS]),
        },
    ) else {
        panic!("write reply");
    };
    assert!(matches!(outcome, Err(AudioDeviceError::InvalidValues)));
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    card.inject(CTL_ELEM_WRITE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let AudioPcmWorkerReply::MixerControlWritten {
        requested, outcome, ..
    } = session_reply(
        &session,
        R::WriteMixerControl {
            id: volume,
            values: AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS]),
        },
    )
    else {
        panic!("write reply");
    };
    assert_eq!(
        requested,
        AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS])
    );
    assert!(matches!(
        outcome,
        Err(AudioDeviceError::WriteIndeterminate {
            acknowledged: false,
            ..
        })
    ));
    assert_eq!(
        card.values(MASTER_VOLUME),
        [NEW_LEVEL; CHANNELS],
        "the dispatched write took effect; nothing is rolled back"
    );
    card.remove_element(MASTER_SWITCH);
    let switch = id_named(&ids, MASTER_SWITCH);
    let AudioPcmWorkerReply::ControlInfo { outcome, .. } =
        session_reply(&session, R::ControlInfo(switch))
    else {
        panic!("info reply");
    };
    assert!(matches!(outcome, Err(AudioDeviceError::RemovedControl)));
    finish(session);

    let pcm_only = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let AudioSessionPcmFailure::Preflight { request, reason } =
        session_failure(&pcm_only, R::ReadControl(volume))
    else {
        panic!("controls unavailable");
    };
    assert!(matches!(reason, AudioPcmRejection::ControlsUnavailable));
    assert!(matches!(request, R::ReadControl(id) if id == volume));
    finish(pcm_only);
    assert_clean_process();
}

#[test]
fn paired_maps_and_associated_tlvs_are_qualified_against_the_configured_substream() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    let source_map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let target_map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == TARGET_DEVICE)
        .unwrap();
    let AudioPcmWorkerReply::ChannelMapObserved(Ok(current)) = session_reply(
        &session,
        R::ReadChannelMap {
            id: source_map,
            control_subdevice: 0,
        },
    ) else {
        panic!("current map");
    };
    assert_eq!(current.positions(), raw(&[CHMAP_FL, CHMAP_FR]));
    assert_eq!(current.slot_capacity(), CHANNELS);
    let association = current.association();
    assert_eq!(
        association.endpoint,
        endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback)
    );
    assert_eq!(
        association.subdevice,
        session.configuration().info().subdevice
    );
    for (id, control_subdevice) in [(source_map, OTHER_SUBDEVICE), (target_map, 0)] {
        let AudioPcmWorkerReply::ChannelMapObserved(outcome) = session_reply(
            &session,
            R::ReadChannelMap {
                id,
                control_subdevice,
            },
        ) else {
            panic!("map reply");
        };
        assert!(matches!(
            outcome,
            Err(AudioDeviceError::ChannelMapAssociationMismatch)
        ));
    }
    let AudioPcmWorkerReply::ChannelMapTlv { outcome, .. } =
        session_reply(&session, R::ReadChannelMapTlv(source_map))
    else {
        panic!("available maps");
    };
    let catalog = outcome.unwrap().parse_channel_map_metadata().unwrap();
    let counts: Vec<usize> = catalog
        .maps()
        .iter()
        .map(|map| map.channel_count())
        .collect();
    assert_eq!(counts, [1, CHANNELS]);
    let AudioPcmWorkerReply::AssociatedChannelMapTlv { id, outcome } = session_reply(
        &session,
        R::ReadAssociatedChannelMapTlv {
            id: source_map,
            control_subdevice: 0,
        },
    ) else {
        panic!("associated maps");
    };
    assert_eq!(id, source_map);
    assert_eq!(outcome.unwrap().control_info().id(), &source_map);
    for (id, control_subdevice) in [(target_map, 0), (source_map, OTHER_SUBDEVICE)] {
        let AudioPcmWorkerReply::AssociatedChannelMapTlv { outcome, .. } = session_reply(
            &session,
            R::ReadAssociatedChannelMapTlv {
                id,
                control_subdevice,
            },
        ) else {
            panic!("associated maps");
        };
        assert!(matches!(
            outcome,
            Err(AudioDeviceError::ChannelMapAssociationMismatch)
        ));
    }
    let reader = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::Controls(reader_ids) =
        device_reply(&reader, AudioDeviceRequest::ListControls)
    else {
        panic!("controls");
    };
    let reader_map = *reader_ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let observed = crate::fake_alsa::harness::block_on(session.observe_channel_map(
        reader.clone(),
        reader_map,
        0,
    ))
    .expect("session map observation");
    assert_eq!(observed.positions(), current.positions());
    let mismatch = crate::fake_alsa::harness::block_on(session.observe_channel_map(
        reader.clone(),
        reader_map,
        OTHER_SUBDEVICE,
    ));
    assert!(matches!(
        mismatch,
        Err(hex_toolkit::AudioSessionError::ControlWorker(
            hex_toolkit::AudioDeviceWorkerError::Device(
                AudioDeviceError::ChannelMapAssociationMismatch
            )
        ))
    ));
    session_reply(&session, R::Prepare);
    let AudioPcmWorkerReply::ChannelMapWritten {
        outcome, positions, ..
    } = session_reply(
        &session,
        R::SetChannelMap {
            id: source_map,
            control_subdevice: 0,
            positions: raw(&[CHMAP_FR, CHMAP_FL]),
        },
    )
    else {
        panic!("map write");
    };
    assert_eq!(positions, raw(&[CHMAP_FR, CHMAP_FL]));
    assert_eq!(outcome.unwrap().positions(), raw(&[CHMAP_FR, CHMAP_FL]));
    let _ = CHMAP_MONO;
    drop(reader);
    finish(session);
    assert_clean_process();
}

#[test]
fn paired_event_reads_forward_raw_reports_on_the_sealed_descriptor_without_retry() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    let source = session.configuration().control_event_source().unwrap();
    assert!(matches!(
        session_failure(
            &session,
            R::ReadEvents {
                limit: MAX_AUDIO_CONTROL_EVENTS + 1
            }
        ),
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidEventLimit,
            ..
        }
    ));
    let AudioPcmWorkerReply::EventsRead { outcome, .. } =
        session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT })
    else {
        panic!("events reply");
    };
    assert!(matches!(
        outcome,
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    assert!(matches!(
        session_reply(&session, R::SubscribeEvents(true)),
        AudioPcmWorkerReply::EventsSubscribed {
            requested: true,
            outcome: Ok(true)
        }
    ));
    let AudioPcmWorkerReply::EventsRead { limit, outcome } =
        session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT })
    else {
        panic!("events reply");
    };
    assert_eq!(
        (limit, outcome.unwrap()),
        (EVENT_LIMIT, AudioControlEventRead::WouldBlock)
    );
    card.set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    card.set_inactive(LINE_MODE, true);
    let AudioPcmWorkerReply::EventsRead { outcome, .. } =
        session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT })
    else {
        panic!("events reply");
    };
    let AudioControlEventRead::Events(events) = outcome.unwrap() else {
        panic!("events");
    };
    let summary: Vec<(AudioControlId, bool, bool)> = events
        .iter()
        .map(|event| match event {
            AudioControlEvent::Element { id, changes } => (*id, changes.value, changes.info),
            other => panic!("element events only: {other:?}"),
        })
        .collect();
    assert_eq!(
        summary,
        [
            (id_named(&ids, MASTER_VOLUME), true, false),
            (id_named(&ids, LINE_MODE), false, true)
        ]
    );
    assert!(summary.iter().all(|(id, _, _)| source.owns(id)));
    card.set_values(MASTER_VOLUME, &[VOLUME_INITIAL; CHANNELS]);
    card.inject(CTL_READ_EVENTS, FakeFault::Errno(EINTR), FakeRepeat::Once);
    card.clear_calls();
    let AudioPcmWorkerReply::EventsRead { outcome, .. } =
        session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT })
    else {
        panic!("events reply");
    };
    assert_eq!(outcome.unwrap(), AudioControlEventRead::Interrupted);
    assert_eq!(
        call_names(&card.calls()),
        ["READ"],
        "an interrupted read is not retried"
    );
    assert!(matches!(
        session_reply(&session, R::SubscribeEvents(false)),
        AudioPcmWorkerReply::EventsSubscribed {
            requested: false,
            outcome: Ok(false)
        }
    ));
    card.disconnect();
    let AudioPcmWorkerReply::EventsSubscribed { outcome, .. } =
        session_reply(&session, R::SubscribeEvents(true))
    else {
        panic!("subscribe reply");
    };
    assert!(matches!(outcome, Err(AudioDeviceError::Io { .. })));
    finish(session);
    assert_clean_process();
}

#[test]
fn paired_discovery_probes_every_device_and_revalidates_sealed_endpoint_tokens() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    let AudioPcmWorkerReply::PcmEndpoints { source, outcome } =
        session_reply(&session, R::ListPcmEndpoints)
    else {
        panic!("endpoints reply");
    };
    assert_eq!(Some(source), session.configuration().control_event_source());
    let probes = outcome.unwrap();
    let summary: Vec<(u32, AudioPcmDirection, bool)> = probes
        .iter()
        .map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => {
                let endpoint = info.id().endpoint();
                (endpoint.device_index, endpoint.direction, true)
            }
            AudioControlPcmProbe::Absent { endpoint, source } => {
                assert!(matches!(
                    source,
                    AudioDeviceError::Io { source, .. } if source.raw_os_error() == Some(ENOENT)
                ));
                (endpoint.device_index, endpoint.direction, false)
            }
        })
        .collect();
    assert_eq!(
        summary,
        [
            (SOURCE_DEVICE, AudioPcmDirection::Playback, true),
            (SOURCE_DEVICE, AudioPcmDirection::Capture, true),
            (TARGET_DEVICE, AudioPcmDirection::Playback, true),
            (TARGET_DEVICE, AudioPcmDirection::Capture, false),
        ]
    );
    assert!(
        !target.is_open() && target.calls().is_empty(),
        "discovery opens no PCM"
    );
    let token = probes
        .iter()
        .find_map(|probe| match probe {
            AudioControlPcmProbe::Present(info) if info.id().endpoint() == target.endpoint() => {
                Some(*info.id())
            }
            _ => None,
        })
        .unwrap();
    let AudioPcmWorkerReply::PcmEndpointInfo {
        outcome, subdevice, ..
    } = session_reply(
        &session,
        R::PcmEndpointInfo {
            id: token,
            subdevice: 0,
        },
    )
    else {
        panic!("endpoint info");
    };
    assert_eq!(subdevice, 0);
    assert_eq!(outcome.unwrap().info().endpoint, target.endpoint());
    card.inject(CTL_PCM_INFO, FakeFault::Corrupt(renamed), FakeRepeat::Once);
    let AudioPcmWorkerReply::PcmEndpointInfo { outcome, .. } = session_reply(
        &session,
        R::PcmEndpointInfo {
            id: token,
            subdevice: 0,
        },
    ) else {
        panic!("endpoint info");
    };
    let Err(AudioDeviceError::PcmEndpointChanged { observed }) = outcome else {
        panic!("changed identity");
    };
    assert_eq!(observed.info().name, RENAMED);
    let reader = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::PcmEndpoints(foreign) =
        device_reply(&reader, AudioDeviceRequest::ListPcmEndpoints)
    else {
        panic!("foreign endpoints");
    };
    let AudioControlPcmProbe::Present(foreign_info) = &foreign[0] else {
        panic!("present endpoint");
    };
    let AudioPcmWorkerReply::PcmEndpointInfo { outcome, .. } = session_reply(
        &session,
        R::PcmEndpointInfo {
            id: *foreign_info.id(),
            subdevice: 0,
        },
    ) else {
        panic!("endpoint info");
    };
    assert!(matches!(outcome, Err(AudioDeviceError::ForeignPcmEndpoint)));
    card.inject(
        CTL_PCM_INFO,
        FakeFault::Errno(crate::fake_alsa::abi::ENXIO),
        FakeRepeat::Once,
    );
    let AudioPcmWorkerReply::PcmEndpoints { outcome, .. } =
        session_reply(&session, R::ListPcmEndpoints)
    else {
        panic!("endpoints reply");
    };
    assert!(
        matches!(outcome, Err(AudioDeviceError::Io { ref source, .. }) if source.raw_os_error() == Some(crate::fake_alsa::abi::ENXIO)),
        "ENXIO is not an absent direction: {outcome:?}"
    );
    assert_eq!(CARD, token.endpoint().card_index);
    drop(reader);
    finish(session);
    assert_clean_process();
}

#[test]
fn paired_lock_requests_forward_and_a_foreign_lock_refuses_session_writes() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    let ids = paired_ids(&session);
    let volume = id_named(&ids, MASTER_VOLUME);
    let lock = |action| match session_reply(&session, R::ChangeControlLock { id: volume, action }) {
        AudioPcmWorkerReply::ControlLock { id, outcome, .. } => {
            assert_eq!(id, volume);
            outcome
        }
        other => panic!("lock reply {other:?}"),
    };
    let held = lock(AudioControlLockAction::Acquire).expect("session lock");
    assert!(held.is_locked() && held.is_owned());
    let foreign = card.client().unwrap();
    assert_eq!(
        foreign.write(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]),
        Err(EPERM)
    );
    let released = lock(AudioControlLockAction::Release).expect("session unlock");
    assert!(!released.is_locked());
    foreign.lock(MASTER_VOLUME).unwrap();
    assert_eq!(card.owner_pid(MASTER_VOLUME), Some(FOREIGN_CLIENT_PID));
    card.clear_calls();
    let AudioPcmWorkerReply::MixerControlWritten { outcome, .. } = session_reply(
        &session,
        R::WriteMixerControl {
            id: volume,
            values: AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS]),
        },
    ) else {
        panic!("write reply");
    };
    assert!(
        matches!(outcome, Err(AudioDeviceError::NotWritable)),
        "fresh metadata shows the foreign lock, so the write is refused before dispatch"
    );
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    assert_eq!(card.values(MASTER_VOLUME), [VOLUME_INITIAL; CHANNELS]);
    let other_owner =
        lock(AudioControlLockAction::Release).expect("releasing a foreign lock succeeds");
    assert!(other_owner.is_locked() && !other_owner.is_owned());
    assert_eq!(card.owner_pid(MASTER_VOLUME), Some(FOREIGN_CLIENT_PID));
    foreign.unlock(MASTER_VOLUME).unwrap();
    assert!(
        matches!(
            lock(AudioControlLockAction::Release),
            Err(AudioDeviceError::Io { ref source, .. }) if source.raw_os_error() == Some(EINVAL)
        ),
        "current behaviour: Linux EINVAL for an unlocked element stays an I/O error"
    );
    drop(foreign);
    finish(session);
    assert_clean_process();
}

#[test]
fn paired_map_writes_qualify_the_exact_writable_map_and_keep_unknown_tails() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let mut mono = crate::hex_b3_support::request(hex_toolkit::AudioPcmFormat::Signed16Le);
    mono.positions = vec![hex_toolkit::ChannelPosition::FrontCenter];
    let session = crate::fake_alsa::harness::block_on(
        hex_toolkit::AudioSessionProposal::new(
            endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
            mono,
        )
        .unwrap()
        .open_with_controls(card.paired_factory(
            SOURCE_DEVICE,
            AudioPcmDirection::Playback,
            AudioControlOpenMode::ReadWrite,
        )),
    )
    .expect("mono paired session");
    let ids = paired_ids(&session);
    let find = |device| {
        *ids.iter()
            .find(|id| id.name() == SOURCE_MAP && id.device() == device)
            .unwrap()
    };
    let (map, target_map) = (find(SOURCE_DEVICE), find(TARGET_DEVICE));
    let write = |id, positions: Vec<AudioChannelMapPosition>| match session_reply(
        &session,
        R::SetChannelMap {
            id,
            control_subdevice: 0,
            positions,
        },
    ) {
        AudioPcmWorkerReply::ChannelMapWritten { outcome, .. } => outcome,
        other => panic!("map write {other:?}"),
    };
    assert!(matches!(
        write(map, raw(&[CHMAP_FL])),
        Err(hex_toolkit::AudioPcmChannelMapWriteError::Pcm(_))
    ));
    assert!(matches!(
        session_failure(
            &session,
            R::SetChannelMap {
                id: map,
                control_subdevice: 0,
                positions: raw(&[CHMAP_FL, CHMAP_FR]),
            }
        ),
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidChannelMap,
            ..
        }
    ));
    session_reply(&session, R::Prepare);
    let AudioPcmWorkerReply::ChannelMapObserved(Ok(before)) = session_reply(
        &session,
        R::ReadChannelMap {
            id: map,
            control_subdevice: 0,
        },
    ) else {
        panic!("map read");
    };
    assert_eq!(before.positions(), raw(&[CHMAP_MONO, 0]));
    let written = write(map, raw(&[CHMAP_FL])).expect("prepared map write");
    assert_eq!(
        written.positions(),
        raw(&[CHMAP_FL, 0]),
        "the unwritten slot stays UNKNOWN"
    );
    assert_eq!(written.slot_capacity(), CHANNELS);
    assert!(matches!(
        write(target_map, raw(&[CHMAP_FL])),
        Err(hex_toolkit::AudioPcmChannelMapWriteError::Control(
            AudioDeviceError::ChannelMapAssociationMismatch
        ))
    ));
    let AudioPcmWorkerReply::ChannelMapObserved(Ok(after)) = session_reply(
        &session,
        R::ReadChannelMap {
            id: map,
            control_subdevice: 0,
        },
    ) else {
        panic!("map read");
    };
    assert_eq!(after.positions(), raw(&[CHMAP_FL, 0]));
    finish(session);
    assert_clean_process();
}

#[test]
fn session_map_observations_use_the_caller_worker_and_keep_its_typed_failures() {
    let card = card();
    let capture = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    let reader = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::Controls(ids) = device_reply(&reader, AudioDeviceRequest::ListControls)
    else {
        panic!("controls");
    };
    let playback_map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let mismatch = crate::fake_alsa::harness::block_on(capture.observe_channel_map(
        reader.clone(),
        playback_map,
        0,
    ));
    assert!(matches!(
        mismatch,
        Err(hex_toolkit::AudioSessionError::ControlWorker(
            hex_toolkit::AudioDeviceWorkerError::Device(
                AudioDeviceError::ChannelMapAssociationMismatch
            )
        ))
    ));
    let playback = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let open = crate::fake_alsa::harness::block_on(playback.observe_channel_map(
        reader.clone(),
        playback_map,
        0,
    ))
    .expect("configured map");
    assert_eq!(open.positions(), raw(&[CHMAP_FL, CHMAP_FR]));
    playback.request_shutdown();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    assert!(crate::fake_alsa::harness::eventually(|| !pcm.is_open()));
    let observed = crate::fake_alsa::harness::block_on(playback.observe_channel_map(
        reader.clone(),
        playback_map,
        0,
    ))
    .expect("map reads use the caller's worker, not the closed PCM queue");
    assert_eq!(
        observed.positions(),
        raw(&[0, 0]),
        "the closed substream reads UNKNOWN; the cached association is not a live lease"
    );
    assert!(observed.slot_capacity() >= playback.configuration().accepted().channels);
    finish(playback);
    card.disconnect();
    let removed = crate::fake_alsa::harness::block_on(capture.observe_channel_map(
        reader.clone(),
        playback_map,
        0,
    ));
    assert!(matches!(
        removed,
        Err(hex_toolkit::AudioSessionError::ControlWorker(
            hex_toolkit::AudioDeviceWorkerError::Device(AudioDeviceError::Io { .. })
        ))
    ));
    let failed = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let refused =
        crate::fake_alsa::harness::block_on(capture.observe_channel_map(failed, playback_map, 0));
    assert!(matches!(
        refused,
        Err(hex_toolkit::AudioSessionError::ControlSubmission(_)
            | hex_toolkit::AudioSessionError::ControlWorker(
                hex_toolkit::AudioDeviceWorkerError::InitializationFailed(_)
            ))
    ));
    drop(reader);
    finish(capture);
    assert_clean_process();
}
