//! Module: hex_toolkit.tests.verify_hex.b3.session_mixer
//! Purpose: Prove session mixer attachment on the fake card: read-only and writable paired
//! mixers on the session's own worker, typed refusals that keep the caller's updates, admission
//! checks against the declared slots and sealed source, and partial writes that keep the
//! confirmed prefix and the dispatched control's uncertainty without rollback.
//! Created: 2026-11-25
//! Architecture: Paired playback sessions on fake device 0 attach Master volume and switch
//! bindings; a standalone AudioDeviceWorker supplies foreign identities and a standalone mixer;
//! a FakeGate parks the second native write so a fault can hit exactly that write.

use crate::fake_alsa::abi::CTL_ELEM_WRITE;
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::{poll_once, poll_until};
use crate::hex_b3_support::{
    CARD, CHANNELS, EIO, MASTER_SWITCH, MASTER_VOLUME, SOURCE_DEVICE, VOLUME_INITIAL, card,
    control_worker, finish, paired_card, paired_info, paired_session, pcm_session, proposal,
    switch_binding, volume_binding, worker_card, worker_info,
};
use hex_toolkit::{
    AudioControlDbGain, AudioControlDbRounding, AudioControlOpenMode, AudioControlValues,
    AudioDeviceError, AudioPcmDirection, AudioSessionError, ChannelPosition, NativeMixer,
    NativeMixerError, NativeMixerFailure, NativeMixerGain, NativeMixerUpdate,
};
use std::task::Poll;

const NEW_LEVEL: i64 = 30;
/// -10.00 dB lies between raw 73 (-10.50 dB) and 74 (-9.75 dB); Nearest picks 74.
const TARGET_DB: i64 = -1_000;
const TARGET_RAW: i64 = 74;
const OTHER_CARD: u32 = CARD + 1;

fn gain(position: ChannelPosition, raw: i64) -> NativeMixerUpdate {
    NativeMixerUpdate {
        position,
        gain: Some(NativeMixerGain::RawStep(raw)),
        muted: None,
    }
}

fn mute(position: ChannelPosition, muted: bool) -> NativeMixerUpdate {
    NativeMixerUpdate {
        position,
        gain: None,
        muted: Some(muted),
    }
}

fn writes(card: &FakeCard) -> usize {
    call_names(&card.calls())
        .iter()
        .filter(|name| **name == "ELEM_WRITE")
        .count()
}

#[test]
fn paired_mixers_read_on_the_session_worker_and_only_writable_attachments_apply() {
    let card = card();
    let session = paired_session(&card);
    let identity = paired_card(&session);
    let bindings = vec![
        volume_binding(paired_info(&session, MASTER_VOLUME)),
        switch_binding(paired_info(&session, MASTER_SWITCH)),
    ];
    assert!(!session.mixer_bound());
    block_on(session.attach_paired_mixer(identity.clone(), bindings.clone(), false))
        .expect("read-only paired mixer");
    assert!(session.mixer_bound());
    let snapshot = block_on(session.observe_mixer()).expect("snapshot");
    assert_eq!(snapshot.card, identity);
    assert_eq!(snapshot.channels.len(), CHANNELS);
    for channel in &snapshot.channels {
        assert_eq!(channel.volume.unwrap().raw_step, VOLUME_INITIAL);
        assert!(!channel.mute.unwrap().muted);
    }
    card.clear_calls();
    let updates = vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)];
    let refused = block_on(session.apply_mixer(updates.clone()));
    let Err(AudioSessionError::Mixer(NativeMixerFailure {
        cause: NativeMixerError::ReadOnlyPairedAttachment { updates: returned },
        confirmed,
        indeterminate: None,
    })) = refused
    else {
        panic!("read-only refusal");
    };
    assert_eq!(returned, updates, "the caller's updates come back intact");
    assert!(confirmed.is_empty());
    assert!(
        card.calls().is_empty(),
        "the refusal precedes every request"
    );

    block_on(session.attach_paired_mixer(identity.clone(), bindings, true))
        .expect("writable paired mixer replaces the read-only one");
    let db = NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::Decibels {
            gain: AudioControlDbGain::HundredthsDb(TARGET_DB),
            rounding: AudioControlDbRounding::Nearest,
        }),
        muted: None,
    };
    let report = block_on(session.apply_mixer(vec![db, mute(ChannelPosition::FrontRight, true)]))
        .expect("writable apply");
    assert_eq!(report.confirmed.len(), 2);
    assert_eq!(
        report.confirmed[0].readback,
        AudioControlValues::Integer(vec![TARGET_RAW, VOLUME_INITIAL])
    );
    assert_eq!(
        report.confirmed[1].readback,
        AudioControlValues::Boolean(vec![true, false])
    );
    assert!(
        report
            .confirmed
            .iter()
            .all(|commit| commit.matches_requested)
    );
    assert_eq!(card.values(MASTER_VOLUME), [TARGET_RAW, VOLUME_INITIAL]);
    assert_eq!(card.values(MASTER_SWITCH), [1, 0]);
    assert_eq!(
        writes(&card),
        2,
        "one whole-vector write per affected control"
    );
    assert_eq!(
        card.clients(),
        1,
        "every request used the paired descriptor"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn session_mixer_admission_refuses_unbound_foreign_and_undeclared_requests() {
    let card = card();
    let session = paired_session(&card);
    let identity = paired_card(&session);
    assert!(matches!(
        block_on(session.observe_mixer()),
        Err(AudioSessionError::MixerNotBound)
    ));
    assert!(matches!(
        block_on(session.apply_mixer(vec![gain(ChannelPosition::FrontLeft, NEW_LEVEL)])),
        Err(AudioSessionError::MixerNotBound)
    ));
    let volume = volume_binding(paired_info(&session, MASTER_VOLUME));
    let standalone = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let foreign = volume_binding(worker_info(&standalone, MASTER_VOLUME));
    let other_card = worker_card(&control_worker(
        &FakeCard::new(OTHER_CARD).build(),
        AudioControlOpenMode::ReadOnly,
    ));
    card.clear_calls();
    for (attach_card, bindings) in [
        (identity.clone(), Vec::new()),
        (identity.clone(), vec![foreign.clone()]),
        (other_card, vec![volume.clone()]),
    ] {
        assert!(matches!(
            block_on(session.attach_paired_mixer(attach_card, bindings, true)),
            Err(AudioSessionError::InvalidMixerBinding)
        ));
    }
    let pcm_only = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    assert!(matches!(
        block_on(pcm_only.attach_paired_mixer(identity.clone(), vec![volume.clone()], false)),
        Err(AudioSessionError::InvalidMixerBinding)
    ));
    assert!(!session.mixer_bound());
    assert!(
        !call_names(&card.calls()).contains(&"ELEM_WRITE"),
        "refused attachments write nothing"
    );
    block_on(session.attach_paired_mixer(identity.clone(), vec![volume], true)).unwrap();
    card.clear_calls();
    for updates in [
        Vec::new(),
        vec![gain(ChannelPosition::FrontCenter, NEW_LEVEL)],
        vec![
            gain(ChannelPosition::FrontLeft, NEW_LEVEL),
            gain(ChannelPosition::FrontLeft, NEW_LEVEL),
        ],
        vec![mute(ChannelPosition::FrontLeft, true)],
        vec![NativeMixerUpdate {
            position: ChannelPosition::FrontLeft,
            gain: None,
            muted: None,
        }],
    ] {
        assert!(matches!(
            block_on(session.apply_mixer(updates)),
            Err(AudioSessionError::InvalidMixerUpdates)
        ));
    }
    assert!(
        card.calls().is_empty(),
        "update refusals precede native requests"
    );

    let standalone_mixer = block_on(NativeMixer::attach(
        standalone.clone(),
        worker_card(&standalone),
        vec![foreign],
    ))
    .expect("standalone mixer");
    session
        .bind_mixer(&standalone_mixer)
        .expect("a standalone mixer for the declared slots binds without IO");
    let report = block_on(session.apply_mixer(vec![gain(ChannelPosition::FrontRight, NEW_LEVEL)]))
        .expect("apply through the standalone worker");
    assert_eq!(report.confirmed.len(), 1);
    assert_eq!(card.values(MASTER_VOLUME), [VOLUME_INITIAL, NEW_LEVEL]);
    assert_eq!(
        card.clients(),
        2,
        "the paired and the standalone descriptor"
    );
    finish(pcm_only);
    drop((standalone_mixer, standalone));
    finish(session);
    assert_clean_process();
}

#[test]
fn a_failed_second_write_keeps_the_confirmed_prefix_and_its_dispatch_uncertainty() {
    let card = card();
    let session = paired_session(&card);
    let identity = paired_card(&session);
    let bindings = vec![
        volume_binding(paired_info(&session, MASTER_VOLUME)),
        switch_binding(paired_info(&session, MASTER_SWITCH)),
    ];
    block_on(session.attach_paired_mixer(identity, bindings, true)).unwrap();
    let switch_id = *paired_info(&session, MASTER_SWITCH).id();
    let volume_id = *paired_info(&session, MASTER_VOLUME).id();
    let gate = card.gate(CTL_ELEM_WRITE, 1);
    let mut apply = session.apply_mixer(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::RawStep(NEW_LEVEL)),
        muted: Some(true),
    }]);
    assert!(poll_until(&mut apply, || {}, |_| gate.is_held()));
    card.inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    gate.release();
    let Err(AudioSessionError::Mixer(failure)) = block_on(&mut apply) else {
        panic!("partial failure");
    };
    assert!(matches!(
        &failure.cause,
        NativeMixerError::PairedControlWrite {
            id,
            requested: AudioControlValues::Boolean(requested),
            source: AudioDeviceError::WriteIndeterminate { acknowledged: false, .. },
        } if *id == switch_id && requested == &vec![false, true]
    ));
    assert_eq!(
        failure.confirmed.len(),
        1,
        "the confirmed volume write is kept"
    );
    assert_eq!(failure.confirmed[0].control, volume_id);
    assert_eq!(failure.indeterminate, Some(switch_id));
    assert_eq!(card.values(MASTER_VOLUME), [NEW_LEVEL, VOLUME_INITIAL]);
    assert_eq!(card.values(MASTER_SWITCH), [1, 1], "no rollback, no replay");
    assert!(matches!(
        poll_once(&mut apply),
        Poll::Ready(Err(AudioSessionError::AlreadyTaken))
    ));
    finish(session);
    assert_clean_process();
}
