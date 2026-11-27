//! Module: hex_toolkit.tests.verify_hex.a3.bridge_resample
//! Purpose: Prove bridge rate conversion on native batches: ring-to-native playback with EOF
//! tails, native-to-ring capture, rate admission at Info, recovery of converter storage, the
//! integer codecs around conversion and publication waits that reuse processed samples.
//! Created: 2026-11-25
//! Architecture: The bridge output is compared with an independent converter fed the same
//! frames in one pass (conversion is chunking-independent), so the expected native or ring
//! samples are exact; the fake supplies the native side at 48 kHz, the ring runs at 44.1 kHz.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_WRITEI};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakePcm};
use crate::hex_a3_support::{
    BUFFER, CHANNELS, Codec, DEVICE, FLOAT, INTEGER_CODECS, OPAQUE_PADDING, PERIOD, RATE,
    RING_RATE, S16, STEREO, card_with, converter, drive, drive_with, finish, last_errno, plan,
    poll_once, poll_until, running, signal, spec, successes,
};
use hex_toolkit::{
    AudioPcmBridgeCompletion, AudioPcmBridgeEndpoint, AudioPcmBridgeFailure,
    AudioPcmBridgeFailureCause, AudioPcmBridgeFuture, AudioPcmBridgeRecovery, AudioPcmBridgeStop,
    AudioPcmBridgeStorage, AudioPcmDirection, AudioPcmFormat, AudioPcmWorker, PcmResampleBlocked,
    PcmResampleState, PcmUnderflow, pcm_notified_stream,
};

const RING_FRAMES: usize = 441;
const SCRATCH_FRAMES: usize = 4_096;
const DOUBLE_RATE: u32 = 2 * RING_RATE;
const HALF: f32 = 0.5;
const RAMP: u64 = 64;

fn endpoint_pcm(direction: AudioPcmDirection) -> (FakeCard, FakePcm) {
    let card = card_with(spec(direction));
    let pcm = card.pcm(DEVICE, direction);
    (card, pcm)
}

/// Every READI attempt, successful or not.
fn read_calls(pcm: &FakePcm) -> usize {
    pcm.calls()
        .iter()
        .filter(|call| call.command == PCM_READI)
        .count()
}

/// One-pass conversion of input with its finite tail.
fn reference(source_rate: u32, destination_rate: u32, input: &[f32]) -> Vec<f32> {
    let mut conversion = converter(source_rate, destination_rate);
    let mut scratch = vec![0.0; SCRATCH_FRAMES * CHANNELS];
    let mut output = Vec::new();
    let mut offset = 0;
    loop {
        let progress = conversion
            .process(&input[offset * CHANNELS..], &mut scratch)
            .unwrap();
        output.extend_from_slice(&scratch[..progress.output_produced * CHANNELS]);
        offset += progress.input_consumed;
        if progress.blocked == PcmResampleBlocked::Input && offset * CHANNELS == input.len() {
            break;
        }
    }
    loop {
        let progress = conversion.finish(&mut scratch).unwrap();
        output.extend_from_slice(&scratch[..progress.output_produced * CHANNELS]);
        if progress.blocked == PcmResampleBlocked::Finished {
            return output;
        }
    }
}

fn bridge(
    worker: &AudioPcmWorker,
    endpoint: AudioPcmBridgeEndpoint,
    codec: Codec,
) -> AudioPcmBridgeFuture {
    AudioPcmBridgeFuture::with_format(worker, endpoint, PERIOD, codec.format, false)
        .expect("bridge admitted")
}

fn completed(
    result: Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>,
) -> AudioPcmBridgeCompletion {
    result.unwrap_or_else(|failure| panic!("expected completion, got {failure:?}"))
}

fn failed(
    result: Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>,
) -> (AudioPcmBridgeFailureCause, AudioPcmBridgeRecovery) {
    match result {
        Err(AudioPcmBridgeFailure::Failed { cause, recovery }) => (cause, recovery),
        other => panic!("expected failure, got {other:?}"),
    }
}

/// Scripted capture bytes for normalized raw in codec (opaque padding where unused).
fn scripted(codec: Codec, raw: &[f32]) -> Vec<u8> {
    if codec.format == AudioPcmFormat::FloatLe {
        return codec.native_bytes(raw);
    }
    let words: Vec<i64> = raw.iter().map(|&value| codec.encode(value)).collect();
    codec.bytes(&words, OPAQUE_PADDING)
}

/// Converted playback through codec matches the one-pass conversion, encoded canonically.
fn resampled_playback(codec: Codec) {
    let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, codec.format, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let raw = signal(RING_FRAMES, 51);
    producer.push_interleaved(&raw).unwrap();
    drop(producer);
    let mut bridge = bridge(&worker, AudioPcmBridgeEndpoint::Playback(consumer), codec);
    bridge
        .enable_resampling(converter(RING_RATE, RATE))
        .unwrap();
    let completion = completed(drive(&mut bridge, &pcm));
    assert_eq!(
        completion.reason,
        AudioPcmBridgeStop::PlaybackProducerDrained
    );
    let expected = reference(RING_RATE, RATE, &raw);
    let written = pcm.written()[BUFFER * CHANNELS * codec.sample_bytes..].to_vec();
    assert_eq!(written, codec.native_bytes(&expected), "{:?}", codec.format);
    let progress = completion.recovery.progress;
    let resampling = completion.recovery.resampling.expect("converter returns");
    assert_eq!(progress.playback_frames_dequeued, RING_FRAMES as u64);
    assert_eq!(
        progress.native_frames_confirmed,
        (expected.len() / CHANNELS) as u64
    );
    assert_eq!(
        resampling.converter.output_frames(),
        progress.native_frames_confirmed
    );
    assert_eq!(resampling.converter.input_frames(), RING_FRAMES as u64);
    assert_eq!(resampling.converter.state(), PcmResampleState::Finished);
    assert!(resampling.input_closed);
    assert_eq!(resampling.side_pending_frames, 0);
    finish(worker);
}

/// Converted capture through codec publishes the one-pass conversion of the decoded frames.
fn resampled_capture(codec: Codec) {
    let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
    let raw = signal(BUFFER, 53);
    let bytes = scripted(codec, &raw);
    pcm.push_capture(&bytes);
    let worker = running(&pcm, codec.format, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, BUFFER).unwrap();
    let mut bridge = bridge(&worker, AudioPcmBridgeEndpoint::Capture(producer), codec);
    bridge
        .enable_resampling(converter(RATE, RING_RATE))
        .unwrap();
    let end = bridge.capture_input_end().unwrap();
    pcm.advance(2 * PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| successes(&pcm, PCM_READI) == 2 && last_errno(&pcm, PCM_READI) == Some(Some(EAGAIN))
    ));
    end.finish();
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
    let decoded = codec.decoded(&bytes[..2 * PERIOD * CHANNELS * codec.sample_bytes]);
    let expected = reference(RATE, RING_RATE, &decoded);
    let mut output = vec![0.0; BUFFER * CHANNELS];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        output[..read.frames_read * CHANNELS],
        expected,
        "{:?}",
        codec.format
    );
    let progress = completion.recovery.progress;
    let resampling = completion.recovery.resampling.expect("converter returns");
    assert_eq!(progress.native_frames_validated, 2 * PERIOD as u64);
    assert_eq!(progress.capture_frames_published, read.frames_read as u64);
    assert_eq!(resampling.converter.input_frames(), 2 * PERIOD as u64);
    assert!(resampling.input_closed);
    assert_eq!(
        successes(&pcm, PCM_READI),
        2,
        "the tail needs no further native read"
    );
    finish(worker);
}

#[test]
fn float_playback_conversion_feeds_native_batches_and_flushes_the_eof_tail() {
    resampled_playback(FLOAT);
    assert_clean_process();
}

#[test]
fn float_capture_conversion_publishes_converted_batches_and_the_eof_tail() {
    resampled_capture(FLOAT);
    assert_clean_process();
}

#[test]
fn integer_codecs_wrap_conversion_in_the_normalized_domain_both_ways() {
    for codec in INTEGER_CODECS {
        resampled_playback(codec);
        resampled_capture(codec);
    }
    assert_clean_process();
}

#[test]
fn converter_rates_are_checked_against_the_accepted_native_rate_at_info() {
    for (codec, direction) in [FLOAT, S16].into_iter().flat_map(|codec| {
        [AudioPcmDirection::Playback, AudioPcmDirection::Capture]
            .map(|direction| (codec, direction))
    }) {
        let (_card, pcm) = endpoint_pcm(direction);
        let worker = running(&pcm, codec.format, false);
        let (producer, consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
        let (endpoint, conversion) = match direction {
            AudioPcmDirection::Playback => (
                AudioPcmBridgeEndpoint::Playback(consumer),
                converter(RING_RATE, DOUBLE_RATE),
            ),
            AudioPcmDirection::Capture => (
                AudioPcmBridgeEndpoint::Capture(producer),
                converter(DOUBLE_RATE, RING_RATE),
            ),
        };
        let mut bridge = bridge(&worker, endpoint, codec);
        bridge.enable_resampling(conversion).unwrap();
        pcm.clear_calls();
        let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
        assert!(
            matches!(cause, AudioPcmBridgeFailureCause::ConfigurationMismatch),
            "{:?} {direction:?}",
            codec.format
        );
        assert!(pcm.calls().is_empty());
        let resampling = recovery.resampling.expect("unused converter returns");
        assert_eq!(resampling.converter.input_frames(), 0);
        assert_eq!(resampling.converter.state(), PcmResampleState::Open);
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn playback_conversion_xrun_keeps_converter_side_storage_and_native_prefix() {
    for codec in [FLOAT, S16] {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, false);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        producer.push_interleaved(&signal(RING_FRAMES, 55)).unwrap();
        let mut bridge = AudioPcmBridgeFuture::with_format(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            2 * PERIOD,
            codec.format,
            false,
        )
        .unwrap();
        bridge
            .enable_resampling(converter(RING_RATE, RATE))
            .unwrap();
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
        ));
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_WRITEI) == 2
        ));
        pcm.force_xrun().unwrap();
        let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
        assert!(matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary));
        assert_eq!(recovery.progress.native_frames_confirmed, PERIOD as u64);
        assert_eq!(recovery.pending_offset_frames, PERIOD);
        assert_eq!(
            recovery.pending_offset_frames + recovery.pending_frames,
            recovery.buffer.len() / CHANNELS,
            "the converted batch and its unaccepted suffix"
        );
        let resampling = recovery.resampling.expect("converter returns");
        assert!(!resampling.input_closed);
        assert_eq!(
            resampling.side_offset_frames + resampling.side_pending_frames,
            resampling.side_buffer.len() / CHANNELS,
            "ring-rate input and its unconsumed suffix"
        );
        assert_eq!(
            resampling.converter.output_frames(),
            (recovery.buffer.len() / CHANNELS) as u64,
            "one converted batch, nothing produced twice"
        );
        let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
            panic!("native storage");
        };
        assert_eq!(native.progress.confirmed_frames, PERIOD);
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn capture_conversion_waits_for_whole_publication_reusing_processed_samples() {
    for codec in [FLOAT, S16] {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        let raw = signal(BUFFER, 57);
        pcm.push_capture(&scripted(codec, &raw));
        let worker = running(&pcm, codec.format, false);
        let (producer, mut consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
        let mut bridge = bridge(&worker, AudioPcmBridgeEndpoint::Capture(producer), codec);
        bridge
            .enable_resampling(converter(RATE, RING_RATE))
            .unwrap();
        bridge.replace_processing_plan(Some(plan(1.0))).unwrap();
        bridge.enable_ramp(RAMP).unwrap();
        bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
        pcm.advance(2 * PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_READI) == 2
        ));
        let published = bridge.progress().capture_frames_published;
        assert!(
            published > 0 && published < PERIOD as u64,
            "{:?}",
            codec.format
        );
        let committed = bridge.ramp_snapshot().unwrap().completed_frames();
        assert_eq!(committed, published.min(RAMP), "commits follow publication");
        assert!(poll_once(&mut bridge).is_pending());
        assert!(poll_once(&mut bridge).is_pending());
        assert_eq!(read_calls(&pcm), 2, "the waiting batch is not reread");
        assert_eq!(bridge.progress().capture_frames_published, published);
        assert_eq!(
            bridge.ramp_snapshot().unwrap().completed_frames(),
            committed
        );
        let mut output = vec![0.0; PERIOD * CHANNELS];
        let read = consumer
            .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        assert_eq!(read.frames_read as u64, published);
        assert!(poll_until(
            &mut bridge,
            || {},
            |bridge| bridge.progress().capture_frames_published > published
        ));
        assert_eq!(
            successes(&pcm, PCM_READI),
            2,
            "publication reused processed samples (a later read may be pending, not repeated)"
        );
        bridge.cancellation().cancel();
        let completion = completed(drive_with(&mut bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
        let resampling = completion.recovery.resampling.expect("converter returns");
        assert!(
            !resampling.input_closed,
            "cancellation does not flush the converter"
        );
        assert_ne!(resampling.converter.state(), PcmResampleState::Finished);
        finish(worker);
    }
    assert_clean_process();
}
