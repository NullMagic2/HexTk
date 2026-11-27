//! Module: hex_toolkit.tests.verify_hex.h02b.control_life
//! Purpose: Prove control-side lifecycles that need no sound device: PCM endpoint enumeration
//! requests on the bounded control worker, NativeMixer attachment refusing missing bindings
//! before any worker request, and dB metadata snapshots that outlive their source words.
//! Created: 2026-11-25
//! Architecture: Control workers run gated factories that refuse without building a node path;
//! dB metadata is parsed from caller-built TLV words. No /dev/snd node is opened or written.

use crate::hex_h02b_support::{
    RefusingControl, assert_no_sound_node, control_threads, counting_waker, eventually, poll_once,
    wait,
};
use hex_toolkit::{
    AudioControlDbFormat, AudioControlDbGain, AudioControlDbMetadata, AudioControlDbRounding,
    AudioControlIntegerRange, AudioDeviceCard, AudioDeviceError, AudioDeviceRejection,
    AudioDeviceRequest, AudioDeviceWorkerError, MAX_AUDIO_DEVICE_REQUESTS, NativeMixer,
    NativeMixerError,
};
use std::error::Error;
use std::sync::Arc;
use std::task::Poll;

const DB_SCALE: u32 = 1;
const DB_MINMAX_MUTE: u32 = 5;
const DB_PAYLOAD_BYTES: u32 = 8;
const SCALE_MUTE_FLAG: u32 = 0x1_0000;
const HDA_MAXIMUM: i64 = 87;
const HDA_MINIMUM_DB: i32 = -6_525;
const HDA_STEP_DB: u32 = 75;
const WIDE_MINIMUM_DB: i32 = -4_000;
const WIDE_MAXIMUM_DB: i32 = 0;
const WIDE_MAXIMUM: i64 = 40;
const CARD_INDEX: u32 = 0;

fn card() -> AudioDeviceCard {
    AudioDeviceCard {
        card_index: CARD_INDEX,
        id: "Hex".into(),
        driver: "HexDriver".into(),
        name: "Hex card".into(),
        long_name: "Hex verification card".into(),
        mixer_name: "Hex mixer".into(),
        components: String::new(),
    }
}

fn initialization_source(error: AudioDeviceWorkerError) -> Arc<AudioDeviceError> {
    match error {
        AudioDeviceWorkerError::InitializationFailed(source) => source,
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
}

/// Every finite raw level, its dB gain and the raw level selected back for that gain.
fn round_trips(metadata: &AudioControlDbMetadata) -> Vec<(i64, AudioControlDbGain, i64)> {
    let range = metadata.raw_range();
    (range.minimum..=range.maximum)
        .map(|raw| {
            let gain = metadata.gain_at(raw).unwrap();
            let back = metadata
                .raw_for_gain(gain, AudioControlDbRounding::Nearest)
                .unwrap();
            (raw, gain, back)
        })
        .collect()
}

#[test]
fn pcm_endpoint_enumeration_requests_follow_the_control_worker_lifecycle() {
    let baseline = control_threads();
    let refusing = RefusingControl::new();
    let worker = refusing.worker.clone();
    let mut listing = worker.submit(AudioDeviceRequest::ListPcmEndpoints).unwrap();
    let mut card_info = worker.submit(AudioDeviceRequest::CardInfo).unwrap();
    let mut cancelled = worker.submit(AudioDeviceRequest::ListPcmEndpoints).unwrap();
    assert!(cancelled.cancel(), "queued enumeration was not removable");
    assert!(matches!(
        wait(&mut cancelled),
        Err(AudioDeviceWorkerError::Cancelled)
    ));
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut listing, &waker).is_pending());
    refusing.gate.release();
    assert!(eventually(|| wake.count() == 1), "the waiter was not woken");
    let first = initialization_source(wait(&mut listing).unwrap_err());
    let second = initialization_source(wait(&mut card_info).unwrap_err());
    assert!(Arc::ptr_eq(&first, &second));
    assert!(matches!(*first, AudioDeviceError::InvalidCardIndex));
    // Later enumeration is refused at admission with the original request and cause.
    let rejected = worker
        .submit(AudioDeviceRequest::ListPcmEndpoints)
        .err()
        .expect("a failed worker admitted enumeration");
    match rejected.reason() {
        AudioDeviceRejection::InitializationFailed(source) => assert!(Arc::ptr_eq(source, &first)),
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
    assert!(matches!(
        rejected.into_parts().0,
        AudioDeviceRequest::ListPcmEndpoints
    ));
    let weak = worker.downgrade();
    drop(worker);
    assert!(weak.upgrade().is_some(), "another owner is still alive");
    drop(refusing);
    assert!(weak.upgrade().is_none());
    // A queued enumeration whose last owner drops completes WorkerDropped, not hanging.
    let refusing = RefusingControl::new();
    let mut orphaned = refusing
        .worker
        .submit(AudioDeviceRequest::ListPcmEndpoints)
        .unwrap();
    let RefusingControl { worker, gate, .. } = refusing;
    drop(worker);
    assert!(matches!(
        wait(&mut orphaned),
        Err(AudioDeviceWorkerError::WorkerDropped)
    ));
    drop(gate);
    assert!(
        eventually(|| control_threads() <= baseline),
        "a control worker thread outlived its factory"
    );
    assert_no_sound_node();
}

#[test]
fn native_mixer_attachment_refuses_missing_bindings_before_any_worker_request() {
    let refusing = RefusingControl::new();
    let worker = refusing.worker.clone();
    drop(NativeMixer::attach(worker.clone(), card(), Vec::new()));
    let mut attach = NativeMixer::attach(worker.clone(), card(), Vec::new());
    let (_, waker) = counting_waker();
    // The factory is still blocked, so a ready result cannot have waited for the worker.
    let failure = match poll_once(&mut attach, &waker) {
        Poll::Ready(Err(failure)) => failure,
        Poll::Ready(Ok(_)) => panic!("an attachment without bindings succeeded"),
        Poll::Pending => panic!("the binding refusal waited for the worker"),
    };
    assert!(matches!(failure.cause, NativeMixerError::InvalidBindings));
    assert!(failure.confirmed.is_empty() && failure.indeterminate.is_none());
    assert!(failure.source().is_some());
    assert!(failure.to_string().contains("0 confirmed writes"));
    let again = wait(&mut attach).err().unwrap();
    assert!(matches!(again.cause, NativeMixerError::AlreadyTaken));
    // Admission is untouched: every request slot is still free.
    let mut admitted: Vec<_> = (0..MAX_AUDIO_DEVICE_REQUESTS)
        .map(|_| worker.submit(AudioDeviceRequest::CardInfo).unwrap())
        .collect();
    let full = worker.submit(AudioDeviceRequest::CardInfo).err().unwrap();
    assert!(matches!(full.reason(), AudioDeviceRejection::Backpressure));
    refusing.gate.release();
    for future in &mut admitted {
        assert!(matches!(
            wait(future),
            Err(AudioDeviceWorkerError::InitializationFailed(_))
        ));
    }
    // The same refusal precedes the worker's own failure afterwards.
    let late = wait(&mut NativeMixer::attach(worker, card(), Vec::new()))
        .err()
        .unwrap();
    assert!(matches!(late.cause, NativeMixerError::InvalidBindings));
    assert_no_sound_node();
}

#[test]
fn db_metadata_snapshots_outlive_their_words_and_convert_identically_on_every_thread() {
    let hda = AudioControlIntegerRange {
        minimum: 0,
        maximum: HDA_MAXIMUM,
        step: 0,
    };
    let mut words = vec![
        DB_SCALE,
        DB_PAYLOAD_BYTES,
        HDA_MINIMUM_DB as u32,
        HDA_STEP_DB | SCALE_MUTE_FLAG,
    ];
    let metadata = AudioControlDbMetadata::from_tlv(hda, &words).unwrap();
    let reparsed = AudioControlDbMetadata::from_tlv(hda, &words).unwrap();
    let expected = round_trips(&metadata);
    let finite = metadata.finite_range().unwrap();
    // Scrubbing and dropping the source words changes nothing in the snapshot.
    words.fill(0);
    drop(words);
    assert_eq!(metadata, reparsed);
    assert_eq!(round_trips(&metadata), expected);
    assert_eq!(metadata.finite_range().unwrap(), finite);
    assert_eq!(expected[0].1, AudioControlDbGain::Mute);
    assert!(expected.iter().all(|(raw, _, back)| raw == back));
    let moved = metadata.clone();
    let from_thread = std::thread::spawn(move || (round_trips(&moved), moved.format()))
        .join()
        .unwrap();
    assert_eq!(from_thread, (expected, AudioControlDbFormat::Scale));
    // The same words over a different native range form a different, independent snapshot.
    let wide = AudioControlIntegerRange {
        minimum: 0,
        maximum: WIDE_MAXIMUM,
        step: 0,
    };
    let minmax = vec![
        DB_MINMAX_MUTE,
        DB_PAYLOAD_BYTES,
        WIDE_MINIMUM_DB as u32,
        WIDE_MAXIMUM_DB as u32,
    ];
    let other = AudioControlDbMetadata::from_tlv(wide, &minmax).unwrap();
    assert_ne!(other, metadata);
    assert_eq!(other.format(), AudioControlDbFormat::MinMaxMute);
    assert!(other.has_mute() && metadata.has_mute());
    assert_eq!(metadata.raw_range(), hda);
    assert_eq!(other.raw_range(), wide);
}
