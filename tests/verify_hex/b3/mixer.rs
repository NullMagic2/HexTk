//! Module: hex_toolkit.tests.verify_hex.b3.mixer
//! Purpose: Prove NativeMixer on standalone fake control workers: snapshots and dB metadata
//! bracketed by fresh capability checks, sequential whole-vector writes whose failures keep the
//! confirmed prefix (concurrent change, differing readback, indeterminate write, changed TLV),
//! the shared busy gate, binding validation and the attachment lifetime across removal.
//! Created: 2026-11-25
//! Architecture: AudioDeviceWorkers own ReadWrite fake control nodes of the hex3-b card; FakeGates
//! park one ELEM_READ, ELEM_WRITE or TLV_READ so a foreign change or fault lands at an exact
//! point of the library's per-control recheck sequence.

use crate::fake_alsa::abi::{CTL_ELEM_READ, CTL_ELEM_WRITE, CTL_TLV_READ, ENODEV};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakeRepeat, FakeTlv, call_names};
use crate::hex_a3_support::{poll_once, poll_until};
use crate::hex_b3_support::{
    CHANNELS, DB_MIN, DB_STEP, EIO, HEADPHONE_VOLUME, MASTER_SWITCH, MASTER_VOLUME, MONO_SWITCH,
    MONO_VOLUME, STEREO, VOLUME_INITIAL, VOLUME_MAX, card, control_worker, switch_binding,
    volume_binding, worker_card, worker_info,
};
use hex_toolkit::{
    AudioControlDbFormat, AudioControlDbGain, AudioControlDbRounding, AudioControlOpenMode,
    AudioControlValues, AudioDeviceError, AudioDeviceWorker, AudioDeviceWorkerError,
    ChannelPosition, NativeMixer, NativeMixerBinding, NativeMixerControlRole, NativeMixerError,
    NativeMixerGain, NativeMixerMuteScope, NativeMixerUpdate,
};
use std::task::Poll;

const NEW_LEVEL: i64 = 30;
const FOREIGN_LEVEL: i64 = 9;
const TARGET_DB: i64 = -1_000;
const DB_RAW_DOWN: i64 = 73;
/// A finer scale installed while an apply waits between its two TLV reads.
const OTHER_DB_STEP: u32 = 50;

fn mixer(worker: &AudioDeviceWorker) -> NativeMixer {
    block_on(NativeMixer::attach(
        worker.clone(),
        worker_card(worker),
        vec![
            volume_binding(worker_info(worker, MASTER_VOLUME)),
            switch_binding(worker_info(worker, MASTER_SWITCH)),
        ],
    ))
    .expect("standalone mixer")
}

/// Gain and mute for the left speaker: one write per control, volume first.
fn both_left() -> Vec<NativeMixerUpdate> {
    vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::RawStep(NEW_LEVEL)),
        muted: Some(true),
    }]
}

#[test]
fn standalone_mixers_read_snapshots_interpret_db_and_apply_whole_vectors() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mixer = mixer(&worker);
    assert!(!mixer.is_read_only());
    card.clear_calls();
    let snapshot = block_on(mixer.read()).expect("snapshot");
    let positions: Vec<ChannelPosition> = snapshot.channels.iter().map(|c| c.position).collect();
    assert_eq!(positions, STEREO);
    assert!(snapshot.channels.iter().all(|channel| {
        channel.volume.unwrap().raw_step == VOLUME_INITIAL && !channel.mute.unwrap().muted
    }));
    let names = call_names(&card.calls());
    assert!(!names.contains(&"ELEM_WRITE"));
    assert_eq!(
        names.iter().filter(|name| **name == "ELEM_READ").count(),
        2,
        "one value read per control: {names:?}"
    );
    let metadata = block_on(mixer.read_db_metadata(ChannelPosition::FrontRight)).expect("dB");
    assert_eq!(metadata.format(), AudioControlDbFormat::Scale);
    assert!(metadata.has_mute());
    assert_eq!(metadata.raw_range().maximum, VOLUME_MAX);
    assert_eq!(
        metadata.gain_at(1).unwrap(),
        AudioControlDbGain::HundredthsDb(i64::from(DB_MIN) + i64::from(DB_STEP))
    );
    assert!(matches!(
        block_on(mixer.read_db_metadata(ChannelPosition::FrontCenter))
            .unwrap_err()
            .cause,
        NativeMixerError::UnmappedChannel
    ));
    let report = block_on(mixer.apply(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontRight,
        gain: Some(NativeMixerGain::Decibels {
            gain: AudioControlDbGain::HundredthsDb(TARGET_DB),
            rounding: AudioControlDbRounding::Down,
        }),
        muted: Some(true),
    }]))
    .expect("apply");
    assert_eq!(
        report
            .confirmed
            .iter()
            .map(|commit| commit.readback.clone())
            .collect::<Vec<_>>(),
        [
            AudioControlValues::Integer(vec![VOLUME_INITIAL, DB_RAW_DOWN]),
            AudioControlValues::Boolean(vec![true, false])
        ]
    );
    assert_eq!(card.values(MASTER_VOLUME), [VOLUME_INITIAL, DB_RAW_DOWN]);
    assert_eq!(card.values(MASTER_SWITCH), [1, 0]);
    drop((mixer, worker));
    assert_clean_process();
}

#[test]
fn a_change_before_the_second_write_stops_the_apply_with_the_confirmed_prefix() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mixer = mixer(&worker);
    let volume_id = *mixer.bindings()[0].control_info().id();
    let gate = card.gate(CTL_ELEM_READ, 4);
    let mut apply = mixer.apply(both_left());
    assert!(poll_until(&mut apply, || {}, |_| gate.is_held()));
    card.set_values(MASTER_SWITCH, &[0, 1]);
    gate.release();
    let failure = block_on(&mut apply).expect_err("values changed");
    assert!(matches!(failure.cause, NativeMixerError::ValuesChanged));
    assert_eq!(failure.confirmed.len(), 1);
    assert_eq!(failure.confirmed[0].control, volume_id);
    assert!(failure.confirmed[0].matches_requested);
    assert!(failure.indeterminate.is_none());
    assert_eq!(card.values(MASTER_VOLUME), [NEW_LEVEL, VOLUME_INITIAL]);
    assert_eq!(
        card.values(MASTER_SWITCH),
        [0, 1],
        "the foreign value is never overwritten"
    );
    assert_eq!(
        call_names(&card.calls())
            .iter()
            .filter(|name| **name == "ELEM_WRITE")
            .count(),
        1
    );
    drop((mixer, worker));
    assert_clean_process();
}

#[test]
fn a_differing_readback_or_indeterminate_write_ends_the_apply_without_rollback() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mixer = mixer(&worker);
    let (volume_id, switch_id) = (
        *mixer.bindings()[0].control_info().id(),
        *mixer.bindings()[1].control_info().id(),
    );
    let readback = card.gate(CTL_ELEM_READ, 3);
    let mut apply = mixer.apply(both_left());
    assert!(poll_until(&mut apply, || {}, |_| readback.is_held()));
    card.set_values(MASTER_VOLUME, &[FOREIGN_LEVEL, VOLUME_INITIAL]);
    readback.release();
    let failure = block_on(&mut apply).expect_err("readback differs");
    assert!(matches!(failure.cause, NativeMixerError::ReadbackDifferent));
    assert_eq!(failure.confirmed.len(), 1);
    assert_eq!(failure.confirmed[0].control, volume_id);
    assert!(!failure.confirmed[0].matches_requested);
    assert_eq!(
        failure.confirmed[0].readback,
        AudioControlValues::Integer(vec![FOREIGN_LEVEL, VOLUME_INITIAL])
    );
    assert_eq!(
        card.values(MASTER_SWITCH),
        [1, 1],
        "later controls are not written"
    );

    card.set_values(MASTER_VOLUME, &[VOLUME_INITIAL; CHANNELS]);
    let second = card.gate(CTL_ELEM_WRITE, 1);
    let mut apply = mixer.apply(both_left());
    assert!(poll_until(&mut apply, || {}, |_| second.is_held()));
    card.inject(CTL_ELEM_WRITE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    second.release();
    let failure = block_on(&mut apply).expect_err("indeterminate second write");
    assert!(matches!(
        failure.cause,
        NativeMixerError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::WriteIndeterminate {
                acknowledged: false,
                ..
            }
        ))
    ));
    assert_eq!(failure.confirmed.len(), 1);
    assert_eq!(failure.indeterminate, Some(switch_id));
    assert_eq!(card.values(MASTER_VOLUME), [NEW_LEVEL, VOLUME_INITIAL]);
    assert_eq!(
        card.values(MASTER_SWITCH),
        [0, 1],
        "the dispatched write stays applied"
    );
    drop((mixer, worker));
    assert_clean_process();
}

#[test]
fn a_tlv_change_between_prepare_and_write_refuses_the_db_update() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mixer = mixer(&worker);
    let gate = card.gate(CTL_TLV_READ, 1);
    let mut apply = mixer.apply(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::Decibels {
            gain: AudioControlDbGain::HundredthsDb(TARGET_DB),
            rounding: AudioControlDbRounding::Nearest,
        }),
        muted: None,
    }]);
    assert!(poll_until(&mut apply, || {}, |_| gate.is_held()));
    card.set_tlv(
        MASTER_VOLUME,
        FakeTlv::db_scale(DB_MIN, OTHER_DB_STEP, true),
    );
    gate.release();
    let failure = block_on(&mut apply).expect_err("metadata changed");
    assert!(matches!(failure.cause, NativeMixerError::MetadataChanged));
    assert!(failure.confirmed.is_empty() && failure.indeterminate.is_none());
    assert_eq!(card.values(MASTER_VOLUME), [VOLUME_INITIAL; CHANNELS]);
    assert!(matches!(
        poll_once(&mut apply),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeMixerError::AlreadyTaken)
    ));
    drop((mixer, worker));
    assert_clean_process();
}

#[test]
fn mixer_bindings_validate_ownership_slots_and_shared_mute_groups() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let other = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mono = worker_info(&worker, MONO_VOLUME);
    let left = NativeMixerBinding::new(
        mono.clone(),
        &[ChannelPosition::FrontLeft],
        NativeMixerControlRole::Volume,
    )
    .unwrap();
    let right = NativeMixerBinding::new(
        mono,
        &[ChannelPosition::FrontRight],
        NativeMixerControlRole::Volume,
    )
    .unwrap();
    let identity = worker_card(&worker);
    for (bindings, expected) in [
        (Vec::new(), "InvalidBindings"),
        (
            vec![
                volume_binding(worker_info(&worker, MASTER_VOLUME)),
                switch_binding(worker_info(&other, MASTER_SWITCH)),
            ],
            "ForeignControls",
        ),
        (vec![left, right], "DuplicateControl"),
        (
            vec![
                volume_binding(worker_info(&worker, MASTER_VOLUME)),
                volume_binding(worker_info(&worker, HEADPHONE_VOLUME)),
            ],
            "DuplicateChannel",
        ),
    ] {
        let failure = block_on(NativeMixer::attach(
            worker.clone(),
            identity.clone(),
            bindings,
        ))
        .map(drop)
        .unwrap_err();
        assert_eq!(format!("{:?}", failure.cause), expected);
    }
    let shared = NativeMixerBinding::new_shared_mute(
        worker_info(&worker, MONO_SWITCH),
        &STEREO,
        false,
        NativeMixerMuteScope::Shared,
    )
    .unwrap();
    assert_eq!(shared.affected_positions(), STEREO);
    assert_eq!(
        shared.slot_for_position(ChannelPosition::FrontRight),
        Some(0)
    );
    let mixer = block_on(NativeMixer::attach(
        worker.clone(),
        identity,
        vec![volume_binding(worker_info(&worker, MASTER_VOLUME)), shared],
    ))
    .unwrap();
    card.clear_calls();
    let left_only = vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: None,
        muted: Some(true),
    }];
    assert!(matches!(
        block_on(mixer.apply(left_only)).unwrap_err().cause,
        NativeMixerError::SharedMuteRequiresGroup { .. }
    ));
    let conflicting = STEREO
        .iter()
        .zip([true, false])
        .map(|(position, muted)| NativeMixerUpdate {
            position: *position,
            gain: None,
            muted: Some(muted),
        })
        .collect();
    assert!(matches!(
        block_on(mixer.apply(conflicting)).unwrap_err().cause,
        NativeMixerError::SharedMuteConflict { slot: 0, .. }
    ));
    assert!(card.calls().is_empty(), "refused updates send nothing");
    let group = STEREO
        .iter()
        .map(|position| NativeMixerUpdate {
            position: *position,
            gain: None,
            muted: Some(true),
        })
        .collect();
    block_on(mixer.apply(group)).expect("whole group");
    assert_eq!(card.values(MONO_SWITCH), [0]);
    drop((mixer, worker, other));
    assert_clean_process();
}

#[test]
fn mixer_operations_share_one_busy_gate_and_end_with_the_descriptor_lifetime() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mixer = mixer(&worker);
    let clone = mixer.clone();
    let gate = card.gate(CTL_ELEM_READ, 0);
    let mut read = mixer.read();
    assert!(poll_until(&mut read, || {}, |_| gate.is_held()));
    assert!(matches!(
        poll_once(&mut clone.apply(both_left())),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeMixerError::Busy)
    ));
    assert!(matches!(
        poll_once(&mut clone.read_db_metadata(ChannelPosition::FrontLeft)),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeMixerError::Busy)
    ));
    gate.release();
    assert!(block_on(&mut read).is_ok());
    assert!(block_on(clone.read()).is_ok());
    card.remove_element(MASTER_SWITCH);
    assert!(matches!(
        block_on(mixer.read()).unwrap_err().cause,
        NativeMixerError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::RemovedControl
        ))
    ));
    card.disconnect();
    let failure = block_on(clone.read()).unwrap_err();
    assert!(matches!(
        failure.cause,
        NativeMixerError::Worker(AudioDeviceWorkerError::Device(AudioDeviceError::Io { ref source, .. }))
            if source.raw_os_error() == Some(ENODEV)
    ));
    drop((mixer, clone, worker));
    assert!(
        eventually(|| card.clients() == 0),
        "the worker closed its node"
    );
    assert_clean_process();
}
