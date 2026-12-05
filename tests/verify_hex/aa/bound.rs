//! Module: hex_toolkit.tests.verify_hex.aa.bound
//! Purpose: Prove ledger semantics of bound mixer and route work on the fake card: pending
//! snapshot invalidation and prefix outcomes of mixer applies, attachment replacement at one
//! terminal revision, separate mixer and route histories, route observation caching and the
//! route baseline taint captured in session snapshots.
//! Created: 2026-12-04
//! Architecture: Paired playback sessions on fake device 0 attach the Master mixer and the
//! speaker or line selectors on the session worker; card gates park one control call and
//! control faults stand in for failed native writes.

use crate::fake_alsa::abi::{CTL_ELEM_INFO, CTL_ELEM_WRITE};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakeRepeat, call_names};
use crate::hex_aa::support::{
    bound, hold_bound, last_effect, paired_with_caches, reply, same_caches, same_histories,
    store_status,
};
use crate::hex_b3_support::{
    CHANNELS, EIO, LINE_MODE, MASTER_SWITCH, MASTER_VOLUME, SOURCE_DEVICE, SPEAKER_MODE,
    VOLUME_INITIAL, card, finish, paired_card, paired_info, paired_session, pcm_session, proposal,
    route_binding, switch_binding, volume_binding,
};
use hex_toolkit::audio_session::AudioSessionEffect;
use hex_toolkit::{
    AudioPcmDirection, AudioPcmState, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSession,
    AudioSessionError, ChannelPosition, NativeMixerGain, NativeMixerUpdate, NativeRouteBinding,
    NativeRouteChoice, SoundMode,
};

const NEW_LEVEL: i64 = 31;
const EVENT_LIMIT: usize = 8;

fn gain(position: ChannelPosition, raw: i64) -> NativeMixerUpdate {
    NativeMixerUpdate {
        position,
        gain: Some(NativeMixerGain::RawStep(raw)),
        muted: None,
    }
}

fn attach_routes(session: &AudioSession, name: &str, slot: usize, writable: bool) {
    let binding = route_binding(paired_info(session, name), slot);
    let (attached, report) =
        bound(session.attach_paired_routes(paired_card(session), binding, writable));
    attached.expect("paired routes");
    assert_eq!(
        report.pending, None,
        "attachment reserves no pending revision"
    );
}

#[test]
fn mixer_applies_take_the_snapshot_before_dispatch_and_keep_prefix_outcomes() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    let before = session.snapshot();
    let (applied, report) =
        bound(session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)]));
    assert_eq!(applied.expect("apply").confirmed.len(), 1);
    assert_eq!(
        report.pending.map(|revision| revision.get()),
        Some(before.revision.get() + 1)
    );
    assert_eq!(report.terminal.get(), before.revision.get() + 2);
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert!(
        report.snapshot.mixer.is_none(),
        "no refresh is inferred after a write"
    );
    assert_eq!(
        report.snapshot.status, before.status,
        "mixer writes keep PCM knowledge"
    );

    let (_, _) = bound(session.observe_mixer());
    let gate = fixture.card.gate(CTL_ELEM_WRITE, 1);
    let mut apply = session.apply_mixer(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::RawStep(VOLUME_INITIAL)),
        muted: Some(true),
    }]);
    hold_bound(&mut apply, &gate);
    let pending = session.snapshot();
    assert!(pending.mixer.is_none() && pending.pending_operations == 1);
    fixture
        .card
        .inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    gate.release();
    let Err(AudioSessionError::Mixer(failure)) = block_on(&mut apply) else {
        panic!("partial apply");
    };
    assert_eq!(failure.confirmed.len(), 1, "the confirmed prefix is kept");
    assert!(failure.indeterminate.is_some());
    let report = apply.report().unwrap();
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    let history = report.snapshot.mixer_effects;
    assert!(history.is_uncertain());
    assert_eq!(
        report.snapshot.control_write_effects,
        before.control_write_effects
    );
    assert_eq!(report.snapshot.pcm_effects, before.pcm_effects);

    bound(session.observe_mixer()).0.expect("snapshot");
    let stored = session.snapshot();
    for updates in [
        Vec::new(),
        vec![gain(ChannelPosition::FrontCenter, NEW_LEVEL)],
    ] {
        let (refused, report) = bound(session.apply_mixer(updates));
        assert!(matches!(
            refused,
            Err(AudioSessionError::InvalidMixerUpdates)
        ));
        assert_eq!(report.pending, None, "refusals precede admission");
        assert!(same_caches(&report.snapshot, &stored));
    }
    let gate = fixture.card.gate(CTL_ELEM_WRITE, 0);
    let mut dropped = session.apply_mixer(vec![gain(ChannelPosition::FrontRight, NEW_LEVEL)]);
    hold_bound(&mut dropped, &gate);
    drop(dropped);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let after = session.snapshot();
    assert_eq!(
        last_effect(&after.mixer_effects),
        Some(AudioSessionEffect::Lost)
    );
    assert_eq!(after.mixer_effects.first_uncertain, history.first_uncertain);
    assert_eq!(after.pending_operations, 0);
    drop(apply);
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn guarded_attachment_replaces_the_mixer_cache_at_one_terminal_revision() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    bound(session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)]))
        .0
        .unwrap();
    bound(session.observe_mixer()).0.unwrap();
    let before = session.snapshot();
    assert!(before.mixer.is_some());
    let bindings = vec![
        volume_binding(paired_info(session, MASTER_VOLUME)),
        switch_binding(paired_info(session, MASTER_SWITCH)),
    ];
    let attached_at = session.revision();
    let (attached, report) =
        bound(session.attach_paired_mixer(paired_card(session), bindings.clone(), false));
    attached.expect("read-only attachment");
    assert_eq!(report.pending, None);
    assert!(report.terminal.get() > attached_at.get());
    assert!(
        report.snapshot.mixer.is_none(),
        "the old attachment's snapshot is retired"
    );
    assert!(
        same_histories(&report.snapshot, &before),
        "histories are not changed"
    );
    assert_eq!(report.snapshot.status, before.status);

    let identity = paired_card(session);
    bound(session.observe_mixer()).0.unwrap();
    let stored = session.snapshot();
    let (refused, report) = bound(session.attach_paired_mixer(identity, Vec::new(), true));
    assert!(matches!(
        refused,
        Err(AudioSessionError::InvalidMixerBinding)
    ));
    assert_eq!(report.terminal.get(), stored.revision.get() + 1);
    assert!(
        same_caches(&report.snapshot, &stored),
        "a refused attachment keeps the cache"
    );
    let only = pcm_session(
        &fixture.card,
        proposal(SOURCE_DEVICE, AudioPcmDirection::Capture),
    );
    let (refused, _) =
        bound(only.attach_paired_mixer(paired_card(session), bindings.clone(), false));
    assert!(matches!(
        refused,
        Err(AudioSessionError::InvalidMixerBinding)
    ));
    finish(only);

    let gate = fixture.card.gate(CTL_ELEM_INFO, 0);
    let mut attach = session.attach_paired_mixer(paired_card(session), bindings, true);
    hold_bound(&mut attach, &gate);
    drop(attach);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let after = session.snapshot();
    assert_eq!(
        after.mixer, stored.mixer,
        "a dropped attachment replaces nothing"
    );
    assert!(same_histories(&after, &stored));
    let (refused, _) =
        bound(session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)]));
    assert!(refused.is_err(), "the read-only attachment is still bound");
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn writable_applies_keep_mixer_history_apart_from_raw_control_and_pcm_effects() {
    let fixture = paired_with_caches(card());
    let session = &fixture.session;
    reply(
        session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; crate::hex_b3_support::PERIOD * CHANNELS]),
    );
    let before = session.snapshot();
    let (applied, report) =
        bound(session.apply_mixer(vec![gain(ChannelPosition::FrontRight, NEW_LEVEL)]));
    applied.expect("writable apply");
    assert_eq!(
        last_effect(&report.snapshot.mixer_effects),
        Some(AudioSessionEffect::Acknowledged)
    );
    assert_eq!(
        report.snapshot.control_write_effects,
        before.control_write_effects
    );
    assert_eq!(report.snapshot.pcm_effects, before.pcm_effects);
    assert_eq!(
        fixture.card.values(MASTER_VOLUME),
        [VOLUME_INITIAL, NEW_LEVEL]
    );

    let bindings = vec![volume_binding(paired_info(session, MASTER_VOLUME))];
    bound(session.attach_paired_mixer(paired_card(session), bindings, false))
        .0
        .unwrap();
    bound(session.observe_mixer()).0.unwrap();
    let stored = session.snapshot();
    fixture.card.clear_calls();
    let (refused, report) =
        bound(session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)]));
    assert!(matches!(refused, Err(AudioSessionError::Mixer(_))));
    assert_eq!(
        report.pending, None,
        "the read-only refusal precedes admission"
    );
    assert!(same_caches(&report.snapshot, &stored) && same_histories(&report.snapshot, &stored));
    assert!(
        fixture.card.calls().is_empty(),
        "no query precedes the refusal"
    );

    let bindings = vec![volume_binding(paired_info(session, MASTER_VOLUME))];
    bound(session.attach_paired_mixer(paired_card(session), bindings, true))
        .0
        .unwrap();
    let stored = session.snapshot();
    let gate = fixture.card.gate(CTL_ELEM_WRITE, 0);
    let mut apply = session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)]);
    hold_bound(&mut apply, &gate);
    drop(apply);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let after = session.snapshot();
    assert_eq!(
        last_effect(&after.mixer_effects),
        Some(AudioSessionEffect::Lost)
    );
    assert_eq!(after.control_write_effects, stored.control_write_effects);
    assert_eq!(after.pcm_effects, stored.pcm_effects);
    finish(fixture.session);
    assert_clean_process();
}

#[test]
fn route_reads_and_selection_keep_owned_replies_and_a_separate_route_history() {
    let card = card();
    let session = paired_session(&card);
    attach_routes(&session, LINE_MODE, 1, true);
    let stored = store_status(&session);
    let (observed, report) = bound(session.observe_routes());
    let observation = observed.expect("route observation");
    assert_eq!(report.pending, None);
    assert_eq!(report.terminal.get(), stored.terminal.get() + 1);
    let cached = report.snapshot.routes.clone().expect("cached observation");
    assert_eq!(
        (cached.value, cached.revision),
        (observation, report.terminal)
    );
    let gate = card.gate(CTL_ELEM_WRITE, 0);
    let mut select = session.select_route(SoundMode::Surround51);
    hold_bound(&mut select, &gate);
    assert!(
        session.snapshot().routes.is_none(),
        "selection takes the observation first"
    );
    gate.release();
    let selection = block_on(&mut select).expect("selection");
    let report = select.report().unwrap();
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert_eq!(
        report.snapshot.routes.as_ref().unwrap().value,
        selection.observation
    );
    assert_eq!(report.snapshot.pcm_effects, stored.snapshot.pcm_effects);
    assert_eq!(
        report.snapshot.status, stored.snapshot.status,
        "the PCM is untouched"
    );
    assert_eq!(session.declared_positions().len(), CHANNELS);
    let AudioPcmWorkerReply::StatusObserved(status) =
        reply(&session, AudioPcmWorkerRequest::Status).0
    else {
        panic!("status");
    };
    assert_eq!(status.state, AudioPcmState::Setup);

    let before = session.snapshot();
    card.inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (failed, report) = bound(session.select_route(SoundMode::Stereo));
    let Err(AudioSessionError::Route(failure)) = failed else {
        panic!("route failure");
    };
    assert!(
        failure.indeterminate.is_some(),
        "the original uncertainty is kept"
    );
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    assert!(report.snapshot.routes.is_none());
    let gate = card.gate(CTL_ELEM_WRITE, 0);
    let mut dropped = session.select_route(SoundMode::Surround71);
    hold_bound(&mut dropped, &gate);
    drop(dropped);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let after = session.snapshot();
    assert_eq!(
        last_effect(&after.route_effects),
        Some(AudioSessionEffect::Lost)
    );
    assert_eq!(after.mixer_effects, before.mixer_effects);
    let stereo_only = NativeRouteBinding::new(
        paired_info(&session, LINE_MODE),
        1,
        vec![NativeRouteChoice {
            mode: SoundMode::Stereo,
            item_index: 0,
        }],
    )
    .unwrap();
    bound(session.attach_paired_routes(paired_card(&session), stereo_only, true))
        .0
        .unwrap();
    bound(session.observe_routes()).0.unwrap();
    let stored = session.snapshot();
    let (refused, report) = bound(session.select_route(SoundMode::Surround51));
    assert!(matches!(refused, Err(AudioSessionError::Route(_))));
    assert_eq!(
        report.pending, None,
        "an unmapped mode is refused before admission"
    );
    assert!(same_caches(&report.snapshot, &stored) && same_histories(&report.snapshot, &stored));
    drop(select);
    finish(session);
    assert_clean_process();
}

#[test]
fn event_replies_taint_the_bound_route_and_snapshots_capture_the_taint() {
    let card = card();
    let session = paired_session(&card);
    attach_routes(&session, SPEAKER_MODE, 0, true);
    reply(&session, AudioPcmWorkerRequest::SubscribeEvents(true));
    card.set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    let (_, report) = reply(
        &session,
        AudioPcmWorkerRequest::ReadEvents { limit: EVENT_LIMIT },
    );
    assert!(
        !report.snapshot.routes_baseline_invalidated,
        "value-only batches keep it"
    );
    let before = session.snapshot();
    card.set_inactive(SPEAKER_MODE, true);
    card.set_inactive(SPEAKER_MODE, false);
    let (events, report) = reply(
        &session,
        AudioPcmWorkerRequest::ReadEvents { limit: EVENT_LIMIT },
    );
    assert!(matches!(
        events,
        AudioPcmWorkerReply::EventsRead {
            limit: EVENT_LIMIT,
            outcome: Ok(_)
        }
    ));
    assert!(
        report.snapshot.routes_baseline_invalidated,
        "the snapshot captures the taint"
    );
    assert!(session.snapshot().routes_baseline_invalidated);
    assert!(
        same_histories(&report.snapshot, &before),
        "events record no effect"
    );
    card.set_values(MASTER_VOLUME, &[VOLUME_INITIAL; CHANNELS]);
    let (_, report) = reply(
        &session,
        AudioPcmWorkerRequest::ReadEvents { limit: EVENT_LIMIT },
    );
    assert!(
        report.snapshot.routes_baseline_invalidated,
        "values never restore the baseline"
    );
    card.clear_calls();
    let (refused, report) = bound(session.select_route(SoundMode::Stereo));
    assert!(matches!(refused, Err(AudioSessionError::Route(_))));
    assert!(report.snapshot.routes_baseline_invalidated);
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    attach_routes(&session, SPEAKER_MODE, 0, true);
    let after = session.snapshot();
    assert!(
        !after.routes_baseline_invalidated,
        "only a new attachment requalifies"
    );
    assert!(same_histories(&after, &before));
    finish(session);
    assert_clean_process();
}
