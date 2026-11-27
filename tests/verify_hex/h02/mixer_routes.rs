//! Module: hex_toolkit.tests.verify_hex.h02.mixer_routes
//! Purpose: Prove NativeMixer and NativeRoutes attachments over a standalone control worker:
//! explicit bindings, lazy attachment, typed reads, dB metadata, preflight refusals, the shared
//! busy guard, once-only futures and failure outcomes without rollback claims.
//! Created: 2026-11-18
//! Architecture: Workers open this machine's control node ReadOnly, so every write the mixer or
//! router dispatches is refused by the descriptor before reaching the driver; the tests prove the
//! surrounding validation, sequencing and failure reports. Scenarios skip without such controls.

use crate::hex_h02_support::{
    card_info, card_with, counting_waker, is_mixer, poll_once, skip, wait,
};
use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    AudioControlDbGain, AudioControlDbRounding, AudioControlInfo, AudioControlType,
    AudioControlValues, AudioDeviceError, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker,
    AudioDeviceWorkerError, NativeMixer, NativeMixerBinding, NativeMixerControlRole,
    NativeMixerError, NativeMixerGain, NativeMixerMuteScope, NativeMixerUpdate, NativeRouteBinding,
    NativeRouteChoice, NativeRouteError, NativeRoutes, SoundMode,
};

const VOLUME_SUFFIX: &str = " Playback Volume";
const SWITCH_SUFFIX: &str = " Playback Switch";
const STEREO_SLOTS: usize = 2;
const MUTED_VALUE: bool = false;

struct MixerControls {
    worker: AudioDeviceWorker,
    volume: AudioControlInfo,
    switch: AudioControlInfo,
}

/// A two-slot "X Playback Volume" integer and its matching "X Playback Switch" boolean.
fn stereo_mixer_controls() -> Option<MixerControls> {
    let stereo = |info: &AudioControlInfo| {
        info.value_count() == STEREO_SLOTS && info.is_writable() && !info.is_inactive()
    };
    let (_, worker, controls) = card_with(|info| {
        (is_mixer(info, AudioControlType::Integer) || is_mixer(info, AudioControlType::Boolean))
            && stereo(info)
    })?;
    for volume in controls.iter().filter(|info| {
        info.control_type() == AudioControlType::Integer
            && info.id().name().ends_with(VOLUME_SUFFIX)
    }) {
        let prefix = volume
            .id()
            .name()
            .trim_end_matches(VOLUME_SUFFIX)
            .to_owned();
        let switch = controls.iter().find(|info| {
            info.control_type() == AudioControlType::Boolean
                && info.id().name() == format!("{prefix}{SWITCH_SUFFIX}")
        });
        if let Some(switch) = switch {
            return Some(MixerControls {
                worker: worker.clone(),
                volume: volume.clone(),
                switch: switch.clone(),
            });
        }
    }
    None
}

fn bindings(controls: &MixerControls) -> Vec<NativeMixerBinding> {
    vec![
        NativeMixerBinding::new(
            controls.volume.clone(),
            &[FrontLeft, FrontRight],
            NativeMixerControlRole::Volume,
        )
        .unwrap(),
        NativeMixerBinding::new(
            controls.switch.clone(),
            &[FrontLeft, FrontRight],
            NativeMixerControlRole::Mute {
                muted_value: MUTED_VALUE,
            },
        )
        .unwrap(),
    ]
}

fn read_raw(worker: &AudioDeviceWorker, info: &AudioControlInfo) -> AudioControlValues {
    let mut future = worker
        .submit(AudioDeviceRequest::ReadControl(*info.id()))
        .unwrap();
    match wait(&mut future) {
        Ok(AudioDeviceReply::Values(values)) => values,
        other => panic!("ReadControl failed: {other:?}"),
    }
}

fn update(
    position: hex_toolkit::ChannelPosition,
    gain: Option<NativeMixerGain>,
    muted: Option<bool>,
) -> NativeMixerUpdate {
    NativeMixerUpdate {
        position,
        gain,
        muted,
    }
}

#[test]
fn mixer_bindings_validate_explicit_speaker_maps_without_device_requests() {
    let Some(controls) = stereo_mixer_controls() else {
        return skip("a stereo playback volume and switch pair");
    };
    let binding = &bindings(&controls)[0];
    assert_eq!(binding.slot_for_position(FrontRight), Some(1));
    assert_eq!(binding.slot_for_position(FrontCenter), None);
    assert!(binding.supports_positions(&[FrontLeft, FrontRight, FrontCenter]));
    assert!(!binding.supports_positions(&[FrontLeft]));
    assert!(
        binding.mute_capability(FrontLeft).is_none(),
        "volume has no mute capability"
    );
    let mute = &bindings(&controls)[1];
    let capability = mute.mute_capability(FrontRight).unwrap();
    assert_eq!(capability.scope(), NativeMixerMuteScope::Independent);
    assert_eq!(
        (capability.slot(), capability.affected_positions()),
        (1, &[FrontRight][..])
    );
    // Wrong role/type, count, duplicate speakers and shared-mute shapes are refused.
    let refused = [
        NativeMixerBinding::new(
            controls.switch.clone(),
            &[FrontLeft, FrontRight],
            NativeMixerControlRole::Volume,
        ),
        NativeMixerBinding::new(
            controls.volume.clone(),
            &[FrontLeft, FrontRight],
            NativeMixerControlRole::Mute { muted_value: false },
        ),
        NativeMixerBinding::new(
            controls.volume.clone(),
            &[FrontLeft],
            NativeMixerControlRole::Volume,
        ),
        NativeMixerBinding::new(
            controls.volume.clone(),
            &[FrontLeft, FrontLeft],
            NativeMixerControlRole::Volume,
        ),
        NativeMixerBinding::new_shared_mute(
            controls.switch.clone(),
            &[FrontLeft, FrontRight],
            MUTED_VALUE,
            NativeMixerMuteScope::Shared,
        ),
        NativeMixerBinding::new_shared_mute(
            controls.switch.clone(),
            &[FrontLeft],
            MUTED_VALUE,
            NativeMixerMuteScope::Independent,
        ),
    ];
    for result in refused {
        assert!(matches!(
            result,
            Err(NativeMixerError::InvalidBindings | NativeMixerError::Device(_))
        ));
    }
    // Attachment refuses empty, duplicate and overlapping binding sets before any request.
    let card = card_info(&controls.worker);
    let mut duplicate = bindings(&controls);
    duplicate.push(duplicate[0].clone());
    let volume_twice = vec![
        bindings(&controls)[0].clone(),
        NativeMixerBinding::new(
            controls.volume.clone(),
            &[FrontRight, FrontCenter],
            NativeMixerControlRole::Volume,
        )
        .unwrap(),
    ];
    for (set, expected) in [
        (Vec::new(), "InvalidBindings"),
        (duplicate, "DuplicateControl"),
        (volume_twice, "DuplicateControl"),
    ] {
        let failure = wait(&mut NativeMixer::attach(
            controls.worker.clone(),
            card.clone(),
            set,
        ))
        .err()
        .unwrap();
        assert_eq!(format!("{:?}", failure.cause), expected);
    }
}

#[test]
fn mixer_attachment_reads_raw_volume_and_interpreted_mute_per_declared_speaker() {
    let Some(controls) = stereo_mixer_controls() else {
        return skip("a stereo playback volume and switch pair");
    };
    let card = card_info(&controls.worker);
    // Attachment is lazy: an unpolled future submits nothing and drop has no effect.
    drop(NativeMixer::attach(
        controls.worker.clone(),
        card.clone(),
        bindings(&controls),
    ));
    let mut wrong_card = card.clone();
    wrong_card.name.push_str(" (changed)");
    let failure = wait(&mut NativeMixer::attach(
        controls.worker.clone(),
        wrong_card,
        bindings(&controls),
    ))
    .err()
    .unwrap();
    assert!(matches!(failure.cause, NativeMixerError::CardChanged));
    let mixer = wait(&mut NativeMixer::attach(
        controls.worker.clone(),
        card.clone(),
        bindings(&controls),
    ))
    .unwrap();
    assert!(!mixer.is_read_only());
    assert_eq!(mixer.card(), &card);
    assert_eq!(mixer.bindings().len(), 2);
    let snapshot = wait(&mut mixer.read()).unwrap();
    assert_eq!(snapshot.card, card);
    let AudioControlValues::Integer(volume) = read_raw(&controls.worker, &controls.volume) else {
        panic!("volume read another variant");
    };
    let AudioControlValues::Boolean(switch) = read_raw(&controls.worker, &controls.switch) else {
        panic!("switch read another variant");
    };
    let positions: Vec<_> = snapshot
        .channels
        .iter()
        .map(|state| state.position)
        .collect();
    assert_eq!(positions, [FrontLeft, FrontRight]);
    for (slot, state) in snapshot.channels.iter().enumerate() {
        let observed = state.volume.unwrap();
        assert_eq!(
            (observed.control, observed.raw_step),
            (*controls.volume.id(), volume[slot])
        );
        let mute = state.mute.unwrap();
        assert_eq!(mute.muted, switch[slot] == MUTED_VALUE);
        assert_eq!(mute.capability.slot(), slot);
    }
    let metadata = wait(&mut mixer.read_db_metadata(FrontRight)).unwrap();
    assert_eq!(
        metadata.raw_range(),
        controls.volume.integer_range().unwrap()
    );
    let unmapped = wait(&mut mixer.read_db_metadata(FrontCenter))
        .err()
        .unwrap();
    assert!(matches!(unmapped.cause, NativeMixerError::UnmappedChannel));
    // Each future transfers its result once.
    let mut once = mixer.read();
    assert!(wait(&mut once).is_ok());
    assert!(matches!(
        wait(&mut once).err().unwrap().cause,
        NativeMixerError::AlreadyTaken
    ));
}

#[test]
fn mixer_apply_preflights_every_update_and_keeps_refused_writes_without_rollback_claims() {
    let Some(controls) = stereo_mixer_controls() else {
        return skip("a stereo playback volume and switch pair");
    };
    let card = card_info(&controls.worker);
    let mixer = wait(&mut NativeMixer::attach(
        controls.worker.clone(),
        card,
        bindings(&controls),
    ))
    .unwrap();
    let before_volume = read_raw(&controls.worker, &controls.volume);
    let range = controls.volume.integer_range().unwrap();
    let invalid: Vec<(Vec<NativeMixerUpdate>, &str)> = vec![
        (Vec::new(), "InvalidUpdates"),
        (vec![update(FrontLeft, None, None)], "InvalidUpdates"),
        (
            vec![
                update(FrontLeft, None, Some(true)),
                update(FrontLeft, None, Some(false)),
            ],
            "InvalidUpdates",
        ),
        (
            vec![update(
                FrontCenter,
                Some(NativeMixerGain::RawStep(range.minimum)),
                None,
            )],
            "UnmappedChannel",
        ),
        (
            vec![update(
                FrontLeft,
                Some(NativeMixerGain::RawStep(range.maximum + 1)),
                None,
            )],
            "Device(InvalidValues)",
        ),
    ];
    for (updates, expected) in invalid {
        let failure = wait(&mut mixer.apply(updates)).err().unwrap();
        assert_eq!(format!("{:?}", failure.cause), expected);
        assert!(failure.confirmed.is_empty() && failure.indeterminate.is_none());
    }
    // A valid request reaches the write, which this read-only descriptor refuses.
    let db = NativeMixerGain::Decibels {
        gain: AudioControlDbGain::HundredthsDb(0),
        rounding: AudioControlDbRounding::Nearest,
    };
    for updates in [
        vec![update(
            FrontLeft,
            Some(NativeMixerGain::RawStep(range.minimum)),
            Some(true),
        )],
        vec![update(FrontRight, Some(db), None)],
    ] {
        let failure = wait(&mut mixer.apply(updates)).err().unwrap();
        assert!(matches!(
            failure.cause,
            NativeMixerError::Worker(AudioDeviceWorkerError::Device(
                AudioDeviceError::NotWritable
            ))
        ));
        assert!(failure.confirmed.is_empty());
        assert_eq!(
            failure.indeterminate, None,
            "a refused write is not uncertain"
        );
    }
    assert_eq!(read_raw(&controls.worker, &controls.volume), before_volume);
    // Clones share one operation guard: a second operation while one is pending is Busy.
    // The worker may finish a read before the first poll; retry until one is caught pending.
    let clone = mixer.clone();
    let (_, waker) = counting_waker();
    let caught_pending = (0..100).any(|_| {
        let mut first = mixer.read();
        if poll_once(&mut first, &waker).is_ready() {
            return false;
        }
        let busy = wait(&mut clone.read()).err().unwrap();
        assert!(matches!(busy.cause, NativeMixerError::Busy));
        assert!(wait(&mut first).is_ok());
        true
    });
    assert!(caught_pending, "no read was still pending after its first poll");
    assert!(wait(&mut clone.read()).is_ok(), "the guard was released");
}

/// A writable enumerated mixer control with at least two choices.
fn route_control() -> Option<(AudioDeviceWorker, AudioControlInfo)> {
    let (_, worker, controls) = card_with(|info| {
        is_mixer(info, AudioControlType::Enumerated)
            && info.is_writable()
            && info.enumerated_item_count().is_some_and(|count| count >= 2)
    })?;
    Some((worker, controls[0].clone()))
}

fn current_choice(worker: &AudioDeviceWorker, info: &AudioControlInfo) -> u32 {
    match read_raw(worker, info) {
        AudioControlValues::Enumerated(values) => values[0],
        other => panic!("enumerated control read {other:?}"),
    }
}

#[test]
fn route_bindings_require_one_writable_enum_slot_and_unique_declared_choices() {
    let Some((worker, info)) = route_control() else {
        return skip("a writable enumerated mixer control");
    };
    let count = info.enumerated_item_count().unwrap();
    let choice = |mode, item_index| NativeRouteChoice { mode, item_index };
    let valid =
        NativeRouteBinding::new(info.clone(), 0, vec![choice(SoundMode::Stereo, 0)]).unwrap();
    assert_eq!((valid.slot(), valid.choices().len()), (0, 1));
    assert_eq!(valid.control_info(), &info);
    let refused = [
        NativeRouteBinding::new(
            info.clone(),
            info.value_count(),
            vec![choice(SoundMode::Stereo, 0)],
        ),
        NativeRouteBinding::new(info.clone(), 0, Vec::new()),
        NativeRouteBinding::new(info.clone(), 0, vec![choice(SoundMode::Stereo, count)]),
        NativeRouteBinding::new(
            info.clone(),
            0,
            vec![choice(SoundMode::Stereo, 0), choice(SoundMode::Stereo, 1)],
        ),
        NativeRouteBinding::new(
            info.clone(),
            0,
            vec![
                choice(SoundMode::Stereo, 0),
                choice(SoundMode::Surround51, 0),
            ],
        ),
    ];
    for result in refused {
        assert!(matches!(result, Err(NativeRouteError::InvalidBinding)));
    }
    let integer = crate::hex_h02_support::worker_controls(&worker)
        .into_iter()
        .find(|candidate| is_mixer(candidate, AudioControlType::Integer));
    if let Some(integer) = integer {
        assert!(matches!(
            NativeRouteBinding::new(integer, 0, vec![choice(SoundMode::Stereo, 0)]),
            Err(NativeRouteError::InvalidBinding)
        ));
    }
}

#[test]
fn route_attachment_observes_full_vectors_labels_and_refuses_unmapped_or_unwritable_selection() {
    let Some((worker, info)) = route_control() else {
        return skip("a writable enumerated mixer control");
    };
    let count = info.enumerated_item_count().unwrap();
    let current = current_choice(&worker, &info);
    let other = (current + 1) % count;
    let binding = NativeRouteBinding::new(
        info.clone(),
        0,
        vec![
            NativeRouteChoice {
                mode: SoundMode::Stereo,
                item_index: current,
            },
            NativeRouteChoice {
                mode: SoundMode::Surround51,
                item_index: other,
            },
        ],
    )
    .unwrap();
    let card = card_info(&worker);
    let routes = wait(&mut NativeRoutes::attach(
        worker.clone(),
        card.clone(),
        binding,
    ))
    .unwrap();
    assert!(!routes.is_read_only() && !routes.is_baseline_invalidated());
    assert_eq!(routes.card(), &card);
    let observation = wait(&mut routes.read()).unwrap();
    assert_eq!(observation.control, *info.id());
    assert_eq!(observation.values.len(), info.value_count());
    assert_eq!(observation.item_index, current);
    assert_eq!(observation.mode, Some(SoundMode::Stereo));
    let item = wait(&mut routes.enumerated_item(other)).unwrap();
    assert_eq!((item.index(), item.control_info()), (other, &info));
    let invalid = wait(&mut routes.enumerated_item(count)).err().unwrap();
    assert!(
        matches!(invalid.cause, NativeRouteError::InvalidItemIndex { index } if index == count)
    );
    // Selecting the observed choice is a no-op that writes nothing.
    let selection = wait(&mut routes.select(SoundMode::Stereo)).unwrap();
    assert!(!selection.wrote_control && selection.matches_requested);
    assert_eq!(selection.observation, observation);
    // An unmapped mode is refused; another choice reaches the refused read-only write.
    let unmapped = wait(&mut routes.select(SoundMode::Surround71))
        .err()
        .unwrap();
    assert!(matches!(unmapped.cause, NativeRouteError::UnmappedMode));
    let refused = wait(&mut routes.select(SoundMode::Surround51))
        .err()
        .unwrap();
    assert!(matches!(
        refused.cause,
        NativeRouteError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::NotWritable
        ))
    ));
    assert!(refused.confirmed.is_none() && refused.indeterminate.is_none());
    assert_eq!(current_choice(&worker, &info), current);
    // Standalone attachments have no paired event source.
    assert!(matches!(
        routes.observe_control_events(&Ok(hex_toolkit::AudioControlEventRead::WouldBlock)),
        Err(NativeRouteError::EventSourceUnavailable)
    ));
    // The shared guard makes a concurrent operation Busy; each future transfers once.
    let mut pending = routes.read();
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut pending, &waker).is_pending());
    let busy = wait(&mut routes.clone().select(SoundMode::Stereo))
        .err()
        .unwrap();
    assert!(matches!(busy.cause, NativeRouteError::Busy));
    assert!(wait(&mut pending).is_ok());
    assert!(matches!(
        wait(&mut pending).err().unwrap().cause,
        NativeRouteError::AlreadyTaken
    ));
    let mut wrong = card.clone();
    wrong.driver.push('x');
    let changed = wait(&mut NativeRoutes::attach(
        worker.clone(),
        wrong,
        routes.binding().clone(),
    ))
    .err()
    .unwrap();
    assert!(matches!(changed.cause, NativeRouteError::CardChanged));
}
