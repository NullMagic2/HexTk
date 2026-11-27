//! Module: hex_toolkit.tests.verify_hex.a3.bridge_codec
//! Purpose: Prove the normalized integer bridges (S16, S32, padded S24, packed S24) on native
//! batches: full-precision admission, asymmetric ties-away encoding, sign-extending decoding,
//! ramp-before-encode ordering and recovery of native and normalized storage.
//! Created: 2026-11-25
//! Architecture: One fake endpoint per format; written bytes are decoded from the fake's log
//! and captured bytes are scripted into it. Expected words follow the documented scale rules:
//! negative values use 2^(bits-1), positive 2^(bits-1)-1, rounding half away from zero.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_WRITEI};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakePcm};
use crate::hex_a3_support::{
    BUFFER, CHANNELS, Codec, DEVICE, INTEGER_CODECS, OPAQUE_PADDING, PERIOD, STEREO, card_with,
    drive, drive_with, finish, last_errno, plan, poll_until, running, signal, spec, successes,
};
use hex_toolkit::{
    AudioPcmBridgeCompletion, AudioPcmBridgeEndpoint, AudioPcmBridgeFailure,
    AudioPcmBridgeFailureCause, AudioPcmBridgeFuture, AudioPcmBridgeRecovery, AudioPcmBridgeStop,
    AudioPcmBridgeStorage, AudioPcmDirection, AudioPcmFormat, AudioPcmStreamingTermination,
    AudioPcmWorker, AudioPcmWorkerReply, PcmUnderflow, pcm_notified_stream,
};

const FRAMES: usize = 4;
const NORMALIZED: [f32; FRAMES * CHANNELS] = [1.0, -1.0, 0.5, -0.5, 0.25, -0.25, 0.0, -0.0];
/// Smallest positive subnormal: far below half a quantization step, so it encodes as zero.
const SUBNORMAL_BITS: u32 = 1;
const HALF: f32 = 0.5;
const REDUCED_BITS: u32 = 12;

/// A fresh card and its device-0 endpoint for one direction.
fn endpoint_pcm(direction: AudioPcmDirection) -> (FakeCard, FakePcm) {
    let card = card_with(spec(direction));
    let pcm = card.pcm(DEVICE, direction);
    (card, pcm)
}

fn normalized() -> Vec<f32> {
    let mut samples = NORMALIZED.to_vec();
    samples[FRAMES * CHANNELS - 1] = f32::from_bits(SUBNORMAL_BITS);
    samples
}

fn integer_bridge(
    worker: &AudioPcmWorker,
    endpoint: AudioPcmBridgeEndpoint,
    batch: usize,
    codec: Codec,
) -> AudioPcmBridgeFuture {
    AudioPcmBridgeFuture::with_format(worker, endpoint, batch, codec.format, false)
        .expect("integer bridge admitted")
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

/// Native words of a sample reply, whatever its integer container.
fn reply_words(codec: Codec, reply: &AudioPcmWorkerReply) -> Vec<i64> {
    match reply {
        AudioPcmWorkerReply::IntegerTransferred { buffer, .. } => {
            buffer.iter().map(|&word| i64::from(word)).collect()
        }
        AudioPcmWorkerReply::Integer32Transferred { buffer, .. }
        | AudioPcmWorkerReply::Padded24Transferred { buffer, .. } => {
            buffer.iter().map(|&word| i64::from(word)).collect()
        }
        AudioPcmWorkerReply::Packed24Transferred { buffer, .. } => {
            let bytes: Vec<u8> = buffer.iter().flatten().copied().collect();
            codec.words(&bytes)
        }
        other => panic!("integer reply expected, got {other:?}"),
    }
}

fn written_after_prefill(pcm: &FakePcm, codec: Codec) -> Vec<i64> {
    codec.words(&pcm.written()[BUFFER * CHANNELS * codec.sample_bytes..])
}

#[test]
fn integer_playback_bridges_encode_full_scale_asymmetrically_with_ties_away() {
    for codec in INTEGER_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, false);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, FRAMES).unwrap();
        let samples = normalized();
        producer.push_interleaved(&samples).unwrap();
        drop(producer);
        let mut bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            FRAMES,
            codec,
        );
        let completion = completed(drive(&mut bridge, &pcm));
        assert_eq!(
            completion.reason,
            AudioPcmBridgeStop::PlaybackProducerDrained
        );
        let expected: Vec<i64> = samples.iter().map(|&value| codec.encode(value)).collect();
        assert_eq!(
            written_after_prefill(&pcm, codec),
            expected,
            "{:?}",
            codec.format
        );
        let maximum = (1i64 << (codec.bits - 1)) - 1;
        assert_eq!(
            expected[..2],
            [maximum, -maximum - 1],
            "no clipping at full scale"
        );
        assert_eq!(
            expected[6..],
            [0, 0],
            "signed zero and subnormal encode as zero"
        );
        if codec.format == AudioPcmFormat::Signed24Le {
            let containers = &pcm.written()[BUFFER * CHANNELS * codec.sample_bytes..];
            let negative_full_scale = &containers[codec.sample_bytes..2 * codec.sample_bytes];
            assert_eq!(
                negative_full_scale,
                (-(1i32 << (codec.bits - 1))).to_le_bytes(),
                "padded S24 negative words are canonically sign-extended"
            );
        }
        assert_eq!(
            completion.recovery.progress.native_frames_confirmed,
            FRAMES as u64
        );
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn integer_capture_bridges_decode_confirmed_words_and_ignore_padding_bytes() {
    for codec in INTEGER_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        let words = codec.capture_words();
        pcm.push_capture(&codec.bytes(&words, OPAQUE_PADDING));
        let worker = running(&pcm, codec.format, false);
        let (producer, mut consumer) = pcm_notified_stream(&STEREO, FRAMES).unwrap();
        let mut bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            FRAMES,
            codec,
        );
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |bridge| bridge.progress().capture_frames_published == FRAMES as u64
        ));
        assert_eq!(
            successes(&pcm, PCM_READI),
            1,
            "a full ring admits no reread"
        );
        let mut output = vec![0.0; FRAMES * CHANNELS];
        let read = consumer
            .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        assert_eq!(read.frames_read, FRAMES);
        let expected: Vec<f32> = words.iter().map(|&word| codec.decode(word)).collect();
        assert_eq!(output, expected, "{:?}", codec.format);
        assert_eq!(output[..4], [1.0, -1.0, codec.decode(words[2]), -0.5]);
        bridge.cancellation().cancel();
        let completion = completed(drive_with(&mut bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn integer_bridges_refuse_reduced_precision_configurations_before_any_sample() {
    for codec in INTEGER_CODECS {
        for direction in [AudioPcmDirection::Playback, AudioPcmDirection::Capture] {
            let card = card_with(spec(direction).significant_bits(REDUCED_BITS));
            let pcm = card.pcm(DEVICE, direction);
            let worker = running(&pcm, codec.format, false);
            let (mut producer, consumer) = pcm_notified_stream(&STEREO, FRAMES).unwrap();
            producer.push_interleaved(&normalized()).unwrap();
            let endpoint = match direction {
                AudioPcmDirection::Playback => AudioPcmBridgeEndpoint::Playback(consumer),
                AudioPcmDirection::Capture => AudioPcmBridgeEndpoint::Capture(producer),
            };
            pcm.clear_calls();
            let mut bridge = integer_bridge(&worker, endpoint, FRAMES, codec);
            let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
            assert!(
                matches!(cause, AudioPcmBridgeFailureCause::ConfigurationMismatch),
                "{:?} {direction:?}",
                codec.format
            );
            assert!(pcm.calls().is_empty(), "no native sample call");
            assert_eq!(recovery.progress, Default::default());
            assert_eq!(
                recovery.endpoint.direction(),
                direction,
                "the endpoint returns"
            );
            finish(worker);
        }
    }
    assert_clean_process();
}

#[test]
fn integer_playback_xrun_keeps_native_words_normalized_raw_and_the_pending_suffix() {
    for codec in INTEGER_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, false);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, 2 * PERIOD).unwrap();
        let raw = signal(2 * PERIOD, 21);
        producer.push_interleaved(&raw).unwrap();
        let mut bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            2 * PERIOD,
            codec,
        );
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
        assert_eq!(
            recovery.buffer, raw,
            "{:?}: normalized raw batch",
            codec.format
        );
        assert_eq!(
            (recovery.pending_offset_frames, recovery.pending_frames),
            (PERIOD, PERIOD)
        );
        let encoded: Vec<i64> = raw.iter().map(|&value| codec.encode(value)).collect();
        let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
            panic!("native storage");
        };
        assert_eq!(native.progress.confirmed_frames, PERIOD);
        assert_eq!(
            reply_words(codec, &native.reply),
            encoded,
            "native words stay owned"
        );
        assert_eq!(
            written_after_prefill(&pcm, codec),
            encoded[..PERIOD * CHANNELS]
        );
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn integer_capture_cancel_and_eof_recover_native_records_and_decoded_prefixes() {
    for codec in INTEGER_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        let words: Vec<i64> = signal(BUFFER, 23)
            .iter()
            .map(|&value| codec.encode(value))
            .collect();
        pcm.push_capture(&codec.bytes(&words, OPAQUE_PADDING));
        let worker = running(&pcm, codec.format, false);
        let (producer, mut consumer) = pcm_notified_stream(&STEREO, BUFFER).unwrap();
        let mut bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            2 * PERIOD,
            codec,
        );
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_READI) == 1
        ));
        bridge.cancellation().cancel();
        let completion = completed(drive_with(&mut bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
        let recovery = completion.recovery;
        let decoded: Vec<f32> = words[..PERIOD * CHANNELS]
            .iter()
            .map(|&word| codec.decode(word))
            .collect();
        assert_eq!(recovery.buffer, decoded, "{:?}", codec.format);
        assert_eq!(
            (recovery.pending_offset_frames, recovery.pending_frames),
            (0, PERIOD)
        );
        let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
            panic!("native storage");
        };
        assert_eq!(
            native.progress.termination,
            AudioPcmStreamingTermination::Cancelled
        );
        let native_words = reply_words(codec, &native.reply);
        assert_eq!(
            native_words.len(),
            2 * PERIOD * CHANNELS,
            "the whole original request"
        );
        let expected_prefix: Vec<i64> = if codec.format == AudioPcmFormat::Signed24Le {
            codec.words(&codec.bytes(&words[..PERIOD * CHANNELS], OPAQUE_PADDING))
        } else {
            words[..PERIOD * CHANNELS].to_vec()
        };
        assert_eq!(
            native_words[..PERIOD * CHANNELS],
            expected_prefix,
            "raw records untouched"
        );
        let AudioPcmBridgeEndpoint::Capture(producer) = recovery.endpoint else {
            panic!("capture endpoint");
        };
        let mut eof_bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            2 * PERIOD,
            codec,
        );
        let end = eof_bridge.capture_input_end().unwrap();
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut eof_bridge,
            || {},
            |_| successes(&pcm, PCM_READI) == 2
        ));
        end.finish();
        let completion = completed(drive_with(&mut eof_bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
        assert_eq!(
            completion.recovery.progress.capture_frames_published,
            PERIOD as u64
        );
        let mut output = vec![0.0; PERIOD * CHANNELS];
        let read = consumer
            .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        assert_eq!(read.frames_read, PERIOD);
        let second: Vec<f32> = words[PERIOD * CHANNELS..2 * PERIOD * CHANNELS]
            .iter()
            .map(|&word| codec.decode(word))
            .collect();
        assert_eq!(output, second, "EOF publishes the decoded prefix once");
        assert_eq!(successes(&pcm, PCM_READI), 2, "no reread or redecode");
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn integer_playback_applies_processing_and_ramps_before_encoding() {
    for codec in INTEGER_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, false);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, FRAMES).unwrap();
        let samples = normalized();
        producer.push_interleaved(&samples).unwrap();
        drop(producer);
        let mut bridge = integer_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            FRAMES,
            codec,
        );
        bridge.replace_processing_plan(Some(plan(1.0))).unwrap();
        bridge.enable_ramp(FRAMES as u64).unwrap();
        bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
        let completion = completed(drive(&mut bridge, &pcm));
        let expected: Vec<i64> = samples
            .chunks_exact(CHANNELS)
            .enumerate()
            .flat_map(|(index, frame)| {
                let gain = 1.0 - 0.5 * (index + 1) as f64 / FRAMES as f64;
                frame
                    .iter()
                    .map(move |&value| codec.encode((f64::from(value) * gain) as f32))
            })
            .collect();
        assert_eq!(
            written_after_prefill(&pcm, codec),
            expected,
            "{:?}",
            codec.format
        );
        let ramp = completion.recovery.ramp.unwrap().snapshot();
        assert_eq!(
            ramp.completed_frames(),
            FRAMES as u64,
            "commits accepted frames only"
        );
        assert_eq!(ramp.current_gains(), &[0.5, 0.5]);
        assert_eq!(
            completion.recovery.progress.processing_frames,
            FRAMES as u64
        );
        finish(worker);
    }
    assert_clean_process();
}
