//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.support
//! Purpose: Shared fixtures for the fake ALSA self-tests: a standard card, requests and waits.
//! Created: 2026-11-25
//! Architecture: Builds on fake_alsa only. The standard card has a playback/capture device 0
//! (S16_LE, S32_LE, FLOAT_LE at 44.1/48 kHz, one or two channels), a Master volume and switch
//! with a dB scale, a writable playback channel map, a speaker-mode enum and one element of
//! every other type. Helpers submit worker requests with bounded waits.

use crate::fake_alsa::abi::IFACE_CARD;
use crate::fake_alsa::harness::block_on;
use crate::fake_alsa::{FakeCard, FakeElement, FakePcmSpec, FakeTlv, FakeVolume};
use hex_toolkit::{
    AudioControlId, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker, AudioPcmDirection,
    AudioPcmEndpoint, AudioPcmFormat, AudioPcmRequest, AudioPcmWorker, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, ChannelPosition,
};

pub const CARD: u32 = 3;
pub const DEVICE: u32 = 0;
pub const RATE: u32 = 48_000;
pub const OTHER_RATE: u32 = 44_100;
pub const PERIOD: usize = 256;
pub const BUFFER: usize = 1_024;
pub const STEREO: [ChannelPosition; 2] = [ChannelPosition::FrontLeft, ChannelPosition::FrontRight];
pub const CHANNELS: usize = STEREO.len();
/// Boundary of a 1024-frame buffer on LP64: buffer doubled while 2 * boundary <= LONG_MAX - buffer.
pub const BOUNDARY: u64 = 1 << 62;
pub const MASTER_VOLUME: &str = "Master Playback Volume";
pub const MASTER_SWITCH: &str = "Master Playback Switch";
pub const SPEAKER_MODE: &str = "Speaker Mode";
pub const SPEAKER_ITEMS: [&str; 3] = ["Stereo", "5.1", "7.1"];
pub const HEADPHONE_JACK: &str = "Headphone Jack";
pub const COUNTER: &str = "Sample Counter";
pub const BLOB: &str = "Firmware Blob";
pub const BLOB_BYTES: usize = 8;
pub const SPDIF: &str = "IEC958 Playback Default";
pub const VOLUME_MAX: i64 = 87;
pub const VOLUME_INITIAL: i64 = 60;
/// Master dB scale: -65.25 dB at raw 0, 0.75 dB per step, with mute at the minimum.
pub const DB_MIN: i32 = -6_525;
pub const DB_STEP: u32 = 75;
/// SNDRV_CHMAP_FL and SNDRV_CHMAP_FR; MONO for the one-channel map.
pub const CHMAP_MONO: i64 = 2;
pub const CHMAP_FL: i64 = 3;
pub const CHMAP_FR: i64 = 4;

pub fn endpoint(direction: AudioPcmDirection) -> AudioPcmEndpoint {
    AudioPcmEndpoint {
        card_index: CARD,
        device_index: DEVICE,
        direction,
    }
}

pub fn pcm_spec(direction: AudioPcmDirection) -> FakePcmSpec {
    FakePcmSpec::new(DEVICE, direction)
        .names("FakeHDA", "Fake HDA Analog")
        .formats(&[
            AudioPcmFormat::Signed16Le,
            AudioPcmFormat::Signed32Le,
            AudioPcmFormat::FloatLe,
        ])
        .rates(&[OTHER_RATE, RATE])
        .channels(1, CHANNELS as u32)
}

pub fn standard_card() -> FakeCard {
    FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback))
        .with_pcm(pcm_spec(AudioPcmDirection::Capture))
        .with_mixer(
            "Master",
            FakeVolume {
                channels: CHANNELS,
                minimum: 0,
                maximum: VOLUME_MAX,
                step: 1,
                initial: VOLUME_INITIAL,
                tlv: Some(FakeTlv::db_scale(DB_MIN, DB_STEP, true)),
            },
        )
        .with_element(FakeElement::enumerated(SPEAKER_MODE, 1, &SPEAKER_ITEMS))
        .with_element(
            FakeElement::boolean(HEADPHONE_JACK, 1)
                .interface(IFACE_CARD, 0, 0)
                .values(&[1]),
        )
        .with_element(FakeElement::integer64(COUNTER, 1, 0, i64::MAX, 0))
        .with_element(FakeElement::bytes(BLOB, BLOB_BYTES))
        .with_element(FakeElement::iec958(SPDIF))
        .with_channel_map(
            DEVICE,
            AudioPcmDirection::Playback,
            &[&[CHMAP_MONO], &[CHMAP_FL, CHMAP_FR]],
            true,
        )
        .build()
}

pub fn request(format: AudioPcmFormat) -> AudioPcmRequest {
    AudioPcmRequest {
        format,
        rate: RATE,
        positions: STEREO.to_vec(),
        period_frames: PERIOD,
        buffer_frames: BUFFER,
    }
}

/// Interleaved S16 frames whose samples encode (frame * channels + channel + seed).
pub fn ramp(frames: usize, seed: i16) -> Vec<i16> {
    (0..frames * CHANNELS)
        .map(|index| (index as i16).wrapping_add(seed))
        .collect()
}

pub fn bytes_of(samples: &[i16]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_ne_bytes())
        .collect()
}

pub fn frame_bytes(frames: usize) -> usize {
    frames * CHANNELS * std::mem::size_of::<i16>()
}

pub fn pcm_reply(worker: &AudioPcmWorker, request: AudioPcmWorkerRequest) -> AudioPcmWorkerReply {
    block_on(worker.submit(request).expect("PCM request admitted")).expect("PCM request completed")
}

pub fn device_reply(worker: &AudioDeviceWorker, request: AudioDeviceRequest) -> AudioDeviceReply {
    block_on(worker.submit(request).expect("control request admitted"))
        .expect("control request completed")
}

/// The identity named name among ids.
pub fn id_named(ids: &[AudioControlId], name: &str) -> AudioControlId {
    *ids.iter()
        .find(|id| id.name() == name)
        .unwrap_or_else(|| panic!("no control {name}"))
}
