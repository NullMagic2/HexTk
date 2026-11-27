//! Module: hex_toolkit.tests.audio
//! Purpose: Verify owned virtual audio control, PCM and async lifecycle contracts.
//! Created: 2026-10-05
//! Architecture: Public virtual APIs are checked with independent PCM fixtures,
//! rejected capability requests and instrumented future wakers. No host sound
//! service, playback device, capture stream or system mixer participates.

use hex_toolkit::{AudioBackend, AudioCard, AudioCardId, AudioCommand,
    AudioController, AudioError, AudioFuture, AudioOutcome, AudioSelection,
    ChannelPosition, MainContext, SoundMode, VirtualMixer, Volume,
    MAX_PCM_FRAMES};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

const STEREO_CARD: AudioCardId = AudioCardId::new(11);
const SURROUND_CARD: AudioCardId = AudioCardId::new(22);
const MISSING_CARD: AudioCardId = AudioCardId::new(99);
const HALF_VOLUME: f32 = 0.5;
const QUARTER_VOLUME: f32 = 0.25;

fn mixer() -> VirtualMixer {
    VirtualMixer::new(vec![
        AudioCard::new(STEREO_CARD, "Stereo", vec![SoundMode::Stereo]).unwrap(),
        AudioCard::new(SURROUND_CARD, "Surround", vec![SoundMode::Stereo,
            SoundMode::Surround51, SoundMode::Surround71]).unwrap(),
    ]).unwrap()
}

fn select(mixer: &mut VirtualMixer, card: AudioCardId, mode: SoundMode) {
    mixer.apply(AudioCommand::Select(AudioSelection { card, mode })).unwrap();
}

#[derive(Default)]
struct CounterWake(AtomicUsize);

impl Wake for CounterWake {
    fn wake(self: Arc<Self>) { self.wake_by_ref(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.fetch_add(1, Ordering::SeqCst); }
}

fn poll(future: &mut AudioFuture, wake: &Arc<CounterWake>) -> Poll<AudioOutcome> {
    Pin::new(future).poll(&mut Context::from_waker(&Waker::from(wake.clone())))
}

#[test]
fn card_catalog_rejects_invalid_descriptors_and_duplicate_ids() {
    assert_eq!(AudioCard::new(STEREO_CARD, "  ", vec![SoundMode::Stereo]), Err(AudioError::EmptyCardName));
    assert_eq!(AudioCard::new(STEREO_CARD, "Empty", Vec::new()), Err(AudioError::EmptyProfiles));
    assert_eq!(AudioCard::new(STEREO_CARD, "Duplicates", vec![SoundMode::Stereo, SoundMode::Stereo]), Err(AudioError::DuplicateProfiles));
    let card = AudioCard::new(STEREO_CARD, "Owned", vec![SoundMode::Stereo]).unwrap();
    assert!(matches!(VirtualMixer::new(vec![card.clone(), card]), Err(AudioError::DuplicateCard)));
    let mut empty = VirtualMixer::new(Vec::new()).unwrap();
    assert!(empty.cards().is_empty());
    assert_eq!(empty.apply(AudioCommand::Select(AudioSelection {
        card: STEREO_CARD, mode: SoundMode::Stereo,
    })), Err(AudioError::UnknownCard));

    let mixer = mixer();
    let mut cards = mixer.cards();
    assert_eq!(cards[0].id(), STEREO_CARD);
    assert_eq!(cards[0].name(), "Stereo");
    assert_eq!(cards[0].modes(), &[SoundMode::Stereo]);
    cards.clear();
    assert_eq!(mixer.cards().len(), 2);
    let mut snapshot = mixer.snapshot();
    assert_eq!(snapshot.selection, None);
    assert!(snapshot.channels.is_empty());
    assert_eq!(snapshot.global_volume, Volume::FULL);
    snapshot.global_volume = Volume::SILENT;
    assert_eq!(mixer.snapshot().global_volume, Volume::FULL);
}

#[test]
fn mode_channel_orders_are_explicit_stereo_51_and_71() {
    assert_eq!(SoundMode::Stereo.channels(), &[ChannelPosition::FrontLeft, ChannelPosition::FrontRight]);
    assert_eq!(SoundMode::Surround51.channels(), &[ChannelPosition::FrontLeft,
        ChannelPosition::FrontRight, ChannelPosition::FrontCenter, ChannelPosition::LowFrequency,
        ChannelPosition::RearLeft, ChannelPosition::RearRight]);
    assert_eq!(SoundMode::Surround71.channels(), &[ChannelPosition::FrontLeft,
        ChannelPosition::FrontRight, ChannelPosition::FrontCenter, ChannelPosition::LowFrequency,
        ChannelPosition::RearLeft, ChannelPosition::RearRight, ChannelPosition::SideLeft,
        ChannelPosition::SideRight]);
}

#[test]
fn rejected_selection_and_channel_requests_preserve_prior_settings_atomically() {
    let mut mixer = mixer();
    select(&mut mixer, STEREO_CARD, SoundMode::Stereo);
    mixer.apply(AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap())).unwrap();
    let saved = mixer.snapshot();
    assert_eq!(mixer.apply(AudioCommand::Select(AudioSelection {
        card: MISSING_CARD, mode: SoundMode::Stereo,
    })), Err(AudioError::UnknownCard));
    assert_eq!(mixer.snapshot(), saved);
    assert_eq!(mixer.apply(AudioCommand::Select(AudioSelection {
        card: STEREO_CARD, mode: SoundMode::Surround71,
    })), Err(AudioError::UnsupportedMode));
    assert_eq!(mixer.snapshot(), saved);
    assert_eq!(mixer.apply(AudioCommand::SetChannelMuted {
        channel: ChannelPosition::SideLeft, muted: true,
    }), Err(AudioError::UnsupportedChannel));
    assert_eq!(mixer.snapshot(), saved);
    assert_eq!(mixer.apply(AudioCommand::SetChannelVolume {
        channel: ChannelPosition::SideLeft, volume: Volume::SILENT,
    }), Err(AudioError::UnsupportedChannel));
    assert_eq!(mixer.snapshot(), saved);
}

#[test]
fn changing_profile_resets_channel_controls_but_reselecting_preserves_them() {
    let mut mixer = mixer();
    select(&mut mixer, SURROUND_CARD, SoundMode::Stereo);
    mixer.apply(AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap())).unwrap();
    mixer.apply(AudioCommand::SetChannelVolume {
        channel: ChannelPosition::FrontLeft, volume: Volume::new(QUARTER_VOLUME).unwrap(),
    }).unwrap();
    mixer.apply(AudioCommand::SetChannelMuted {
        channel: ChannelPosition::FrontLeft, muted: true,
    }).unwrap();
    let saved = mixer.snapshot();
    select(&mut mixer, SURROUND_CARD, SoundMode::Stereo);
    assert_eq!(mixer.snapshot(), saved);
    select(&mut mixer, SURROUND_CARD, SoundMode::Surround71);
    let changed = mixer.snapshot();
    assert_eq!(changed.channels.len(), SoundMode::Surround71.channels().len());
    assert_eq!(changed.global_volume.value(), HALF_VOLUME);
    assert!(changed.channels.iter().all(|channel| channel.volume == Volume::FULL && !channel.muted));
}

#[test]
fn volume_rejects_nonfinite_and_out_of_range_values_including_negative_gain() {
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -HALF_VOLUME, 1.0 + HALF_VOLUME] {
        assert_eq!(Volume::new(invalid), Err(AudioError::InvalidVolume));
    }
    assert_eq!(Volume::new(0.0), Ok(Volume::SILENT));
    assert_eq!(Volume::new(1.0), Ok(Volume::FULL));
    assert_eq!(Volume::new(HALF_VOLUME).unwrap().value(), HALF_VOLUME);
}

#[test]
fn stereo_pcm_applies_global_channel_gain_and_preserves_input() {
    let mut mixer = mixer();
    select(&mut mixer, STEREO_CARD, SoundMode::Stereo);
    mixer.apply(AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap())).unwrap();
    mixer.apply(AudioCommand::SetChannelVolume {
        channel: ChannelPosition::FrontRight, volume: Volume::new(QUARTER_VOLUME).unwrap(),
    }).unwrap();
    let original = [1.0, -1.0, -HALF_VOLUME, HALF_VOLUME];
    assert_eq!(mixer.render_interleaved(&original).unwrap(), [HALF_VOLUME, -0.125, -QUARTER_VOLUME, 0.0625]);
}

#[test]
fn channel_mute_preserves_volume_and_unmute_restores_gain_in_all_profiles() {
    for mode in [SoundMode::Stereo, SoundMode::Surround51, SoundMode::Surround71] {
        let mut mixer = mixer();
        select(&mut mixer, SURROUND_CARD, mode);
        let frame = vec![1.0; mode.channels().len()];
        for (index, channel) in mode.channels().iter().enumerate() {
            mixer.apply(AudioCommand::SetChannelVolume {
                channel: *channel, volume: Volume::new(HALF_VOLUME).unwrap(),
            }).unwrap();
            mixer.apply(AudioCommand::SetChannelMuted { channel: *channel, muted: true }).unwrap();
            let rendered = mixer.render_interleaved(&frame).unwrap();
            assert_eq!(rendered[index], 0.0);
            assert_eq!(mixer.snapshot().channels[index].volume.value(), HALF_VOLUME);
            mixer.apply(AudioCommand::SetChannelMuted { channel: *channel, muted: false }).unwrap();
            assert_eq!(mixer.render_interleaved(&frame).unwrap()[index], HALF_VOLUME);
        }
    }
}

#[test]
fn pcm_without_selection_malformed_samples_and_large_frames_are_explicit_errors() {
    let mut mixer = mixer();
    assert_eq!(mixer.render_interleaved(&[]), Err(AudioError::NoSelection));
    assert_eq!(mixer.apply(AudioCommand::SetChannelMuted {
        channel: ChannelPosition::FrontLeft, muted: true,
    }), Err(AudioError::NoSelection));
    select(&mut mixer, STEREO_CARD, SoundMode::Stereo);
    let saved = mixer.snapshot();
    assert_eq!(mixer.render_interleaved(&[1.0]), Err(AudioError::InvalidPcmShape));
    for invalid in [f32::NAN, f32::INFINITY, -1.0 - HALF_VOLUME, 1.0 + HALF_VOLUME] {
        assert_eq!(mixer.render_interleaved(&[invalid, 0.0]), Err(AudioError::InvalidSample));
    }
    assert_eq!(mixer.render_interleaved(&vec![0.0; (MAX_PCM_FRAMES + 1) * SoundMode::Stereo.channels().len()]),
        Err(AudioError::BufferTooLarge));
    assert_eq!(mixer.render_interleaved(&[]), Ok(Vec::new()));
    assert_eq!(mixer.snapshot(), saved);
}

#[test]
fn async_control_is_deferred_until_context_turn_and_retains_completed_result() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let mut future = controller.request(AudioCommand::Select(AudioSelection {
        card: SURROUND_CARD, mode: SoundMode::Surround51,
    }));
    let wake = Arc::new(CounterWake::default());
    assert_eq!(controller.snapshot().selection, None);
    assert_eq!(poll(&mut future, &wake), Poll::Pending);
    assert_eq!(context.iteration().unwrap().completed, 1);
    let expected = AudioOutcome::Applied(controller.snapshot());
    assert_eq!(poll(&mut future, &wake), Poll::Ready(expected.clone()));
    assert_eq!(poll(&mut future, &wake), Poll::Ready(expected));
    assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    assert!(!future.cancel());
    assert_eq!(controller.render_interleaved(&[1.0; 6]).unwrap(), [1.0; 6]);
}

#[test]
fn async_commands_preserve_schedule_order_and_wake_only_latest_waiter() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let mut first = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    let mut next = controller.request(AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap()));
    let old_wake = Arc::new(CounterWake::default());
    let new_wake = Arc::new(CounterWake::default());
    assert_eq!(poll(&mut first, &old_wake), Poll::Pending);
    assert_eq!(poll(&mut first, &new_wake), Poll::Pending);
    assert_eq!(poll(&mut next, &new_wake), Poll::Pending);
    assert_eq!(context.iteration().unwrap().completed, 2);
    match poll(&mut first, &new_wake) {
        Poll::Ready(AudioOutcome::Applied(snapshot)) => assert_eq!(snapshot.global_volume, Volume::SILENT),
        other => panic!("expected first committed snapshot, got {other:?}"),
    }
    assert_eq!(controller.snapshot().global_volume.value(), HALF_VOLUME);
    assert_eq!(old_wake.0.load(Ordering::SeqCst), 0);
    assert_eq!(new_wake.0.load(Ordering::SeqCst), 2);
}

#[test]
fn cancel_and_drop_of_queued_future_prevent_backend_changes() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let mut cancelled = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    let wake = Arc::new(CounterWake::default());
    assert_eq!(poll(&mut cancelled, &wake), Poll::Pending);
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert_eq!(poll(&mut cancelled, &wake), Poll::Ready(AudioOutcome::Cancelled));
    assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    let dropped = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    drop(dropped);
    assert_eq!(context.iteration().unwrap().polled, 0);
    assert_eq!(controller.snapshot().global_volume, Volume::FULL);
}

#[test]
fn controller_last_owner_drop_completes_future_and_does_not_form_registry_cycle() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let clone = controller.clone();
    let mut future = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    let wake = Arc::new(CounterWake::default());
    drop(controller);
    assert_eq!(poll(&mut future, &wake), Poll::Pending);
    drop(clone);
    assert_eq!(poll(&mut future, &wake), Poll::Ready(AudioOutcome::ControllerDropped));
    assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(poll(&mut future, &wake), Poll::Ready(AudioOutcome::ControllerDropped));
    assert_eq!(wake.0.load(Ordering::SeqCst), 1);
}

#[test]
fn async_capability_failure_preserves_state_and_has_terminal_error_result() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let saved = controller.snapshot();
    let mut future = controller.request(AudioCommand::Select(AudioSelection {
        card: STEREO_CARD, mode: SoundMode::Surround71,
    }));
    context.iteration().unwrap();
    assert_eq!(poll(&mut future, &Arc::default()), Poll::Ready(AudioOutcome::Failed(AudioError::UnsupportedMode)));
    assert_eq!(controller.snapshot(), saved);
}

#[test]
fn change_callbacks_see_committed_state_deduplicate_and_schedule_reentrantly() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let weak = controller.downgrade();
    let next = std::rc::Rc::new(std::cell::RefCell::new(None));
    let next_request = next.clone();
    let changes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = changes.clone();
    controller.connect_changed(move |change| {
        observed.borrow_mut().push(change.clone());
        let controller = weak.upgrade().unwrap();
        assert_eq!(controller.snapshot(), change.current);
        if change.current.global_volume == Volume::SILENT {
            *next_request.borrow_mut() = Some(controller.request(
                AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap())));
        }
    });
    let _first = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(controller.snapshot().global_volume, Volume::SILENT);
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(controller.snapshot().global_volume.value(), HALF_VOLUME);
    let _duplicate = controller.request(AudioCommand::SetGlobalVolume(Volume::new(HALF_VOLUME).unwrap()));
    context.iteration().unwrap();
    assert_eq!(changes.borrow().len(), 2);
    assert_eq!(changes.borrow()[0].previous.global_volume, Volume::FULL);
    assert_eq!(changes.borrow()[0].current.global_volume, Volume::SILENT);
    assert_eq!(changes.borrow()[1].previous.global_volume, Volume::SILENT);
    assert_eq!(changes.borrow()[1].current.global_volume.value(), HALF_VOLUME);
}

#[test]
fn change_handler_disconnection_is_owner_specific_and_weak_capture_releases_controller() {
    let context = MainContext::new();
    let controller = AudioController::new(mixer(), &context);
    let other = AudioController::new(mixer(), &context);
    let weak = controller.downgrade();
    let captured = weak.clone();
    let handler = controller.connect_changed(move |_| {
        let _keep = &captured;
        panic!("disconnected handler ran");
    });
    let foreign = other.connect_changed(|_| {});
    assert!(!controller.disconnect_changed(foreign));
    assert!(controller.disconnect_changed(handler));
    assert!(!controller.disconnect_changed(handler));
    let _future = controller.request(AudioCommand::SetGlobalVolume(Volume::SILENT));
    context.iteration().unwrap();
    drop(controller);
    assert!(weak.upgrade().is_none());
}
