//! Module: hex_toolkit.tests.verify_hex.aa.controls
//! Purpose: Prove ledger semantics of paired control work on the fake card: control helpers,
//! raw Mixer writes and their control-write history, event helpers and conservative cache
//! invalidation, the paired channel-map cache, map writes and the read-only TLV, label and
//! discovery queries that keep every cache and history.
//! Created: 2026-12-04
//! Architecture: A paired playback session with a writable Master mixer, a cached map and a
//! cached status; card gates park one control call so later requests stay queued, and control
//! faults stand in for native failures.

use crate::fake_alsa::abi::{
    CTL_ELEM_INFO, CTL_ELEM_READ, CTL_ELEM_WRITE, CTL_PCM_INFO, CTL_PCM_NEXT_DEVICE,
    CTL_SUBSCRIBE_EVENTS, CTL_TLV_READ,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakeRepeat};
use crate::hex_a3_support::poll_once;
use crate::hex_aa::support::{
    Paired, assert_one_revision, assert_two_revisions, drop_held, failure, has_control_caches,
    hold, last_effect, paired_with_caches, reply, run, same_caches, same_histories, store_status,
};
use crate::hex_b3_support::{
    CHANNELS, CHMAP_FL, CHMAP_FR, EIO, MASTER_VOLUME, SOURCE_DEVICE, SOURCE_MAP, SPEAKER_MODE,
    TARGET_DEVICE, VOLUME_INITIAL, card, control_worker, finish, id_named, paired_ids,
    paired_session, pcm_session, proposal,
};
use hex_toolkit::audio_session::AudioSessionEffect;
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlOpenMode, AudioControlPcmAssociation,
    AudioControlPcmProbe, AudioControlValues, AudioDeviceError, AudioPcmChannelMapWriteError,
    AudioPcmDirection, AudioPcmRejection, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSession,
    AudioSessionPcmFailure, MAX_AUDIO_CONTROL_EVENTS,
};

const NEW_LEVEL: i64 = 44;
const EVENT_LIMIT: usize = 8;
const OTHER_SUBDEVICE: u32 = 1;

fn raw(values: &[i64]) -> Vec<AudioChannelMapPosition> {
    values
        .iter()
        .map(|value| AudioChannelMapPosition::from_raw(*value as u32))
        .collect()
}

fn level(value: i64) -> AudioControlValues {
    AudioControlValues::Integer(vec![value, VOLUME_INITIAL])
}

/// Re-store every control cache of a paired fixture after an invalidating step.
fn restore_caches(fixture: &Paired) {
    let session = &fixture.session;
    let (snapshot, _) = crate::hex_aa::support::bound(session.observe_mixer());
    snapshot.expect("mixer snapshot");
    reply(session, map_read(fixture.map, 0));
    store_status(session);
    assert!(has_control_caches(&session.snapshot()));
}

fn map_read(id: hex_toolkit::AudioControlId, control_subdevice: u32) -> AudioPcmWorkerRequest {
    AudioPcmWorkerRequest::ReadChannelMap {
        id,
        control_subdevice,
    }
}

#[test]
fn control_helpers_forward_original_replies_at_exact_owner_revisions() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let mut info = session.read_control_info(fixture.volume);
    let AudioPcmWorkerReply::ControlInfo { id, outcome } = block_on(&mut info).unwrap() else {
        panic!("info reply");
    };
    assert_eq!(
        (id, outcome.unwrap().id()),
        (fixture.volume, &fixture.volume)
    );
    let report = info.report().unwrap();
    assert_one_revision(report, before.revision.get());
    assert!(same_caches(&report.snapshot, &before) && same_histories(&report.snapshot, &before));
    let mut write = session.write_mixer_control(fixture.volume, level(NEW_LEVEL));
    let AudioPcmWorkerReply::MixerControlWritten {
        id,
        requested,
        outcome,
    } = block_on(&mut write).unwrap()
    else {
        panic!("write reply");
    };
    assert_eq!((id, &requested), (fixture.volume, &level(NEW_LEVEL)));
    assert_eq!(
        outcome.unwrap(),
        level(NEW_LEVEL),
        "the native readback is untouched"
    );
    let report = write.report().unwrap();
    assert_two_revisions(report, before.revision.get() + 1);
    assert_eq!(report.snapshot.owner, session.owner());
    assert_eq!(
        fixture.card.values(MASTER_VOLUME),
        [NEW_LEVEL, VOLUME_INITIAL]
    );

    let mut refused = session.write_mixer_control(fixture.map, level(NEW_LEVEL));
    let Err(AudioSessionPcmFailure::Preflight { request, reason }) = block_on(&mut refused) else {
        panic!("interface refusal");
    };
    assert!(matches!(
        reason,
        AudioPcmRejection::UnsupportedControlInterface
    ));
    assert!(matches!(
        request,
        AudioPcmWorkerRequest::WriteMixerControl { id, values } if id == fixture.map && values == level(NEW_LEVEL)
    ));
    assert_eq!(refused.report().unwrap().pending, None);
    let only = pcm_session(
        &fixture.card,
        proposal(SOURCE_DEVICE, AudioPcmDirection::Capture),
    );
    let mut unavailable = only.read_control_info(fixture.volume);
    assert!(matches!(
        block_on(&mut unavailable),
        Err(AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::ControlsUnavailable,
            ..
        })
    ));
    finish(only);

    let current = session.revision();
    drop(session.write_mixer_control(fixture.volume, level(VOLUME_INITIAL)));
    assert_eq!(
        session.revision(),
        current,
        "an unpolled helper does nothing"
    );
    drop_held(
        session,
        fixture.card.gate(CTL_ELEM_WRITE, 0),
        AudioPcmWorkerRequest::WriteMixerControl {
            id: fixture.volume,
            values: level(VOLUME_INITIAL),
        },
    );
    let history = session.snapshot().control_write_effects;
    assert_eq!(last_effect(&history), Some(AudioSessionEffect::Lost));
    drop((info, write, refused, unavailable));
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn accepted_raw_writes_invalidate_mixer_map_and_status_with_a_separate_control_effect() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let gate = fixture.card.gate(CTL_ELEM_WRITE, 0);
    let mut write = session.write_mixer_control(fixture.volume, level(NEW_LEVEL));
    hold(&mut write, &gate);
    let pending = session.snapshot();
    assert_eq!(pending.pending_operations, 1);
    assert_eq!(pending.revision.get(), before.revision.get() + 1);
    assert!(pending.mixer.is_none() && pending.channel_map.is_none() && pending.status.is_none());
    gate.release();
    assert!(block_on(&mut write).is_ok());
    let report = write.report().unwrap();
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    let snapshot = &report.snapshot;
    assert!(snapshot.mixer.is_none() && snapshot.channel_map.is_none());
    assert!(
        snapshot.status.is_none(),
        "no refresh is inferred after the write"
    );
    assert_eq!(
        last_effect(&snapshot.control_write_effects),
        Some(AudioSessionEffect::Acknowledged)
    );
    assert_eq!(snapshot.pcm_effects, before.pcm_effects);
    assert_eq!(snapshot.mixer_effects, before.mixer_effects);
    assert_eq!(snapshot.map_write_effects, before.map_write_effects);

    restore_caches(&fixture);
    let stored = session.snapshot();
    let (_, read) = reply(session, AudioPcmWorkerRequest::ReadControl(fixture.volume));
    assert_one_revision(&read, stored.revision.get());
    assert!(
        same_caches(&read.snapshot, &stored),
        "read-only queries keep PCM knowledge"
    );

    fixture
        .card
        .inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    let mut failing = session.write_mixer_control(fixture.volume, level(VOLUME_INITIAL));
    let AudioPcmWorkerReply::MixerControlWritten { outcome, .. } = block_on(&mut failing).unwrap()
    else {
        panic!("write reply");
    };
    assert!(outcome.is_err(), "the original native failure is kept");
    let report = failing.report().unwrap();
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    assert!(!has_control_caches(&report.snapshot));
    restore_caches(&fixture);
    drop_held(
        session,
        fixture.card.gate(CTL_ELEM_WRITE, 0),
        AudioPcmWorkerRequest::WriteMixerControl {
            id: fixture.volume,
            values: level(VOLUME_INITIAL),
        },
    );
    let after = session.snapshot();
    assert!(after.mixer.is_none() && after.channel_map.is_none() && after.status.is_none());
    assert_eq!(
        last_effect(&after.control_write_effects),
        Some(AudioSessionEffect::Lost)
    );
    assert!(after.control_write_effects.is_uncertain());
    drop((write, failing));
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn proven_unexecuted_control_writes_restore_qualified_caches_and_keep_histories() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let gate = fixture.card.gate(CTL_ELEM_READ, 0);
    let mut read = session.pcm_operation(AudioPcmWorkerRequest::ReadControl(fixture.volume));
    hold(&mut read, &gate);
    let mut write = session.write_mixer_control(fixture.volume, level(NEW_LEVEL));
    assert!(poll_once(&mut write).is_pending());
    assert!(!has_control_caches(&session.snapshot()));
    assert!(write.cancel());
    assert!(block_on(&mut write).is_err());
    let report = write.report().unwrap().clone();
    assert!(report.nondispatch_proven && report.effect.is_none());
    let restored = &report.snapshot;
    assert!(has_control_caches(restored));
    assert_eq!(
        restored.mixer.as_ref().unwrap().value,
        before.mixer.as_ref().unwrap().value
    );
    assert_eq!(restored.mixer.as_ref().unwrap().revision, report.terminal);
    assert_eq!(
        restored.channel_map.as_ref().unwrap().revision,
        report.terminal
    );
    assert!(
        same_histories(restored, &before),
        "no control-write effect is recorded"
    );
    gate.release();
    assert!(block_on(&mut read).is_ok());
    assert_eq!(
        fixture.card.values(MASTER_VOLUME),
        [VOLUME_INITIAL, VOLUME_INITIAL]
    );

    let stored = session.snapshot();
    let (refused, report) = failure(
        session,
        AudioPcmWorkerRequest::WriteMixerControl {
            id: fixture.volume,
            values: AudioControlValues::Integer(Vec::new()),
        },
    );
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidControlValues,
            ..
        }
    ));
    assert_one_revision(&report, stored.revision.get());
    assert!(same_caches(&report.snapshot, &stored));

    session.request_shutdown();
    let (closed, report) = failure(
        session,
        AudioPcmWorkerRequest::WriteMixerControl {
            id: fixture.volume,
            values: level(NEW_LEVEL),
        },
    );
    let AudioSessionPcmFailure::Submission(source) = closed else {
        panic!("closed admission");
    };
    assert!(matches!(source.reason(), AudioPcmRejection::Closed));
    assert!(report.nondispatch_proven);
    assert!(
        has_control_caches(&report.snapshot),
        "a closed queue restores the caches"
    );
    assert!(same_histories(&report.snapshot, &before));
    drop((read, write));
    let worker = fixture.session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}

#[test]
fn event_helpers_forward_subscription_acknowledgments_and_raw_reports() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.revision();
    let mut subscribe = session.subscribe_events(true);
    assert!(matches!(
        block_on(&mut subscribe).unwrap(),
        AudioPcmWorkerReply::EventsSubscribed {
            requested: true,
            outcome: Ok(true)
        }
    ));
    assert_two_revisions(subscribe.report().unwrap(), before.get());
    fixture
        .card
        .set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    let mut events = session.read_events(EVENT_LIMIT);
    let AudioPcmWorkerReply::EventsRead { limit, outcome } = block_on(&mut events).unwrap() else {
        panic!("event reply");
    };
    assert_eq!(limit, EVENT_LIMIT);
    let report = outcome.expect("raw event report");
    assert!(!format!("{report:?}").is_empty());
    assert_two_revisions(events.report().unwrap(), before.get() + 2);
    for limit in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        let mut refused = session.read_events(limit);
        let Err(AudioSessionPcmFailure::Preflight { request, reason }) = block_on(&mut refused)
        else {
            panic!("limit refusal");
        };
        assert!(matches!(reason, AudioPcmRejection::InvalidEventLimit));
        assert!(
            matches!(request, AudioPcmWorkerRequest::ReadEvents { limit: echoed } if echoed == limit)
        );
        assert_eq!(refused.report().unwrap().pending, None);
    }
    let current = session.revision();
    drop(session.read_events(EVENT_LIMIT));
    drop(session.subscribe_events(false));
    assert_eq!(session.revision(), current);
    let only = pcm_session(
        &fixture.card,
        proposal(SOURCE_DEVICE, AudioPcmDirection::Capture),
    );
    let (refused, _) = failure(&only, AudioPcmWorkerRequest::SubscribeEvents(true));
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::ControlsUnavailable,
            ..
        }
    ));
    finish(only);
    drop((subscribe, events));
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn admitted_event_work_invalidates_mixer_map_and_status_but_keeps_pcm_effects() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let mut events = session.read_events(EVENT_LIMIT);
    assert!(block_on(&mut events).is_ok());
    let report = events.report().unwrap();
    assert!(report.snapshot.mixer.is_none() && report.snapshot.channel_map.is_none());
    assert!(
        report.snapshot.status.is_none(),
        "even an empty report retires the caches"
    );
    assert!(same_histories(&report.snapshot, &before));

    restore_caches(&fixture);
    fixture.card.inject(
        CTL_SUBSCRIBE_EVENTS,
        FakeFault::Errno(EIO),
        FakeRepeat::Once,
    );
    let (subscribed, report) = reply(session, AudioPcmWorkerRequest::SubscribeEvents(true));
    let failed = match subscribed {
        AudioPcmWorkerReply::EventsSubscribed { outcome, .. } => outcome.is_err(),
        other => panic!("subscription reply {other:?}"),
    };
    assert!(failed, "the subscription error is forwarded");
    assert!(!has_control_caches(&report.snapshot));

    restore_caches(&fixture);
    let stored = session.snapshot();
    let gate = fixture.card.gate(CTL_ELEM_READ, 0);
    let mut read = session.pcm_operation(AudioPcmWorkerRequest::ReadControl(fixture.volume));
    hold(&mut read, &gate);
    let mut queued = session.read_events(EVENT_LIMIT);
    assert!(poll_once(&mut queued).is_pending());
    assert!(queued.cancel());
    assert!(block_on(&mut queued).is_err());
    let restored = queued.report().unwrap();
    assert!(restored.nondispatch_proven && has_control_caches(&restored.snapshot));
    assert_eq!(
        restored.snapshot.status.as_ref().unwrap().value,
        stored.status.as_ref().unwrap().value
    );
    gate.release();
    assert!(block_on(&mut read).is_ok());

    restore_caches(&fixture);
    drop_held(
        session,
        fixture.card.gate(CTL_SUBSCRIBE_EVENTS, 0),
        AudioPcmWorkerRequest::SubscribeEvents(true),
    );
    let after = session.snapshot();
    assert!(!has_control_caches(&after) && after.mixer.is_none());
    assert!(
        same_histories(&after, &before),
        "event work records no effect"
    );
    drop((events, read, queued));
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn paired_map_refresh_uses_the_session_worker_and_caches_the_genuine_reply() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let mut refresh = session.refresh_channel_map(fixture.map, 0);
    let AudioPcmWorkerReply::ChannelMapObserved(Ok(observed)) = block_on(&mut refresh).unwrap()
    else {
        panic!("map reply");
    };
    let report = refresh.report().unwrap();
    assert_two_revisions(report, before.revision.get());
    let cached = report.snapshot.channel_map.clone().expect("cached map");
    assert_eq!((cached.value, cached.revision), (observed, report.terminal));
    assert_eq!(
        fixture.card.clients(),
        1,
        "the session's own control descriptor"
    );
    let (generic, report) = reply(session, map_read(fixture.map, 0));
    assert!(matches!(
        generic,
        AudioPcmWorkerReply::ChannelMapObserved(Ok(_))
    ));
    assert!(
        report.snapshot.channel_map.is_some(),
        "the generic read path shares the cache"
    );

    let (mismatch, report) = reply(session, map_read(fixture.map, OTHER_SUBDEVICE));
    assert!(matches!(
        mismatch,
        AudioPcmWorkerReply::ChannelMapObserved(Err(
            AudioDeviceError::ChannelMapAssociationMismatch
        ))
    ));
    assert!(
        report.snapshot.channel_map.is_none(),
        "a refused read leaves no observation"
    );
    assert!(report.snapshot.status.is_some() && report.snapshot.mixer.is_some());

    let current = session.revision();
    drop(session.refresh_channel_map(fixture.map, 0));
    assert_eq!(session.revision(), current);
    reply(session, map_read(fixture.map, 0));
    drop_held(
        session,
        fixture.card.gate(CTL_ELEM_READ, 0),
        map_read(fixture.map, 0),
    );
    let after = session.snapshot();
    assert!(after.channel_map.is_none() && after.status.is_some());
    drop(refresh);
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn map_cache_accepts_only_owner_sealed_exactly_associated_untrimmed_maps() {
    let card = card();
    let fixture = paired_with_caches(card.clone());
    let session = &fixture.session;
    let cached = session.snapshot().channel_map.expect("cached map").value;
    let association = AudioControlPcmAssociation::from_pcm_info(session.configuration().info(), 0);
    assert_eq!(cached.association(), association);
    assert_eq!(cached.control_info().id(), &fixture.map);
    assert!(
        session
            .configuration()
            .control_event_source()
            .unwrap()
            .owns(cached.control_info().id())
    );
    assert_eq!(cached.positions(), raw(&[CHMAP_FL, CHMAP_FR]));
    assert!(cached.slot_capacity() >= session.configuration().accepted().channels);

    let ids = paired_ids(session);
    let target = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == TARGET_DEVICE)
        .unwrap();
    let (_, report) = reply(session, map_read(target, 0));
    assert!(
        report.snapshot.channel_map.is_none(),
        "another endpoint's map is never cached"
    );
    reply(session, map_read(fixture.map, 0));
    let stored = session.snapshot();
    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let mut observe = session.observe_channel_map(worker, fixture.map, 0);
    let _ = block_on(&mut observe);
    assert!(
        observe.report().is_none(),
        "the separate-descriptor path is not versioned"
    );
    let after = session.snapshot();
    assert_eq!(
        after.channel_map, stored.channel_map,
        "the separate path keeps its own way"
    );
    assert_eq!(after.revision, stored.revision);

    let mut mono = crate::hex_b3_support::request(hex_toolkit::AudioPcmFormat::Signed16Le);
    mono.positions = vec![hex_toolkit::ChannelPosition::FrontCenter];
    let factory = card.paired_factory(
        SOURCE_DEVICE,
        AudioPcmDirection::Playback,
        AudioControlOpenMode::ReadWrite,
    );
    finish(fixture.session);
    let mono_session = block_on(
        hex_toolkit::AudioSessionProposal::new(
            crate::hex_b3_support::endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
            mono,
        )
        .unwrap()
        .open_with_controls(factory),
    )
    .expect("mono paired session");
    let map = id_named(&paired_ids(&mono_session), SOURCE_MAP);
    reply(&mono_session, AudioPcmWorkerRequest::Prepare);
    let (_, report) = reply(&mono_session, map_read(map, 0));
    let untrimmed = report
        .snapshot
        .channel_map
        .expect("qualified mono map")
        .value;
    assert_eq!(
        untrimmed.slot_capacity(),
        CHANNELS,
        "unknown tails are kept"
    );
    assert_eq!(untrimmed.positions()[1..], raw(&[0]));
    finish(mono_session);
    let only = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let (refused, report) = failure(&only, map_read(map, 0));
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert!(report.snapshot.channel_map.is_none());
    finish(only);
    assert_clean_process();
}

#[test]
fn map_refresh_takes_only_the_map_and_restores_it_on_proven_nondispatch() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let gate = fixture.card.gate(CTL_ELEM_READ, 0);
    let mut read = session.pcm_operation(AudioPcmWorkerRequest::ReadControl(fixture.volume));
    hold(&mut read, &gate);
    let mut refresh = session.refresh_channel_map(fixture.map, 0);
    assert!(poll_once(&mut refresh).is_pending());
    let pending = session.snapshot();
    assert!(pending.channel_map.is_none(), "only the prior map is taken");
    assert_eq!(pending.status, before.status);
    assert_eq!(pending.mixer, before.mixer);
    assert!(refresh.cancel());
    assert!(block_on(&mut refresh).is_err());
    let report = refresh.report().unwrap();
    let restored = report.snapshot.channel_map.clone().expect("restored map");
    assert_eq!(restored.value, before.channel_map.as_ref().unwrap().value);
    assert_eq!(restored.revision, report.terminal);
    gate.release();
    assert!(block_on(&mut read).is_ok());

    let stored = session.snapshot();
    fixture
        .card
        .inject(CTL_ELEM_READ, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (result, report) = run(session, map_read(fixture.map, 0));
    match result {
        Ok(AudioPcmWorkerReply::ChannelMapObserved(outcome)) => assert!(outcome.is_err()),
        Err(AudioSessionPcmFailure::Worker(_)) => {}
        other => panic!("map failure {other:?}"),
    }
    assert!(report.snapshot.channel_map.is_none());
    assert_eq!(report.snapshot.status, stored.status);
    assert_eq!(report.snapshot.mixer, stored.mixer);
    assert!(
        same_histories(&report.snapshot, &stored),
        "recorded PCM effects stay"
    );
    reply(session, map_read(fixture.map, 0));
    drop_held(
        session,
        fixture.card.gate(CTL_ELEM_READ, 0),
        map_read(fixture.map, 0),
    );
    let after = session.snapshot();
    assert!(after.channel_map.is_none() && after.mixer.is_some() && after.status.is_some());
    assert_eq!(session.declared_positions().len(), CHANNELS);
    drop((read, refresh));
    finish(fixture.session);
    assert_clean_process();
}

fn map_write(id: hex_toolkit::AudioControlId, positions: &[i64]) -> AudioPcmWorkerRequest {
    AudioPcmWorkerRequest::SetChannelMap {
        id,
        control_subdevice: 0,
        positions: raw(positions),
    }
}

#[test]
fn map_request_identity_separates_read_only_queries_from_potential_writes() {
    let card = card();
    let session = paired_session(&card);
    let map = id_named(&paired_ids(&session), SOURCE_MAP);
    store_status(&session);
    let before = session.snapshot();
    let (written, report) = reply(&session, map_write(map, &[CHMAP_FL, CHMAP_FR]));
    assert!(matches!(
        written,
        AudioPcmWorkerReply::ChannelMapWritten {
            outcome: Err(AudioPcmChannelMapWriteError::Pcm(_)),
            ..
        }
    ));
    assert_two_revisions(&report, before.revision.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::NotAttempted));
    assert!(report.snapshot.status.is_none(), "taken before admission");
    assert!(!report.snapshot.map_write_effects.is_uncertain());
    let (refused, report) = failure(&session, map_write(map, &[CHMAP_FL]));
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::InvalidChannelMap,
            ..
        }
    ));
    assert_eq!(report.pending, None);

    reply(&session, AudioPcmWorkerRequest::Prepare);
    reply(&session, map_read(map, 0));
    let stored = store_status(&session).snapshot;
    let (_, report) = reply(&session, AudioPcmWorkerRequest::ReadChannelMapTlv(map));
    assert_one_revision(&report, stored.revision.get());
    assert!(same_caches(&report.snapshot, &stored));
    let gate = card.gate(CTL_ELEM_WRITE, 0);
    let mut write = session.pcm_operation(map_write(map, &[CHMAP_FR, CHMAP_FL]));
    hold(&mut write, &gate);
    let pending = session.snapshot();
    assert!(pending.channel_map.is_none() && pending.status.is_none());
    assert_eq!(pending.pending_operations, 1);
    drop(write);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let after = session.snapshot();
    assert_eq!(
        last_effect(&after.map_write_effects),
        Some(AudioSessionEffect::Lost)
    );
    assert_eq!(after.control_write_effects, stored.control_write_effects);
    assert_eq!(after.pcm_effects, stored.pcm_effects);
    finish(session);
    assert_clean_process();
}

#[test]
fn map_write_uncertainty_needs_an_attempted_unacknowledged_or_differing_outcome() {
    let card = card();
    let session = paired_session(&card);
    let map = id_named(&paired_ids(&session), SOURCE_MAP);
    reply(&session, AudioPcmWorkerRequest::Prepare);
    let stored = store_status(&session);
    let (written, report) = reply(&session, map_write(map, &[CHMAP_FR, CHMAP_FL]));
    let AudioPcmWorkerReply::ChannelMapWritten {
        positions, outcome, ..
    } = written
    else {
        panic!("map write");
    };
    assert_eq!(
        positions,
        raw(&[CHMAP_FR, CHMAP_FL]),
        "the request storage returns"
    );
    assert_eq!(outcome.unwrap().positions(), raw(&[CHMAP_FR, CHMAP_FL]));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert!(
        report.snapshot.status.is_none(),
        "prewrite status is not postwrite evidence"
    );
    assert_eq!(session.declared_positions(), crate::hex_b3_support::STEREO);

    card.inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (written, report) = reply(&session, map_write(map, &[CHMAP_FL, CHMAP_FR]));
    assert!(matches!(
        written,
        AudioPcmWorkerReply::ChannelMapWritten {
            outcome: Err(AudioPcmChannelMapWriteError::Control(_)),
            ..
        }
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    let uncertain = report.snapshot.map_write_effects.first_uncertain;
    assert!(uncertain.is_some());
    let (_, report) = reply(&session, map_write(map, &[CHMAP_FL, CHMAP_FR]));
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert_eq!(report.snapshot.map_write_effects.first_uncertain, uncertain);

    session.request_shutdown();
    let (closed, report) = failure(&session, map_write(map, &[CHMAP_FL, CHMAP_FR]));
    assert!(matches!(closed, AudioSessionPcmFailure::Submission(_)));
    assert!(report.nondispatch_proven && report.effect.is_none());
    assert_eq!(
        report.snapshot.map_write_effects.last,
        session.snapshot().map_write_effects.last
    );
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}

/// A read-only paired query keeps every cache and history through success, native failure,
/// refusal and a drop while its native call is parked.
fn read_only_query(
    request: impl Fn(&Paired) -> AudioPcmWorkerRequest,
    fault: u32,
    check: impl Fn(&AudioPcmWorkerReply),
) {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    reply(
        session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; crate::hex_b3_support::PERIOD * CHANNELS]),
    );
    let mut requests: Vec<AudioPcmWorkerRequest> = (0..4).map(|_| request(&fixture)).collect();
    store_status(session);
    let before = session.snapshot();
    let (answer, report) = reply(session, requests.remove(0));
    check(&answer);
    assert_one_revision(&report, before.revision.get());
    assert!(same_caches(&report.snapshot, &before));
    assert!(same_histories(&report.snapshot, &before));
    fixture
        .card
        .inject(fault, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (_, report) = run(session, requests.remove(0));
    assert_one_revision(&report, before.revision.get() + 1);
    assert!(
        same_caches(&report.snapshot, &before),
        "a native failure keeps the caches"
    );
    assert!(same_histories(&report.snapshot, &before));
    drop_held(session, fixture.card.gate(fault, 0), requests.remove(0));
    let after = session.snapshot();
    assert_eq!(after.revision.get(), before.revision.get() + 3);
    assert!(same_caches(&after, &before) && same_histories(&after, &before));
    let only = pcm_session(
        &fixture.card,
        proposal(SOURCE_DEVICE, AudioPcmDirection::Capture),
    );
    let (refused, report) = failure(&only, requests.remove(0));
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Preflight {
            reason: AudioPcmRejection::ControlsUnavailable,
            ..
        }
    ));
    assert_eq!(report.pending, None);
    finish(only);
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn paired_available_map_tlvs_keep_caches_and_histories_without_caching_the_catalog() {
    read_only_query(
        |fixture| AudioPcmWorkerRequest::ReadChannelMapTlv(fixture.map),
        CTL_TLV_READ,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::ChannelMapTlv { outcome: Ok(_), .. }
            ))
        },
    );
}

#[test]
fn paired_control_tlvs_keep_caches_and_histories_through_failure_and_drop() {
    read_only_query(
        |fixture| AudioPcmWorkerRequest::ReadControlTlv(fixture.volume),
        CTL_TLV_READ,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::ControlTlv { outcome: Ok(_), .. }
            ))
        },
    );
}

#[test]
fn associated_map_tlvs_keep_caches_and_independent_histories() {
    read_only_query(
        |fixture| AudioPcmWorkerRequest::ReadAssociatedChannelMapTlv {
            id: fixture.map,
            control_subdevice: 0,
        },
        CTL_TLV_READ,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::AssociatedChannelMapTlv { outcome: Ok(_), .. }
            ))
        },
    );
}

#[test]
fn enumerated_item_reads_keep_caches_and_refuse_pcm_only_sessions_before_admission() {
    read_only_query(
        |fixture| AudioPcmWorkerRequest::EnumeratedItem {
            id: id_named(&paired_ids(&fixture.session), SPEAKER_MODE),
            index: 1,
        },
        CTL_ELEM_INFO,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::EnumeratedItem { index: 1, outcome: Ok(item), .. }
                    if item.name() == crate::hex_b3_support::SPEAKER_ITEMS[1]
            ))
        },
    );
}

fn first_token(session: &AudioSession) -> hex_toolkit::AudioControlPcmEndpointId {
    let AudioPcmWorkerReply::PcmEndpoints { outcome, .. } =
        crate::hex_b3_support::session_reply(session, AudioPcmWorkerRequest::ListPcmEndpoints)
    else {
        panic!("endpoints");
    };
    outcome
        .unwrap()
        .iter()
        .find_map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => Some(*info.id()),
            AudioControlPcmProbe::Absent { .. } => None,
        })
        .expect("a present endpoint")
}

#[test]
fn discovery_and_revalidation_keep_every_cache_and_history() {
    read_only_query(
        |_| AudioPcmWorkerRequest::ListPcmEndpoints,
        CTL_PCM_NEXT_DEVICE,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::PcmEndpoints { outcome: Ok(_), .. }
            ))
        },
    );
    read_only_query(
        |fixture| AudioPcmWorkerRequest::PcmEndpointInfo {
            id: first_token(&fixture.session),
            subdevice: 0,
        },
        CTL_PCM_INFO,
        |answer| {
            assert!(matches!(
                answer,
                AudioPcmWorkerReply::PcmEndpointInfo { outcome: Ok(_), .. }
            ))
        },
    );
}
