//! Module: hex_toolkit.tests.verify_hex.a3.bridge_planar
//! Purpose: Prove the non-interleaved bridges for every coded format: deinterleaved native
//! planes, trusted capture prefixes, access admission, plane recovery and rate domains.
//! Created: 2026-11-25
//! Architecture: Workers negotiate RW_NONINTERLEAVED on fake endpoints; the fake interleaves
//! WRITEN planes into its byte log and splits scripted capture bytes into READN planes, so a
//! test compares interleaved native bytes with the codec's canonical encoding.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_READN, PCM_WRITEI, PCM_WRITEN};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakePcm};
use crate::hex_a3_support::{
    ALL_CODECS, BUFFER, CHANNELS, Codec, DEVICE, OPAQUE_PADDING, PERIOD, RATE, RING_RATE, STEREO,
    SWAPPED, card_with, converter, drive, drive_with, finish, last_errno, plan, poll_until,
    refused, running, signal, spec, successes,
};
use hex_toolkit::{
    AudioPcmBridgeCompletion, AudioPcmBridgeCreateReason, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFailure, AudioPcmBridgeFailureCause, AudioPcmBridgeFuture,
    AudioPcmBridgeRecovery, AudioPcmBridgeStop, AudioPcmBridgeStorage, AudioPcmDirection,
    AudioPcmFormat, AudioPcmRejection, AudioPcmStreamingTermination, AudioPcmWorker,
    AudioPcmWorkerReply, MAX_PCM_RAMP_FRAMES, PcmUnderflow, pcm_notified_stream,
};

const HALF_PERIOD: usize = PERIOD / 2;
const RING_FRAMES: usize = 441;
const HALF: f32 = 0.5;
/// Full-scale frames: integer planes must hold the exact asymmetric extremes.
const FULL_SCALE: [f32; 4] = [1.0, -1.0, -1.0, 1.0];
const DOUBLE_RATE: u32 = 2 * RING_RATE;

fn endpoint_pcm(direction: AudioPcmDirection) -> (FakeCard, FakePcm) {
    let card = card_with(spec(direction));
    let pcm = card.pcm(DEVICE, direction);
    (card, pcm)
}

fn planar_bridge(
    worker: &AudioPcmWorker,
    endpoint: AudioPcmBridgeEndpoint,
    batch: usize,
    codec: Codec,
) -> AudioPcmBridgeFuture {
    AudioPcmBridgeFuture::with_format(worker, endpoint, batch, codec.format, true)
        .expect("planar bridge admitted")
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

fn interleave<T>(planes: &[Vec<T>], bytes: impl Fn(&T) -> Vec<u8>) -> Vec<u8> {
    let frames = planes.first().map_or(0, Vec::len);
    (0..frames)
        .flat_map(|frame| {
            planes
                .iter()
                .flat_map(|plane| bytes(&plane[frame]))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The native planes of a planar reply, interleaved back into native bytes.
fn planar_bytes(reply: &AudioPcmWorkerReply) -> Vec<u8> {
    match reply {
        AudioPcmWorkerReply::FloatPlanarTransferred { planes, .. } => {
            interleave(planes, |value| value.to_le_bytes().to_vec())
        }
        AudioPcmWorkerReply::IntegerPlanarTransferred { planes, .. } => {
            interleave(planes, |value| value.to_le_bytes().to_vec())
        }
        AudioPcmWorkerReply::Integer32PlanarTransferred { planes, .. }
        | AudioPcmWorkerReply::Padded24PlanarTransferred { planes, .. } => {
            interleave(planes, |value| value.to_le_bytes().to_vec())
        }
        AudioPcmWorkerReply::Packed24PlanarTransferred { planes, .. } => {
            interleave(planes, |value| value.to_vec())
        }
        other => panic!("planar reply expected, got {other:?}"),
    }
}

/// Scripted native capture bytes for raw: padded containers get an opaque upper byte.
fn scripted(codec: Codec, raw: &[f32]) -> Vec<u8> {
    if codec.format == AudioPcmFormat::FloatLe {
        return codec.native_bytes(raw);
    }
    let words: Vec<i64> = raw.iter().map(|&value| codec.encode(value)).collect();
    codec.bytes(&words, OPAQUE_PADDING)
}

fn after_prefill(pcm: &FakePcm, codec: Codec) -> Vec<u8> {
    pcm.written()[BUFFER * CHANNELS * codec.sample_bytes..].to_vec()
}

#[test]
fn planar_playback_bridges_deinterleave_every_format_into_native_planes() {
    for codec in ALL_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, true);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
        let mut raw = signal(PERIOD, 31);
        raw[..FULL_SCALE.len()].copy_from_slice(&FULL_SCALE);
        producer.push_interleaved(&raw).unwrap();
        drop(producer);
        pcm.clear_calls();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            HALF_PERIOD,
            codec,
        );
        let completion = completed(drive(&mut bridge, &pcm));
        assert_eq!(
            completion.reason,
            AudioPcmBridgeStop::PlaybackProducerDrained
        );
        assert_eq!(
            after_prefill(&pcm, codec),
            codec.native_bytes(&raw),
            "{:?}",
            codec.format
        );
        assert_eq!(successes(&pcm, PCM_WRITEN), PERIOD / HALF_PERIOD);
        assert_eq!(
            last_errno(&pcm, PCM_WRITEI),
            None,
            "never an interleaved transfer"
        );
        assert_eq!(
            completion.recovery.progress.native_frames_confirmed,
            PERIOD as u64
        );
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn planar_capture_bridges_copy_only_trusted_prefixes_into_flat_storage() {
    for codec in ALL_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        let raw = signal(BUFFER, 33);
        let bytes = scripted(codec, &raw);
        pcm.push_capture(&bytes);
        let worker = running(&pcm, codec.format, true);
        let (producer, mut consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            HALF_PERIOD,
            codec,
        );
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |bridge| bridge.progress().capture_frames_published == PERIOD as u64
        ));
        assert_eq!(successes(&pcm, PCM_READN), PERIOD / HALF_PERIOD);
        assert_eq!(last_errno(&pcm, PCM_READI), None);
        let mut output = vec![0.0; PERIOD * CHANNELS];
        let read = consumer
            .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        assert_eq!(read.frames_read, PERIOD);
        let expected = codec.decoded(&bytes[..PERIOD * CHANNELS * codec.sample_bytes]);
        assert_eq!(output, expected, "{:?}", codec.format);
        bridge.cancellation().cancel();
        let _ = drive_with(&mut bridge, || {});
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn planar_and_interleaved_bridges_refuse_the_other_access_and_wrong_maps() {
    let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
    let planar_worker = running(&pcm, AudioPcmFormat::Signed16Le, true);
    let (_producer, consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
    let rejection = refused(AudioPcmBridgeFuture::with_format(
        &planar_worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        HALF_PERIOD,
        AudioPcmFormat::Signed16Le,
        false,
    ));
    assert!(matches!(
        rejection.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongAccess)
    ));
    let rejection = refused(AudioPcmBridgeFuture::with_format(
        &planar_worker,
        rejection.endpoint,
        HALF_PERIOD,
        AudioPcmFormat::Signed32Le,
        true,
    ));
    assert!(matches!(
        rejection.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongFormat)
    ));
    let (_swapped_producer, swapped) = pcm_notified_stream(&SWAPPED, PERIOD).unwrap();
    pcm.clear_calls();
    let mut bridge = planar_bridge(
        &planar_worker,
        AudioPcmBridgeEndpoint::Playback(swapped),
        HALF_PERIOD,
        crate::hex_a3_support::S16,
    );
    let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
    assert!(matches!(
        cause,
        AudioPcmBridgeFailureCause::ConfigurationMismatch
    ));
    assert!(
        pcm.calls().is_empty(),
        "positions are checked before any plane is built"
    );
    assert_eq!(recovery.endpoint.channels(), &SWAPPED);
    finish(planar_worker);
    assert_clean_process();
}

#[test]
fn planar_playback_xrun_keeps_original_native_planes_beside_normalized_raw() {
    for codec in ALL_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, true);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, 2 * PERIOD).unwrap();
        let raw = signal(2 * PERIOD, 35);
        producer.push_interleaved(&raw).unwrap();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            2 * PERIOD,
            codec,
        );
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| last_errno(&pcm, PCM_WRITEN) == Some(Some(EAGAIN))
        ));
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_WRITEN) == 2
        ));
        pcm.force_xrun().unwrap();
        let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
        assert!(matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary));
        assert_eq!(recovery.buffer, raw, "{:?}", codec.format);
        assert_eq!(
            (recovery.pending_offset_frames, recovery.pending_frames),
            (PERIOD, PERIOD)
        );
        let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
            panic!("native storage");
        };
        let native_bytes = codec.native_bytes(&raw);
        assert_eq!(
            planar_bytes(&native.reply),
            native_bytes,
            "planes stay whole"
        );
        assert_eq!(
            after_prefill(&pcm, codec),
            native_bytes[..PERIOD * CHANNELS * codec.sample_bytes]
        );
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn planar_capture_cancel_keeps_the_outstanding_planes_and_the_decoded_prefix() {
    for codec in ALL_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        let raw = signal(BUFFER, 37);
        let bytes = scripted(codec, &raw);
        pcm.push_capture(&bytes);
        let worker = running(&pcm, codec.format, true);
        let (producer, _consumer) = pcm_notified_stream(&STEREO, BUFFER).unwrap();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            2 * PERIOD,
            codec,
        );
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_READN) == 1
        ));
        bridge.cancellation().cancel();
        let completion = completed(drive_with(&mut bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
        let recovery = completion.recovery;
        let prefix = &bytes[..PERIOD * CHANNELS * codec.sample_bytes];
        assert_eq!(recovery.buffer, codec.decoded(prefix), "{:?}", codec.format);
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
        let native_bytes = planar_bytes(&native.reply);
        assert_eq!(
            native_bytes.len(),
            2 * PERIOD * CHANNELS * codec.sample_bytes
        );
        assert_eq!(
            native_bytes[..prefix.len()],
            *prefix,
            "opaque bytes untouched"
        );
        finish(worker);
    }
    assert_clean_process();
}

#[test]
fn planar_resampling_keeps_native_playback_and_ring_publication_domains_apart() {
    for codec in ALL_CODECS {
        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, true);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        producer.push_interleaved(&signal(RING_FRAMES, 39)).unwrap();
        drop(producer);
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            PERIOD,
            codec,
        );
        bridge
            .enable_resampling(converter(RING_RATE, RATE))
            .unwrap();
        bridge.replace_processing_plan(Some(plan(1.0))).unwrap();
        bridge.enable_ramp(MAX_PCM_RAMP_FRAMES).unwrap();
        bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
        let completion = completed(drive(&mut bridge, &pcm));
        assert_eq!(
            completion.reason,
            AudioPcmBridgeStop::PlaybackProducerDrained
        );
        let progress = completion.recovery.progress;
        let resampling = completion.recovery.resampling.expect("converter returns");
        assert_eq!(progress.playback_frames_dequeued, RING_FRAMES as u64);
        assert_eq!(
            progress.native_frames_confirmed,
            resampling.converter.output_frames()
        );
        assert!(
            progress.native_frames_confirmed > RING_FRAMES as u64,
            "{:?}",
            codec.format
        );
        assert!(resampling.input_closed);
        let ramp = completion.recovery.ramp.unwrap().snapshot();
        assert_eq!(
            ramp.completed_frames(),
            progress.native_frames_confirmed,
            "playback ramps commit native frames"
        );
        let written = after_prefill(&pcm, codec).len() / (CHANNELS * codec.sample_bytes);
        assert_eq!(written as u64, progress.native_frames_confirmed);
        finish(worker);

        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Capture);
        pcm.push_capture(&scripted(codec, &signal(BUFFER, 41)));
        let worker = running(&pcm, codec.format, true);
        let (producer, _consumer) = pcm_notified_stream(&STEREO, BUFFER).unwrap();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            PERIOD,
            codec,
        );
        bridge
            .enable_resampling(converter(RATE, RING_RATE))
            .unwrap();
        bridge.replace_processing_plan(Some(plan(1.0))).unwrap();
        bridge.enable_ramp(MAX_PCM_RAMP_FRAMES).unwrap();
        let end = bridge.capture_input_end().unwrap();
        pcm.advance(2 * PERIOD as u64);
        assert!(poll_until(
            &mut bridge,
            || {},
            |_| successes(&pcm, PCM_READN) == 2
                && last_errno(&pcm, PCM_READN) == Some(Some(EAGAIN))
        ));
        end.finish();
        let completion = completed(drive_with(&mut bridge, || {}));
        assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
        let progress = completion.recovery.progress;
        let resampling = completion.recovery.resampling.expect("converter returns");
        assert_eq!(progress.native_frames_validated, 2 * PERIOD as u64);
        assert_eq!(
            progress.capture_frames_published,
            resampling.converter.output_frames()
        );
        assert!(resampling.input_closed, "EOF flushed the converter tail");
        let ramp = completion.recovery.ramp.unwrap().snapshot();
        assert_eq!(
            ramp.completed_frames(),
            0,
            "an unchanged target never ramps"
        );
        finish(worker);

        let (_card, pcm) = endpoint_pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, codec.format, true);
        let (_producer, consumer) = pcm_notified_stream(&STEREO, PERIOD).unwrap();
        let mut bridge = planar_bridge(
            &worker,
            AudioPcmBridgeEndpoint::Playback(consumer),
            PERIOD,
            codec,
        );
        bridge
            .enable_resampling(converter(RING_RATE, DOUBLE_RATE))
            .unwrap();
        let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
        assert!(
            matches!(cause, AudioPcmBridgeFailureCause::ConfigurationMismatch),
            "{:?}: the converter's native domain must equal the accepted rate",
            codec.format
        );
        assert_eq!(recovery.resampling.unwrap().converter.input_frames(), 0);
        finish(worker);
    }
    assert_clean_process();
}
