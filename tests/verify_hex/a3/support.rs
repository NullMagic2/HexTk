//! Module: hex_toolkit.tests.verify_hex.a3.support
//! Purpose: Shared fixtures for the hex3-a PCM engine tests on the fake ALSA kernel.
//! Created: 2026-11-25
//! Architecture: Builds fake cards whose device 0 accepts every format the library codes, opens
//! AudioPcmWorker and AudioPcmStream on fake nodes, brings streams to Running with explicit
//! prepare/prefill/start, and drives futures by polling while the fake clock advances only when
//! the native ring has less than one period of space or data (so no xrun is ever caused here).

use crate::fake_alsa::harness::{WAIT_LIMIT, block_on};
use crate::fake_alsa::{FakeCard, FakePcm, FakePcmSpec};
use hex_toolkit::{
    AUDIO_PCM_PACKED24_SAMPLE_BYTES, AudioPcmAccess, AudioPcmDirection, AudioPcmEndpoint,
    AudioPcmFormat, AudioPcmRequest, AudioPcmStream, AudioPcmTransfer, AudioPcmWorker,
    AudioPcmWorkerReply, AudioPcmWorkerRequest, ChannelControl, ChannelPosition, PcmProcessingPlan,
    PcmResampleConfig, PcmResampleOutput, PcmResampler, Volume,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

pub const CARD: u32 = 6;
pub const DEVICE: u32 = 0;
pub const RATE: u32 = 48_000;
pub const RING_RATE: u32 = 44_100;
pub const PERIOD: usize = 64;
pub const BUFFER: usize = 256;
pub const STEREO: [ChannelPosition; 2] = [ChannelPosition::FrontLeft, ChannelPosition::FrontRight];
pub const SWAPPED: [ChannelPosition; 2] = [ChannelPosition::FrontRight, ChannelPosition::FrontLeft];
pub const CHANNELS: usize = STEREO.len();
pub const ALL_FORMATS: [AudioPcmFormat; 5] = [
    AudioPcmFormat::FloatLe,
    AudioPcmFormat::Signed16Le,
    AudioPcmFormat::Signed32Le,
    AudioPcmFormat::Signed24Le,
    AudioPcmFormat::Signed24PackedLe,
];
/// Pause between polls of a driven future; the fake clock never depends on it.
const POLL_PAUSE: Duration = Duration::from_millis(1);
/// signal() cycles through SIGNAL_STEPS distinct values centred on zero, SIGNAL_SCALE apart.
const SIGNAL_STEPS: usize = 13;
const SIGNAL_CENTER: f32 = 6.0;
const SIGNAL_SCALE: f32 = 8.0;

pub fn endpoint(direction: AudioPcmDirection) -> AudioPcmEndpoint {
    AudioPcmEndpoint {
        card_index: CARD,
        device_index: DEVICE,
        direction,
    }
}

/// Device 0 of one direction: every coded format, 48 kHz, one to two channels.
pub fn spec(direction: AudioPcmDirection) -> FakePcmSpec {
    FakePcmSpec::new(DEVICE, direction)
        .names("FakeA3", "Fake hex3-a PCM")
        .formats(&ALL_FORMATS)
        .channels(1, CHANNELS as u32)
}

pub fn card_with(spec: FakePcmSpec) -> FakeCard {
    FakeCard::new(CARD).with_pcm(spec).build()
}

pub fn pcm(direction: AudioPcmDirection) -> FakePcm {
    card_with(spec(direction)).pcm(DEVICE, direction)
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

pub fn worker(pcm: &FakePcm, format: AudioPcmFormat, access: AudioPcmAccess) -> AudioPcmWorker {
    AudioPcmWorker::new_with_access(pcm.endpoint(), request(format), access, pcm.factory())
        .expect("worker thread")
}

pub fn stream(pcm: &FakePcm, format: AudioPcmFormat, access: AudioPcmAccess) -> AudioPcmStream {
    pcm.open_device()
        .expect("fake node opens")
        .configure_with_access(request(format), access)
        .expect("exact configuration")
}

pub fn reply(worker: &AudioPcmWorker, request: AudioPcmWorkerRequest) -> AudioPcmWorkerReply {
    block_on(worker.submit(request).expect("admitted")).expect("completed")
}

pub fn finish(worker: AudioPcmWorker) {
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
}

/// A zero-filled sample request of frames frames in format and layout for direction.
pub fn silence(
    format: AudioPcmFormat,
    planar: bool,
    direction: AudioPcmDirection,
    frames: usize,
) -> AudioPcmWorkerRequest {
    use AudioPcmWorkerRequest as R;
    let samples = frames * CHANNELS;
    let playback = direction == AudioPcmDirection::Playback;
    macro_rules! pick {
        ($write:ident, $read:ident, $value:expr) => {
            if playback {
                R::$write($value)
            } else {
                R::$read($value)
            }
        };
    }
    match (format, planar) {
        (AudioPcmFormat::FloatLe, false) => pick!(WriteFloat, ReadFloat, vec![0.0; samples]),
        (AudioPcmFormat::Signed16Le, false) => pick!(WriteInteger, ReadInteger, vec![0; samples]),
        (AudioPcmFormat::Signed32Le, false) => {
            pick!(WriteInteger32, ReadInteger32, vec![0; samples])
        }
        (AudioPcmFormat::Signed24Le, false) => pick!(WritePadded24, ReadPadded24, vec![0; samples]),
        (AudioPcmFormat::Signed24PackedLe, false) => {
            pick!(
                WritePacked24,
                ReadPacked24,
                vec![[0; AUDIO_PCM_PACKED24_SAMPLE_BYTES]; samples]
            )
        }
        (AudioPcmFormat::FloatLe, true) => pick!(
            WriteFloatPlanar,
            ReadFloatPlanar,
            vec![vec![0.0; frames]; CHANNELS]
        ),
        (AudioPcmFormat::Signed16Le, true) => pick!(
            WriteIntegerPlanar,
            ReadIntegerPlanar,
            vec![vec![0; frames]; CHANNELS]
        ),
        (AudioPcmFormat::Signed32Le, true) => pick!(
            WriteInteger32Planar,
            ReadInteger32Planar,
            vec![vec![0; frames]; CHANNELS]
        ),
        (AudioPcmFormat::Signed24Le, true) => pick!(
            WritePadded24Planar,
            ReadPadded24Planar,
            vec![vec![0; frames]; CHANNELS]
        ),
        (AudioPcmFormat::Signed24PackedLe, true) => pick!(
            WritePacked24Planar,
            ReadPacked24Planar,
            vec![vec![[0; AUDIO_PCM_PACKED24_SAMPLE_BYTES]; frames]; CHANNELS]
        ),
    }
}

/// The last native outcome of any sample-transfer reply.
pub fn transfer_outcome(reply: &AudioPcmWorkerReply) -> Option<&AudioPcmTransfer> {
    use AudioPcmWorkerReply as A;
    match reply {
        A::FloatTransferred { outcome, .. }
        | A::IntegerTransferred { outcome, .. }
        | A::Integer32Transferred { outcome, .. }
        | A::Padded24Transferred { outcome, .. }
        | A::Packed24Transferred { outcome, .. }
        | A::FloatPlanarTransferred { outcome, .. }
        | A::IntegerPlanarTransferred { outcome, .. }
        | A::Integer32PlanarTransferred { outcome, .. }
        | A::Padded24PlanarTransferred { outcome, .. }
        | A::Packed24PlanarTransferred { outcome, .. } => outcome.as_ref().ok(),
        _ => None,
    }
}

/// Prepare, prefill one whole buffer of silence (playback only) and start.
pub fn run(worker: &AudioPcmWorker, format: AudioPcmFormat, planar: bool) {
    assert!(matches!(
        reply(worker, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let direction = match reply(worker, AudioPcmWorkerRequest::Info) {
        AudioPcmWorkerReply::Info { info, .. } => info.endpoint.direction,
        other => panic!("info reply {other:?}"),
    };
    if direction == AudioPcmDirection::Playback {
        let prefill = reply(worker, silence(format, planar, direction, BUFFER));
        assert_eq!(
            transfer_outcome(&prefill),
            Some(&AudioPcmTransfer::Frames {
                frames: BUFFER,
                requested_frames: BUFFER
            })
        );
    }
    assert!(matches!(
        reply(worker, AudioPcmWorkerRequest::Start),
        AudioPcmWorkerReply::Started
    ));
}

/// A started worker for pcm in format and layout.
pub fn running(pcm: &FakePcm, format: AudioPcmFormat, planar: bool) -> AudioPcmWorker {
    let access = if planar {
        AudioPcmAccess::RwNonInterleaved
    } else {
        AudioPcmAccess::RwInterleaved
    };
    let worker = worker(pcm, format, access);
    run(&worker, format, planar);
    worker
}

struct ParkWake(Thread);

impl Wake for ParkWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

pub fn park_waker() -> Waker {
    Waker::from(Arc::new(ParkWake(thread::current())))
}

pub fn poll_once<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
    let waker = park_waker();
    Pin::new(future).poll(&mut Context::from_waker(&waker))
}

/// One period of clock when a running endpoint has less than a period of space or data.
pub fn tick(pcm: &FakePcm) {
    let (state, _, _, avail) = pcm.pointers();
    if state == crate::fake_alsa::abi::PCM_STATE_RUNNING && avail < PERIOD as u64 {
        pcm.advance(PERIOD as u64);
    }
}

/// Poll future to completion while step runs between polls; panics after WAIT_LIMIT.
pub fn drive_with<F: Future + Unpin>(future: &mut F, mut step: impl FnMut()) -> F::Output {
    let waker = park_waker();
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Poll::Ready(output) = Pin::new(&mut *future).poll(&mut Context::from_waker(&waker)) {
            return output;
        }
        assert!(Instant::now() < deadline, "driven future did not finish");
        step();
        thread::park_timeout(POLL_PAUSE);
    }
}

/// Drive future while the fake clock serves pcm.
pub fn drive<F: Future + Unpin>(future: &mut F, pcm: &FakePcm) -> F::Output {
    drive_with(future, || tick(pcm))
}

/// Poll until condition (given the future) holds between polls; false after WAIT_LIMIT.
pub fn poll_until<F: Future + Unpin>(
    future: &mut F,
    mut step: impl FnMut(),
    mut condition: impl FnMut(&F) -> bool,
) -> bool {
    let deadline = Instant::now() + WAIT_LIMIT;
    while Instant::now() < deadline {
        assert!(poll_once(future).is_pending(), "future ended early");
        if condition(future) {
            return true;
        }
        step();
        thread::park_timeout(POLL_PAUSE);
    }
    condition(future)
}

/// The rejection of a constructor that must refuse.
pub fn refused<T, E>(result: Result<T, E>) -> E {
    match result {
        Ok(_) => panic!("construction was expected to be refused"),
        Err(error) => error,
    }
}

pub fn plan_for(channels: &[ChannelPosition], master: f32) -> PcmProcessingPlan {
    let controls: Vec<ChannelControl> = channels
        .iter()
        .map(|&position| ChannelControl {
            position,
            volume: Volume::FULL,
            muted: false,
        })
        .collect();
    PcmProcessingPlan::new(Volume::new(master).expect("volume"), &controls).expect("plan")
}

pub fn plan(master: f32) -> PcmProcessingPlan {
    plan_for(&STEREO, master)
}

pub fn converter(source_rate: u32, destination_rate: u32) -> PcmResampler {
    PcmResampler::new(
        PcmResampleConfig {
            source_rate,
            destination_rate,
            output: PcmResampleOutput::ClampNormalized,
        },
        &STEREO,
    )
    .expect("converter")
}

/// Decode little-endian f32 samples from a fake byte log.
pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|word| f32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect()
}

pub fn i32s(bytes: &[u8]) -> Vec<i32> {
    bytes
        .chunks_exact(4)
        .map(|word| i32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect()
}

pub fn float_bytes(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub fn i32_bytes(samples: &[i32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Bytes written after the prefill of one silent buffer of sample_bytes-wide samples.
pub fn after_prefill(pcm: &FakePcm, sample_bytes: usize) -> Vec<u8> {
    pcm.written()[BUFFER * CHANNELS * sample_bytes..].to_vec()
}

/// Interleaved normalized test frames: sample k is a distinct value within [-0.75, 0.75].
pub fn signal(frames: usize, seed: usize) -> Vec<f32> {
    (0..frames * CHANNELS)
        .map(|index| {
            let step = ((index + seed) % SIGNAL_STEPS) as f32;
            (step - SIGNAL_CENTER) / SIGNAL_SCALE
        })
        .collect()
}

/// Calls of command that succeeded.
pub fn successes(pcm: &FakePcm, command: u32) -> usize {
    pcm.calls()
        .iter()
        .filter(|call| call.command == command && call.errno.is_none())
        .count()
}

/// The errno of the last call of command (Some(None) for success), None when never called.
pub fn last_errno(pcm: &FakePcm, command: u32) -> Option<Option<i32>> {
    pcm.calls()
        .iter()
        .rev()
        .find(|call| call.command == command)
        .map(|call| call.errno)
}

/// Native sample coding of one format: significant bits and physical bytes per sample.
#[derive(Clone, Copy, Debug)]
pub struct Codec {
    pub format: AudioPcmFormat,
    pub bits: u32,
    pub sample_bytes: usize,
}

pub const S16: Codec = Codec {
    format: AudioPcmFormat::Signed16Le,
    bits: 16,
    sample_bytes: 2,
};
pub const S32: Codec = Codec {
    format: AudioPcmFormat::Signed32Le,
    bits: 32,
    sample_bytes: 4,
};
pub const PADDED24: Codec = Codec {
    format: AudioPcmFormat::Signed24Le,
    bits: 24,
    sample_bytes: 4,
};
pub const PACKED24: Codec = Codec {
    format: AudioPcmFormat::Signed24PackedLe,
    bits: 24,
    sample_bytes: 3,
};
pub const FLOAT: Codec = Codec {
    format: AudioPcmFormat::FloatLe,
    bits: 32,
    sample_bytes: 4,
};
pub const INTEGER_CODECS: [Codec; 4] = [S16, S32, PADDED24, PACKED24];
pub const ALL_CODECS: [Codec; 5] = [FLOAT, S16, S32, PADDED24, PACKED24];
/// Value placed in the unused upper byte of scripted padded S24 capture containers.
pub const OPAQUE_PADDING: u8 = 0x5a;
/// Upper bits of a padded S24 container that carry no sample value.
const PADDED24_OPAQUE_BITS: u32 = 8;

impl Codec {
    pub fn negative_scale(self) -> f64 {
        (1u64 << (self.bits - 1)) as f64
    }

    pub fn encode(self, value: f32) -> i64 {
        let magnitude = f64::from(value.abs());
        if value.is_sign_negative() {
            -((magnitude * self.negative_scale()).round() as i64)
        } else {
            (magnitude * (self.negative_scale() - 1.0)).round() as i64
        }
    }

    pub fn decode(self, word: i64) -> f32 {
        let scale = if word < 0 {
            self.negative_scale()
        } else {
            self.negative_scale() - 1.0
        };
        (word as f64 / scale) as f32
    }

    /// Full containers as signed words; padded S24 keeps its whole 32-bit container.
    pub fn words(self, bytes: &[u8]) -> Vec<i64> {
        bytes
            .chunks_exact(self.sample_bytes)
            .map(|sample| match self.sample_bytes {
                2 => i64::from(i16::from_le_bytes([sample[0], sample[1]])),
                3 => i64::from(i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) >> 8),
                _ => i64::from(i32::from_le_bytes([
                    sample[0], sample[1], sample[2], sample[3],
                ])),
            })
            .collect()
    }

    /// Native bytes of words; padded containers carry opaque in their unused upper byte.
    pub fn bytes(self, words: &[i64], opaque: u8) -> Vec<u8> {
        words
            .iter()
            .flat_map(|&word| {
                let full = (word as i32).to_le_bytes();
                let mut sample = full[..self.sample_bytes].to_vec();
                if self.format == AudioPcmFormat::Signed24Le {
                    sample[3] = opaque;
                }
                sample
            })
            .collect()
    }

    /// Scripted capture words: extremes, half scale, the smallest steps and zero.
    pub fn capture_words(self) -> Vec<i64> {
        let maximum = (1i64 << (self.bits - 1)) - 1;
        let minimum = -(1i64 << (self.bits - 1));
        let half = 1i64 << (self.bits - 2);
        vec![maximum, minimum, half, -half, 1, -1, 0, maximum - 1]
    }

    /// Native bytes of normalized samples: FLOAT bits unchanged, integers encoded canonically.
    pub fn native_bytes(self, normalized: &[f32]) -> Vec<u8> {
        if self.format == AudioPcmFormat::FloatLe {
            return float_bytes(normalized);
        }
        normalized
            .iter()
            .flat_map(|&value| {
                (self.encode(value) as i32).to_le_bytes()[..self.sample_bytes].to_vec()
            })
            .collect()
    }

    /// Normalized samples of native bytes, decoding only the significant bits.
    pub fn decoded(self, bytes: &[u8]) -> Vec<f32> {
        if self.format == AudioPcmFormat::FloatLe {
            return floats(bytes);
        }
        let padding = if self.format == AudioPcmFormat::Signed24Le {
            PADDED24_OPAQUE_BITS
        } else {
            0
        };
        self.words(bytes)
            .iter()
            .map(|&word| self.decode(i64::from(((word as i32) << padding) >> padding)))
            .collect()
    }
}
