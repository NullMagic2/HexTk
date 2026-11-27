//! Module: hex_toolkit.tests.verify_hex.h02.control_hw
//! Purpose: Prove read-only ALSA control queries on this machine's control nodes: discovery,
//! card identity, typed metadata, value reads, TLV and dB metadata, enumerated labels, event
//! subscription, channel-map reads and control-side PCM endpoint discovery.
//! Created: 2026-11-18
//! Architecture: Every descriptor is opened ReadOnly; writes and lock changes are attempted only
//! to prove their refusal, which the handle returns before any driver call. No PCM node is
//! opened: PCM discovery uses control-descriptor INFO queries. Scenarios skip when this machine
//! lacks the needed control.

use crate::hex_h02_support::{
    UNREACHABLE_CONTROL_CARD, ask, card_with, control_nodes, find_control, is_mixer,
    open_read_only, skip,
};
use hex_toolkit::{
    AudioControlChannelMap, AudioControlDevice, AudioControlEvent, AudioControlEventRead,
    AudioControlInterface, AudioControlLockAction, AudioControlOpenMode,
    AudioControlPcmAssociation, AudioControlPcmProbe, AudioControlType, AudioControlValues,
    AudioDeviceError, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorkerError,
    AudioPcmDirection, AudioPcmEndpoint, ChannelPosition, MAX_AUDIO_CONTROL_CARD_INDEX,
    MAX_AUDIO_CONTROL_EVENTS,
};

const CONTROL_PROTOCOL_MAJOR: u16 = 2;
const DEVICE_DIRECTORY: &str = "/dev/snd";
const PLAYBACK_MAP_NAME: &str = "Playback Channel Map";
const ERRNO_NOT_FOUND: i32 = 2;

fn values_len(values: &AudioControlValues) -> usize {
    match values {
        AudioControlValues::Boolean(values) => values.len(),
        AudioControlValues::Integer(values) => values.len(),
        AudioControlValues::Enumerated(values) => values.len(),
    }
}

#[test]
fn discovery_lists_sorted_nodes_and_read_only_opens_confirm_card_identity() {
    let nodes = control_nodes();
    let Some(last) = nodes.last() else {
        return skip("any control node");
    };
    let indices: Vec<u32> = nodes.iter().map(|node| node.card_index).collect();
    let mut sorted = indices.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(indices, sorted);
    for node in &nodes {
        assert_eq!(
            node.path,
            std::path::Path::new(DEVICE_DIRECTORY).join(format!("controlC{}", node.card_index))
        );
        let device = open_read_only(node.card_index);
        assert_eq!(device.card_info().card_index, node.card_index);
        assert_eq!(device.protocol().major, CONTROL_PROTOCOL_MAJOR);
        assert!(device.node_metadata().is_ok());
        assert!(!device.events_subscribed());
        assert_eq!(device.event_source().card_index(), node.card_index);
    }
    // Each descriptor lifetime has its own local owner identity.
    let first = open_read_only(last.card_index);
    let second = open_read_only(last.card_index);
    assert!(!first.event_source().same_owner(second.event_source()));
    assert!(first.event_source().same_owner(first.event_source()));
    drop(first);
    assert_eq!(
        open_read_only(last.card_index).card_info(),
        second.card_info()
    );
    assert!(matches!(
        AudioControlDevice::open(UNREACHABLE_CONTROL_CARD, AudioControlOpenMode::ReadOnly),
        Err(AudioDeviceError::InvalidCardIndex)
    ));
    if !indices.contains(&MAX_AUDIO_CONTROL_CARD_INDEX) {
        match AudioControlDevice::open(MAX_AUDIO_CONTROL_CARD_INDEX, AudioControlOpenMode::ReadOnly)
        {
            Err(AudioDeviceError::Io { operation, source }) => {
                assert_eq!(operation, "open control card");
                assert_eq!(source.raw_os_error(), Some(ERRNO_NOT_FOUND));
            }
            other => panic!("expected a missing-node Io error, got {:?}", other.err()),
        }
    }
}

#[test]
fn catalogs_return_owner_scoped_identities_with_typed_metadata() {
    let Some(node) = control_nodes().into_iter().last() else {
        return skip("any control node");
    };
    let mut device = open_read_only(node.card_index);
    let ids = device.list_controls().unwrap();
    assert!(!ids.is_empty());
    for id in &ids {
        assert!(device.event_source().owns(id));
        let info = device.control_info(id).unwrap();
        assert_eq!(info.id(), id);
        assert!(info.value_count() > 0 || info.control_type() == AudioControlType::Bytes);
        assert_eq!(
            info.integer_range().is_some(),
            info.control_type() == AudioControlType::Integer
        );
        assert_eq!(
            info.enumerated_item_count().is_some(),
            info.control_type() == AudioControlType::Enumerated
        );
        if let Some(count) = info.enumerated_item_count() {
            assert!(count > 0);
        }
        if let Some(range) = info.integer_range() {
            assert!(range.minimum <= range.maximum && range.step >= 0);
        }
        assert!(!id.name_bytes().contains(&0));
    }
    // Another descriptor of the same card does not accept these identities.
    let mut other = open_read_only(node.card_index);
    assert!(!other.event_source().owns(&ids[0]));
    assert!(matches!(
        other.control_info(&ids[0]),
        Err(AudioDeviceError::ForeignControl)
    ));
    assert!(matches!(
        other.read_control(&ids[0]),
        Err(AudioDeviceError::ForeignControl)
    ));
    // Caller speaker bindings must match the slot count exactly with unique positions.
    let mixer = ids
        .iter()
        .map(|id| device.control_info(id).unwrap())
        .find(|info| {
            info.id().interface() == AudioControlInterface::Mixer
                && matches!(
                    info.control_type(),
                    AudioControlType::Boolean | AudioControlType::Integer
                )
        });
    if let Some(info) = mixer {
        let positions = [
            ChannelPosition::FrontLeft,
            ChannelPosition::FrontRight,
            ChannelPosition::FrontCenter,
        ];
        let count = info.value_count().min(positions.len());
        if count == info.value_count() {
            let map: AudioControlChannelMap =
                info.bind_channel_positions(&positions[..count]).unwrap();
            assert_eq!(map.control(), info.id());
            assert_eq!(map.slot(positions[0]), Some(0));
        }
        assert!(matches!(
            info.bind_channel_positions(&[]),
            Err(AudioDeviceError::InvalidChannelMap)
        ));
        let duplicate = vec![ChannelPosition::FrontLeft; info.value_count().max(2)];
        assert!(matches!(
            info.bind_channel_positions(&duplicate),
            Err(AudioDeviceError::InvalidChannelMap)
        ));
    }
}

#[test]
fn mixer_reads_return_complete_typed_vectors_and_read_only_handles_refuse_writes() {
    let mut found = 0;
    for kind in [
        AudioControlType::Integer,
        AudioControlType::Boolean,
        AudioControlType::Enumerated,
    ] {
        let Some((mut device, id, info)) = find_control(|info| is_mixer(info, kind)) else {
            continue;
        };
        found += 1;
        let values = device.read_control(&id).unwrap();
        assert_eq!(values_len(&values), info.value_count());
        match (&values, kind) {
            (AudioControlValues::Integer(values), AudioControlType::Integer) => {
                let range = info.integer_range().unwrap();
                assert!(
                    values
                        .iter()
                        .all(|value| (range.minimum..=range.maximum).contains(value))
                );
            }
            (AudioControlValues::Boolean(_), AudioControlType::Boolean) => {}
            (AudioControlValues::Enumerated(values), AudioControlType::Enumerated) => {
                let count = info.enumerated_item_count().unwrap();
                assert!(values.iter().all(|value| *value < count));
            }
            other => panic!("value variant does not match the control type: {other:?}"),
        }
        // Read-only handles refuse writes and lock changes before dispatch.
        assert!(matches!(
            device.write_control(&id, &values),
            Err(AudioDeviceError::NotWritable)
        ));
        assert!(matches!(
            device.change_control_lock(&id, AudioControlLockAction::Acquire),
            Err(AudioDeviceError::NotWritable)
        ));
        assert_eq!(device.read_control(&id).unwrap(), values);
        assert_eq!(device.control_info(&id).unwrap(), info);
    }
    if found == 0 {
        return skip("a readable mixer control");
    }
    // Non-mixer interfaces are unsupported for value reads.
    if let Some((mut device, id, _)) =
        find_control(|info| info.id().interface() == AudioControlInterface::Card)
    {
        assert!(matches!(
            device.read_control(&id),
            Err(AudioDeviceError::UnsupportedControl)
        ));
        assert!(device.read_jack(&id).is_ok() || !id.name_bytes().ends_with(b" Jack"));
    }
}

#[test]
fn tlv_reads_return_bounded_words_that_parse_as_db_metadata() {
    let Some((mut device, id, info)) =
        find_control(|info| is_mixer(info, AudioControlType::Integer) && info.is_tlv_readable())
    else {
        return skip("a TLV-readable integer mixer control");
    };
    let tlv = device.read_control_tlv(&id).unwrap();
    assert_eq!(tlv.control_info(), &info);
    assert!(tlv.words().len() >= 2);
    let metadata = tlv.parse_db_metadata().unwrap();
    assert_eq!(metadata.raw_range(), info.integer_range().unwrap());
    let AudioControlValues::Integer(current) = device.read_control(&id).unwrap() else {
        panic!("integer control read another variant");
    };
    for raw in current {
        assert!(metadata.gain_at(raw).is_ok());
    }
    assert!(matches!(
        tlv.parse_channel_map_metadata(),
        Err(AudioDeviceError::UnsupportedControl)
    ));
    if let Some((mut other, boolean, _)) =
        find_control(|info| is_mixer(info, AudioControlType::Boolean))
    {
        assert!(matches!(
            other.read_control_tlv(&boolean),
            Err(AudioDeviceError::UnsupportedControl)
        ));
    }
    // The control-worker path forwards the same owned TLV words.
    let Some((_, worker, matching)) = card_with(|candidate| {
        is_mixer(candidate, AudioControlType::Integer) && candidate.is_tlv_readable()
    }) else {
        return;
    };
    match ask(
        &worker,
        AudioDeviceRequest::ReadControlTlv(*matching[0].id()),
    ) {
        Ok(AudioDeviceReply::ControlTlv(words)) => {
            assert_eq!(words.control_info(), &matching[0]);
            assert!(words.parse_db_metadata().is_ok());
        }
        other => panic!("expected ControlTlv, got {other:?}"),
    }
}

#[test]
fn enumerated_items_return_owned_labels_for_exact_requested_indices() {
    let Some((mut device, id, info)) =
        find_control(|info| is_mixer(info, AudioControlType::Enumerated))
    else {
        return skip("an enumerated mixer control");
    };
    let count = info.enumerated_item_count().unwrap();
    let mut labels = Vec::new();
    for index in 0..count {
        let item = device.enumerated_item(&id, index).unwrap();
        assert_eq!(item.index(), index);
        assert_eq!(item.control_info(), &info);
        assert!(!item.name_bytes().is_empty() && !item.name_bytes().contains(&0));
        labels.push(item.name().into_owned());
    }
    assert!(matches!(
        device.enumerated_item(&id, count),
        Err(AudioDeviceError::InvalidEnumeratedItem)
    ));
    if let Some((mut other, integer, _)) =
        find_control(|info| is_mixer(info, AudioControlType::Integer))
    {
        assert!(matches!(
            other.enumerated_item(&integer, 0),
            Err(AudioDeviceError::UnsupportedControl)
        ));
    }
    // The worker forwards each choice as one owned reply.
    let Some((_, worker, matching)) =
        card_with(|candidate| is_mixer(candidate, AudioControlType::Enumerated))
    else {
        return;
    };
    let id = *matching[0].id();
    match ask(&worker, AudioDeviceRequest::EnumeratedItem { id, index: 0 }) {
        Ok(AudioDeviceReply::EnumeratedItem(item)) => {
            assert_eq!(item.index(), 0);
            assert_eq!(item.control_info(), &matching[0]);
            assert_eq!(item.name(), labels[0]);
        }
        other => panic!("expected EnumeratedItem, got {other:?}"),
    }
    let too_far = matching[0].enumerated_item_count().unwrap();
    assert!(matches!(
        ask(
            &worker,
            AudioDeviceRequest::EnumeratedItem { id, index: too_far }
        ),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::InvalidEnumeratedItem
        ))
    ));
}

#[test]
fn event_reads_need_an_explicit_subscription_and_a_bounded_record_limit() {
    let Some(node) = control_nodes().into_iter().next() else {
        return skip("any control node");
    };
    let mut device = open_read_only(node.card_index);
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    device.set_events_subscribed(true).unwrap();
    assert!(device.events_subscribed());
    for limit in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        assert!(matches!(
            device.read_events(limit),
            Err(AudioDeviceError::InvalidEventLimit)
        ));
    }
    let source = device.event_source();
    match device.read_events(MAX_AUDIO_CONTROL_EVENTS).unwrap() {
        AudioControlEventRead::WouldBlock => {}
        AudioControlEventRead::Events(events) => {
            assert!(!events.is_empty() && events.len() <= MAX_AUDIO_CONTROL_EVENTS);
            for event in events {
                match event {
                    AudioControlEvent::Element { id, .. } | AudioControlEvent::Removed { id } => {
                        assert!(source.owns(&id));
                    }
                    AudioControlEvent::Unknown { .. } => {}
                }
            }
        }
        other => panic!("unexpected event read on a live node: {other:?}"),
    }
    device.set_events_subscribed(false).unwrap();
    assert!(!device.events_subscribed());
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    // The worker forwards subscription acknowledgements and nonblocking reads as owned replies.
    let worker = crate::hex_h02_support::control_worker(node.card_index);
    assert!(matches!(
        ask(&worker, AudioDeviceRequest::ReadEvents { limit: 1 }),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::EventsNotSubscribed
        ))
    ));
    assert!(matches!(
        ask(&worker, AudioDeviceRequest::SubscribeEvents(true)),
        Ok(AudioDeviceReply::EventsSubscribed(true))
    ));
    assert!(matches!(
        ask(
            &worker,
            AudioDeviceRequest::ReadEvents {
                limit: MAX_AUDIO_CONTROL_EVENTS
            }
        ),
        Ok(AudioDeviceReply::Events(
            AudioControlEventRead::WouldBlock | AudioControlEventRead::Events(_)
        ))
    ));
    assert!(matches!(
        ask(&worker, AudioDeviceRequest::SubscribeEvents(false)),
        Ok(AudioDeviceReply::EventsSubscribed(false))
    ));
}

#[test]
fn channel_map_reads_qualify_the_pcm_association_and_keep_every_native_slot() {
    let Some((mut device, id, info)) = find_control(|info| {
        info.id().interface() == AudioControlInterface::Pcm
            && info.id().name_bytes() == PLAYBACK_MAP_NAME.as_bytes()
            && info.is_readable()
            && info.is_tlv_readable()
    }) else {
        return skip("a playback channel-map control");
    };
    let card_index = device.card_info().card_index;
    let tlv = device.read_channel_map_tlv(&id).unwrap();
    let catalog = tlv.parse_channel_map_metadata().unwrap();
    assert!(
        catalog
            .maps()
            .iter()
            .all(|map| map.channel_count() <= info.value_count())
    );
    let association = AudioControlPcmAssociation {
        endpoint: AudioPcmEndpoint {
            card_index,
            device_index: id.device(),
            direction: AudioPcmDirection::Playback,
        },
        subdevice: id.index(),
        control_subdevice: id.subdevice(),
    };
    let current = device.read_channel_map(&id, association).unwrap();
    assert_eq!(current.association(), association);
    assert_eq!(current.control_info(), &info);
    assert_eq!(
        current.slot_capacity(),
        info.value_count(),
        "tails were trimmed"
    );
    // Each association field must match exactly.
    let mut wrong_direction = association;
    wrong_direction.endpoint.direction = AudioPcmDirection::Capture;
    let mut wrong_device = association;
    wrong_device.endpoint.device_index += 1;
    let mut wrong_subdevice = association;
    wrong_subdevice.control_subdevice += 1;
    for association in [wrong_direction, wrong_device, wrong_subdevice] {
        assert!(matches!(
            device.read_channel_map(&id, association),
            Err(AudioDeviceError::ChannelMapAssociationMismatch)
        ));
    }
    assert!(matches!(
        device.read_control_tlv(&id),
        Err(AudioDeviceError::UnsupportedControl)
    ));
    if let Some((mut other, mixer, _)) =
        find_control(|info| is_mixer(info, AudioControlType::Integer))
    {
        assert!(matches!(
            other.read_channel_map_tlv(&mixer),
            Err(AudioDeviceError::UnsupportedControl)
        ));
    }
    // The worker forwards the TLV and the current map as owned replies.
    let Some((_, worker, matching)) = card_with(|candidate| {
        candidate.id().interface() == AudioControlInterface::Pcm
            && candidate.id().name_bytes() == PLAYBACK_MAP_NAME.as_bytes()
    }) else {
        return;
    };
    let id = *matching[0].id();
    assert!(matches!(
        ask(&worker, AudioDeviceRequest::ReadChannelMapTlv(id)),
        Ok(AudioDeviceReply::ControlTlv(_))
    ));
    let association = AudioControlPcmAssociation {
        endpoint: AudioPcmEndpoint {
            card_index: worker_card(&worker),
            device_index: id.device(),
            direction: AudioPcmDirection::Playback,
        },
        subdevice: id.index(),
        control_subdevice: id.subdevice(),
    };
    match ask(
        &worker,
        AudioDeviceRequest::ReadChannelMap { id, association },
    ) {
        Ok(AudioDeviceReply::CurrentChannelMap(map)) => {
            assert_eq!(map.association(), association);
            assert_eq!(map.slot_capacity(), matching[0].value_count());
        }
        other => panic!("expected CurrentChannelMap, got {other:?}"),
    }
}

fn worker_card(worker: &hex_toolkit::AudioDeviceWorker) -> u32 {
    crate::hex_h02_support::card_info(worker).card_index
}

#[test]
fn pcm_endpoint_discovery_probes_devices_in_order_without_opening_streams() {
    let Some(node) = control_nodes().into_iter().next() else {
        return skip("any control node");
    };
    let mut device = open_read_only(node.card_index);
    let probes = device.list_pcm_endpoints().unwrap();
    let endpoints: Vec<AudioPcmEndpoint> = probes
        .iter()
        .map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => info.info().endpoint,
            AudioControlPcmProbe::Absent { endpoint, .. } => *endpoint,
        })
        .collect();
    for pair in endpoints.chunks(2) {
        assert_eq!(pair.len(), 2, "each device probes both directions");
        assert_eq!(pair[0].direction, AudioPcmDirection::Playback);
        assert_eq!(pair[1].direction, AudioPcmDirection::Capture);
        assert_eq!(pair[0].device_index, pair[1].device_index);
        assert_eq!(pair[0].card_index, node.card_index);
    }
    let devices: Vec<u32> = endpoints
        .iter()
        .step_by(2)
        .map(|item| item.device_index)
        .collect();
    assert!(
        devices.windows(2).all(|pair| pair[0] < pair[1]),
        "devices not ascending"
    );
    for probe in &probes {
        if let AudioControlPcmProbe::Absent { source, .. } = probe {
            assert!(matches!(source, AudioDeviceError::Io { .. }));
        }
    }
    let Some(present) = probes.iter().find_map(|probe| match probe {
        AudioControlPcmProbe::Present(info) => Some(info.clone()),
        AudioControlPcmProbe::Absent { .. } => None,
    }) else {
        return skip("a present PCM direction");
    };
    // The sealed token rechecks the exact subdevice and its raw driver labels.
    let again = device.pcm_endpoint_info(present.id(), 0).unwrap();
    assert_eq!(again.id(), present.id());
    assert_eq!(again.info().endpoint, present.info().endpoint);
    assert!(again.info().subdevices_available <= again.info().subdevices_total);
    let outside = again.info().subdevices_total;
    assert!(device.pcm_endpoint_info(present.id(), outside).is_err());
    let mut other = open_read_only(node.card_index);
    assert!(matches!(
        other.pcm_endpoint_info(present.id(), 0),
        Err(AudioDeviceError::ForeignPcmEndpoint)
    ));
    // The worker forwards the same probes and the selected-subdevice query.
    let worker = crate::hex_h02_support::control_worker(node.card_index);
    let Ok(AudioDeviceReply::PcmEndpoints(forwarded)) =
        ask(&worker, AudioDeviceRequest::ListPcmEndpoints)
    else {
        panic!("ListPcmEndpoints failed");
    };
    assert_eq!(forwarded.len(), probes.len());
    let token = forwarded.iter().find_map(|probe| match probe {
        AudioControlPcmProbe::Present(info) => Some(*info.id()),
        AudioControlPcmProbe::Absent { .. } => None,
    });
    let token = token.unwrap();
    assert!(matches!(
        ask(&worker, AudioDeviceRequest::PcmEndpointInfo { id: token, subdevice: 0 }),
        Ok(AudioDeviceReply::PcmEndpointInfo(info)) if info.id() == &token
    ));
    assert!(matches!(
        ask(
            &worker,
            AudioDeviceRequest::PcmEndpointInfo {
                id: *present.id(),
                subdevice: 0
            }
        ),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::ForeignPcmEndpoint
        ))
    ));
}
