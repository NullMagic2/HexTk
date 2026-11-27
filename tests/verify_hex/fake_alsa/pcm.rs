//! Module: hex_toolkit.tests.fake_alsa.pcm
//! Purpose: Model one fake ALSA PCM endpoint: refine, state machine, pointers, transfers, clock.
//! Created: 2026-11-25
//! Architecture: FakePcm is the test's handle on shared endpoint state; FakePcmNode is the
//! AudioPcmCharacterNode the library owns. Semantics follow Linux v6.12 pcm_native.c and
//! pcm_lib.c (state checks, errno, avail/delay, start/stop thresholds, drain, rewind). The hw
//! pointer moves only through advance(): xrun and drain completion happen exactly when the
//! threshold is reached (the kernel notices at the next period). One substream is modelled;
//! the ring is interleaved for every access, and readiness is a socketpair (see Readiness).

use super::abi::*;
use super::hw_params::{
    self, HwConstraints, HwParams, Interval, Mask, PARAM_ACCESS, PARAM_BUFFER_SIZE, PARAM_CHANNELS,
    PARAM_FORMAT, PARAM_PERIOD_SIZE, PARAM_RATE, PARAM_SUBFORMAT, format_widths,
};
use super::{CallLog, FakeCall, FakeFault, FakeGate, FakeRepeat, FaultTable, errno};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmCharacterNode, AudioPcmDevice, AudioPcmDirection, AudioPcmEndpoint,
    AudioPcmError, AudioPcmFormat,
};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard};

/// Byte logs and the capture source queue are capped; older bytes are dropped and counted.
const BYTE_LOG_LIMIT: usize = 1 << 20;
const CAPTURE_QUEUE_LIMIT: usize = 1 << 20;
/// Readiness fill chunk and the bound on chunks written to make a stream socket unwritable.
const FILL_CHUNK_BYTES: usize = 1 << 16;
const FILL_CHUNK_LIMIT: usize = 64;
/// Manual clock origin: nonzero so a timestamp is never the all-zero sentinel.
const CLOCK_ORIGIN_NS: u64 = 1_000 * NANOSECONDS_PER_SECOND;
const DEFAULT_PERIOD_BYTES_MAX: u32 = 1 << 20;
const DEFAULT_BUFFER_BYTES_MAX: u32 = 1 << 22;
const DEFAULT_PERIODS_MAX: u32 = 1_024;
const DEFAULT_RATE: u32 = 48_000;
const DEFAULT_CHANNELS_MAX: u32 = 8;
const MIN_PERIODS: u32 = 2;
const DEFAULT_FIFO_BYTES: u64 = 0;
const DEFAULT_ID: &str = "FakePcm";
const DEFAULT_NAME: &str = "Fake PCM";
const DEFAULT_SUBNAME: &str = "subdevice #0";

/// Static description of one endpoint; the builder methods replace one aspect each.
#[derive(Clone, Debug)]
pub struct FakePcmSpec {
    pub(crate) device: u32,
    pub(crate) direction: AudioPcmDirection,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) subdevices: u32,
    pub(crate) protocol: u32,
    pub(crate) constraints: HwConstraints,
}

fn native_format(format: AudioPcmFormat) -> u32 {
    match format {
        AudioPcmFormat::Signed16Le => PCM_FORMAT_S16_LE,
        AudioPcmFormat::Signed24Le => PCM_FORMAT_S24_LE,
        AudioPcmFormat::Signed32Le => PCM_FORMAT_S32_LE,
        AudioPcmFormat::FloatLe => PCM_FORMAT_FLOAT_LE,
        AudioPcmFormat::Signed24PackedLe => PCM_FORMAT_S24_3LE,
    }
}

fn native_access(access: AudioPcmAccess) -> u32 {
    match access {
        AudioPcmAccess::MmapInterleaved => PCM_ACCESS_MMAP_INTERLEAVED,
        AudioPcmAccess::RwInterleaved => PCM_ACCESS_RW_INTERLEAVED,
        AudioPcmAccess::RwNonInterleaved => PCM_ACCESS_RW_NONINTERLEAVED,
    }
}

impl FakePcmSpec {
    /// Stereo-capable S16_LE 48 kHz endpoint with RW and mmap interleaved access, pause and
    /// resume; every limit is wide enough for the library's exact requests.
    pub fn new(device: u32, direction: AudioPcmDirection) -> Self {
        Self {
            device,
            direction,
            id: DEFAULT_ID.to_owned(),
            name: DEFAULT_NAME.to_owned(),
            subdevices: 1,
            protocol: PCM_PROTOCOL,
            constraints: HwConstraints {
                access: Mask::of(&[
                    PCM_ACCESS_MMAP_INTERLEAVED,
                    PCM_ACCESS_RW_INTERLEAVED,
                    PCM_ACCESS_RW_NONINTERLEAVED,
                ]),
                formats: Mask::of(&[PCM_FORMAT_S16_LE]),
                subformats: Mask::of(&[PCM_SUBFORMAT_STD]),
                channels: Interval::integer_range(1, DEFAULT_CHANNELS_MAX),
                rate: Interval::range(DEFAULT_RATE, DEFAULT_RATE),
                rate_list: None,
                period_bytes: Interval::range(1, DEFAULT_PERIOD_BYTES_MAX),
                periods: Interval::integer_range(MIN_PERIODS, DEFAULT_PERIODS_MAX),
                buffer_bytes: Interval::range(1, DEFAULT_BUFFER_BYTES_MAX),
                info: PCM_INFO_MMAP
                    | PCM_INFO_MMAP_VALID
                    | PCM_INFO_INTERLEAVED
                    | PCM_INFO_NONINTERLEAVED
                    | PCM_INFO_PAUSE
                    | PCM_INFO_RESUME,
                fifo_size_bytes: DEFAULT_FIFO_BYTES,
                msbits: None,
            },
        }
    }

    pub fn names(mut self, id: &str, name: &str) -> Self {
        self.id = id.to_owned();
        self.name = name.to_owned();
        self
    }

    pub fn formats(mut self, formats: &[AudioPcmFormat]) -> Self {
        let native: Vec<u32> = formats.iter().copied().map(native_format).collect();
        self.constraints.formats = Mask::of(&native);
        self
    }

    pub fn access(mut self, access: &[AudioPcmAccess]) -> Self {
        let native: Vec<u32> = access.iter().copied().map(native_access).collect();
        self.constraints.access = Mask::of(&native);
        self
    }

    pub fn channels(mut self, minimum: u32, maximum: u32) -> Self {
        self.constraints.channels = Interval::integer_range(minimum, maximum);
        self
    }

    /// A discrete rate list (snd_pcm_hw_rule_rate) spanning its own minimum and maximum.
    pub fn rates(mut self, rates: &[u32]) -> Self {
        let minimum = rates.iter().copied().min().unwrap_or(DEFAULT_RATE);
        let maximum = rates.iter().copied().max().unwrap_or(DEFAULT_RATE);
        self.constraints.rate = Interval::range(minimum, maximum);
        self.constraints.rate_list = Some(rates.to_vec());
        self
    }

    /// A continuous rate range (SNDRV_PCM_RATE_CONTINUOUS: no rate-list rule).
    pub fn rate_range(mut self, minimum: u32, maximum: u32) -> Self {
        self.constraints.rate = Interval::range(minimum, maximum);
        self.constraints.rate_list = None;
        self
    }

    pub fn period_bytes(mut self, minimum: u32, maximum: u32) -> Self {
        self.constraints.period_bytes = Interval::range(minimum, maximum);
        self.constraints.buffer_bytes.min = minimum;
        self
    }

    pub fn periods(mut self, minimum: u32, maximum: u32) -> Self {
        self.constraints.periods = Interval::integer_range(minimum, maximum);
        self
    }

    pub fn buffer_bytes_max(mut self, maximum: u32) -> Self {
        self.constraints.buffer_bytes.max = maximum;
        self
    }

    /// Replace the hardware info flags (PCM_INFO_* from abi).
    pub fn info(mut self, flags: u32) -> Self {
        self.constraints.info = flags;
        self
    }

    pub fn fifo_bytes(mut self, bytes: u64) -> Self {
        self.constraints.fifo_size_bytes = bytes;
        self
    }

    pub fn significant_bits(mut self, bits: u32) -> Self {
        self.constraints.msbits = Some(bits);
        self
    }

    pub fn protocol(mut self, version: u32) -> Self {
        self.protocol = version;
        self
    }

    pub fn subdevices(mut self, count: u32) -> Self {
        self.subdevices = count;
        self
    }
}

/// Accepted HW_PARAMS values, in frames and bytes; the ring is always interleaved.
#[derive(Clone, Copy, Debug)]
struct Setup {
    access: u32,
    channels: usize,
    rate: u32,
    period_size: u64,
    buffer_size: u64,
    sample_bytes: usize,
    frame_bytes: usize,
    boundary: u64,
    info: u32,
}

/// SW_PARAMS fields the kernel keeps in the runtime.
#[derive(Clone, Copy, Debug, Default)]
struct Software {
    tstamp_mode: i32,
    tstamp_type: u32,
    avail_min: u64,
    start_threshold: u64,
    stop_threshold: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Level {
    Ready,
    NotReady,
    Hangup,
}

/// Socketpair poll state: Ready = polled end writable (playback) or readable (capture); Hangup
/// shuts the pair down (POLLHUP); leaving Hangup installs a fresh pair the node re-borrows.
struct Readiness {
    polled: Arc<UnixStream>,
    peer: UnixStream,
    playback: bool,
    level: Level,
}

impl Readiness {
    fn new(playback: bool) -> Self {
        let (polled, peer) = UnixStream::pair().expect("readiness socketpair");
        polled
            .set_nonblocking(true)
            .expect("nonblocking polled end");
        peer.set_nonblocking(true).expect("nonblocking peer end");
        Self {
            polled: Arc::new(polled),
            peer,
            playback,
            level: if playback {
                Level::Ready
            } else {
                Level::NotReady
            },
        }
    }

    fn set(&mut self, level: Level) {
        if self.level == level {
            return;
        }
        if self.level == Level::Hangup {
            *self = Self::new(self.playback);
            if self.level == level {
                return;
            }
        }
        match (level, self.playback) {
            (Level::Hangup, _) => {
                let _ = self.peer.shutdown(Shutdown::Both);
            }
            (Level::Ready, true) => drain_stream(&self.peer),
            (Level::NotReady, true) => {
                let chunk = [0u8; FILL_CHUNK_BYTES];
                for _ in 0..FILL_CHUNK_LIMIT {
                    if (&*self.polled).write(&chunk).is_err() {
                        break;
                    }
                }
            }
            (Level::Ready, false) => {
                let _ = (&self.peer).write(&[1]);
            }
            (Level::NotReady, false) => drain_stream(&self.polled),
        }
        self.level = level;
    }
}

fn drain_stream(mut stream: &UnixStream) {
    let mut buffer = [0u8; FILL_CHUNK_BYTES];
    while matches!(stream.read(&mut buffer), Ok(count) if count > 0) {}
}

/// Bounded byte log with a count of dropped leading bytes.
#[derive(Default)]
struct ByteLog {
    bytes: VecDeque<u8>,
    dropped: usize,
}

impl ByteLog {
    fn extend(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        while self.bytes.len() > BYTE_LOG_LIMIT {
            self.bytes.pop_front();
            self.dropped += 1;
        }
    }
}

/// Everything the node and the test share for one endpoint.
pub(crate) struct PcmState {
    pub(crate) spec: FakePcmSpec,
    card: u32,
    open: bool,
    disconnected: bool,
    state: i32,
    suspended_state: i32,
    setup: Option<Setup>,
    software: Software,
    hw_ptr: u64,
    appl_ptr: u64,
    hw_wrap: u64,
    avail_max: u64,
    ring: Vec<u8>,
    clock_ns: u64,
    trigger_ns: u64,
    tstamp_ns: u64,
    audio_frames: u64,
    driver_delay: i64,
    written: ByteLog,
    played: ByteLog,
    capture_queue: VecDeque<u8>,
    readiness: Readiness,
    faults: FaultTable,
    calls: CallLog,
    pub(crate) channel_map: Option<Vec<i64>>,
}

impl PcmState {
    fn playback(&self) -> bool {
        self.spec.direction == AudioPcmDirection::Playback
    }

    fn running(&self) -> bool {
        self.state == PCM_STATE_RUNNING || (self.state == PCM_STATE_DRAINING && self.playback())
    }

    fn boundary(&self) -> u64 {
        self.setup.map_or(u64::MAX, |setup| setup.boundary)
    }

    fn buffer_size(&self) -> u64 {
        self.setup.map_or(0, |setup| setup.buffer_size)
    }

    /// snd_pcm_playback_avail and snd_pcm_capture_avail.
    fn avail(&self) -> u64 {
        let boundary = self.boundary();
        if self.setup.is_none() {
            return 0;
        }
        if self.playback() {
            let raw = i128::from(self.hw_ptr) + i128::from(self.buffer_size())
                - i128::from(self.appl_ptr);
            let wrapped = if raw < 0 {
                raw + i128::from(boundary)
            } else if raw >= i128::from(boundary) {
                raw - i128::from(boundary)
            } else {
                raw
            };
            wrapped as u64
        } else {
            let raw = i128::from(self.hw_ptr) - i128::from(self.appl_ptr);
            (if raw < 0 {
                raw + i128::from(boundary)
            } else {
                raw
            }) as u64
        }
    }

    /// snd_pcm_hw_avail: buffer minus avail, negative when the pointer overran the buffer.
    fn hw_avail(&self) -> i64 {
        self.buffer_size() as i64 - self.avail() as i64
    }

    fn add_pointer(&self, pointer: u64, frames: u64) -> u64 {
        let sum = pointer + frames;
        if sum >= self.boundary() {
            sum - self.boundary()
        } else {
            sum
        }
    }

    fn sync_readiness(&mut self) {
        let avail = self.avail();
        let level = if self.disconnected {
            Level::Hangup
        } else {
            match self.state {
                PCM_STATE_RUNNING | PCM_STATE_PREPARED | PCM_STATE_PAUSED => {
                    if avail >= self.software.avail_min.max(1) {
                        Level::Ready
                    } else {
                        Level::NotReady
                    }
                }
                PCM_STATE_DRAINING if self.playback() => Level::NotReady,
                PCM_STATE_DRAINING if avail > 0 => Level::Ready,
                _ => Level::Hangup,
            }
        };
        self.readiness.set(level);
    }

    /// A trigger-side transition (start, stop, pause, suspend, resume) stamps the trigger time.
    fn set_state(&mut self, state: i32) {
        if self.state != state {
            self.trigger_ns = self.clock_ns;
            self.state = state;
        }
    }

    /// snd_pcm_update_state after pointer movement or a transfer.
    fn update_state(&mut self) -> Result<(), i32> {
        let avail = self.avail();
        self.avail_max = self.avail_max.max(avail);
        if self.state == PCM_STATE_DRAINING {
            if avail >= self.buffer_size() {
                self.set_state(PCM_STATE_SETUP);
                return Err(EPIPE);
            }
        } else if avail >= self.software.stop_threshold {
            self.set_state(PCM_STATE_XRUN);
            return Err(EPIPE);
        }
        Ok(())
    }

    /// snd_pcm_update_hw_ptr on a running stream refreshes the status and audio timestamps.
    fn refresh_timestamps(&mut self) {
        if self.running() && self.software.tstamp_mode == PCM_TSTAMP_ENABLE {
            self.tstamp_ns = self.clock_ns;
            self.audio_frames = self.hw_wrap + self.hw_ptr;
        }
    }

    /// do_pcm_hwsync: the state gate of DELAY, SYNC_PTR hwsync, REWIND and FORWARD.
    fn hwsync(&mut self) -> Result<(), i32> {
        self.refresh_timestamps();
        match self.state {
            PCM_STATE_DRAINING if !self.playback() => Err(EBADFD),
            PCM_STATE_DRAINING | PCM_STATE_RUNNING | PCM_STATE_PREPARED | PCM_STATE_PAUSED => {
                Ok(())
            }
            PCM_STATE_SUSPENDED => Err(ESTRPIPE),
            PCM_STATE_XRUN => Err(EPIPE),
            _ => Err(EBADFD),
        }
    }

    fn delay(&self) -> i64 {
        if !self.running() {
            return 0;
        }
        let queued = if self.playback() {
            self.hw_avail()
        } else {
            self.avail() as i64
        };
        queued + self.driver_delay
    }

    fn info_flags(&self) -> u32 {
        self.setup
            .map_or(self.spec.constraints.info, |setup| setup.info)
    }

    pub(crate) fn fill_info(&self, record: &mut [u8], subdevice: u32) {
        put_u32(record, PCM_INFO_DEVICE, self.spec.device);
        put_u32(record, PCM_INFO_SUBDEVICE, subdevice);
        put_i32(record, PCM_INFO_STREAM, stream_of(self.spec.direction));
        put_i32(record, PCM_INFO_CARD, self.card as i32);
        put_text(record, PCM_INFO_ID, PCM_INFO_ID_BYTES, &self.spec.id);
        put_text(record, PCM_INFO_NAME, PCM_INFO_NAME_BYTES, &self.spec.name);
        put_text(
            record,
            PCM_INFO_SUBNAME,
            PCM_INFO_SUBNAME_BYTES,
            DEFAULT_SUBNAME,
        );
        put_u32(record, PCM_INFO_SUBDEVICES_COUNT, self.spec.subdevices);
        put_u32(
            record,
            PCM_INFO_SUBDEVICES_AVAIL,
            self.spec.subdevices - u32::from(self.open),
        );
    }

    /// Configured channel count while the substream is open, for channel-map controls.
    pub(crate) fn open_channels(&self) -> Option<Option<usize>> {
        self.open.then(|| self.setup.map(|setup| setup.channels))
    }

    pub(crate) fn state(&self) -> i32 {
        self.state
    }

    fn reset_runtime(&mut self) {
        self.state = PCM_STATE_OPEN;
        self.suspended_state = PCM_STATE_OPEN;
        self.setup = None;
        self.software = Software::default();
        self.hw_ptr = 0;
        self.appl_ptr = 0;
        self.hw_wrap = 0;
        self.avail_max = 0;
        self.ring.clear();
        self.channel_map = None;
    }

    pub(crate) fn disconnect(&mut self) {
        self.disconnected = true;
        self.state = PCM_STATE_DISCONNECTED;
        self.sync_readiness();
    }

    fn suspend(&mut self) -> Result<(), i32> {
        match self.state {
            PCM_STATE_PREPARED | PCM_STATE_RUNNING | PCM_STATE_DRAINING | PCM_STATE_PAUSED
            | PCM_STATE_XRUN => {
                self.suspended_state = self.state;
                self.set_state(PCM_STATE_SUSPENDED);
                Ok(())
            }
            _ => Err(EBUSY),
        }
    }

    fn force_xrun(&mut self) -> Result<(), i32> {
        if !self.running() {
            return Err(EBADFD);
        }
        self.set_state(PCM_STATE_XRUN);
        Ok(())
    }

    /// The hardware pointer moves; returns frames actually moved before a stop condition.
    fn advance(&mut self, frames: u64) -> u64 {
        let Some(setup) = self.setup else {
            return 0;
        };
        self.clock_ns += frames * NANOSECONDS_PER_SECOND / u64::from(setup.rate);
        if !self.running() {
            return 0;
        }
        let avail = self.avail();
        let limit = if self.state == PCM_STATE_DRAINING {
            self.hw_avail().max(0) as u64
        } else if self.software.stop_threshold < setup.boundary {
            self.software.stop_threshold.saturating_sub(avail)
        } else {
            u64::MAX
        };
        let moved = frames.min(limit);
        for _ in 0..moved {
            let offset = (self.hw_ptr % setup.buffer_size) as usize * setup.frame_bytes;
            let frame = offset..offset + setup.frame_bytes;
            if self.playback() {
                let bytes = self.ring[frame].to_vec();
                self.played.extend(&bytes);
            } else {
                for byte in &mut self.ring[frame] {
                    *byte = self.capture_queue.pop_front().unwrap_or(0);
                }
            }
            let next = self.hw_ptr + 1;
            if next >= setup.boundary {
                self.hw_wrap += setup.boundary;
                self.hw_ptr = next - setup.boundary;
            } else {
                self.hw_ptr = next;
            }
        }
        self.refresh_timestamps();
        let _ = self.update_state();
        moved
    }

    fn start(&mut self) -> Result<(), i32> {
        if self.state != PCM_STATE_PREPARED {
            return Err(EBADFD);
        }
        let has_data =
            self.software.stop_threshold >= self.boundary() || self.avail() < self.buffer_size();
        if self.playback() && !has_data {
            return Err(EPIPE);
        }
        self.set_state(PCM_STATE_RUNNING);
        Ok(())
    }
}

fn stream_of(direction: AudioPcmDirection) -> i32 {
    match direction {
        AudioPcmDirection::Playback => PCM_STREAM_PLAYBACK,
        AudioPcmDirection::Capture => PCM_STREAM_CAPTURE,
    }
}

fn state_name(state: i32) -> &'static str {
    match state {
        PCM_STATE_OPEN => "OPEN",
        PCM_STATE_SETUP => "SETUP",
        PCM_STATE_PREPARED => "PREPARED",
        PCM_STATE_RUNNING => "RUNNING",
        PCM_STATE_XRUN => "XRUN",
        PCM_STATE_DRAINING => "DRAINING",
        PCM_STATE_PAUSED => "PAUSED",
        PCM_STATE_SUSPENDED => "SUSPENDED",
        PCM_STATE_DISCONNECTED => "DISCONNECTED",
        _ => "UNKNOWN",
    }
}

/// asound.h names of the PCM requests the fake answers.
pub fn pcm_command_name(command: u32) -> &'static str {
    match command {
        PCM_PVERSION => "PVERSION",
        PCM_INFO => "INFO",
        PCM_HW_REFINE => "HW_REFINE",
        PCM_HW_PARAMS => "HW_PARAMS",
        PCM_SW_PARAMS => "SW_PARAMS",
        PCM_STATUS => "STATUS",
        PCM_DELAY => "DELAY",
        PCM_SYNC_PTR => "SYNC_PTR",
        PCM_STATUS_EXT => "STATUS_EXT",
        PCM_CHANNEL_INFO => "CHANNEL_INFO",
        PCM_PREPARE => "PREPARE",
        PCM_RESET => "RESET",
        PCM_START => "START",
        PCM_DROP => "DROP",
        PCM_DRAIN => "DRAIN",
        PCM_PAUSE => "PAUSE",
        PCM_REWIND => "REWIND",
        PCM_RESUME => "RESUME",
        PCM_FORWARD => "FORWARD",
        PCM_WRITEI => "WRITEI",
        PCM_READI => "READI",
        PCM_WRITEN => "WRITEN",
        PCM_READN => "READN",
        _ => "UNKNOWN",
    }
}

/// Test handle on one endpoint: open nodes, drive the clock and faults, inspect everything.
#[derive(Clone)]
pub struct FakePcm {
    state: Arc<Mutex<PcmState>>,
    endpoint: AudioPcmEndpoint,
}

impl FakePcm {
    pub(crate) fn new(card: u32, spec: FakePcmSpec) -> Self {
        let endpoint = AudioPcmEndpoint {
            card_index: card,
            device_index: spec.device,
            direction: spec.direction,
        };
        let playback = spec.direction == AudioPcmDirection::Playback;
        let mut readiness = Readiness::new(playback);
        readiness.set(Level::Hangup);
        let state = PcmState {
            spec,
            card,
            open: false,
            disconnected: false,
            state: PCM_STATE_OPEN,
            suspended_state: PCM_STATE_OPEN,
            setup: None,
            software: Software::default(),
            hw_ptr: 0,
            appl_ptr: 0,
            hw_wrap: 0,
            avail_max: 0,
            ring: Vec::new(),
            clock_ns: CLOCK_ORIGIN_NS,
            trigger_ns: 0,
            tstamp_ns: 0,
            audio_frames: 0,
            driver_delay: 0,
            written: ByteLog::default(),
            played: ByteLog::default(),
            capture_queue: VecDeque::new(),
            readiness,
            faults: FaultTable::default(),
            calls: CallLog::default(),
            channel_map: None,
        };
        Self {
            state: Arc::new(Mutex::new(state)),
            endpoint,
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, PcmState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn endpoint(&self) -> AudioPcmEndpoint {
        self.endpoint
    }

    /// open(2) of the node: EBUSY while the substream is open, ENODEV after disconnection.
    pub fn open_node(&self) -> io::Result<FakePcmNode> {
        let mut state = self.lock();
        if state.disconnected {
            return Err(errno(ENODEV));
        }
        if state.open {
            return Err(errno(EBUSY));
        }
        state.open = true;
        state.reset_runtime();
        state.sync_readiness();
        let polled = state.readiness.polled.clone();
        Ok(FakePcmNode {
            state: self.state.clone(),
            polled,
        })
    }

    /// A factory for AudioPcmWorker or AudioSession: open a node, then AudioPcmDevice::open_node.
    pub fn factory(
        &self,
    ) -> impl FnOnce() -> Result<AudioPcmDevice, AudioPcmError> + Send + 'static {
        let pcm = self.clone();
        move || pcm.open_device()
    }

    pub fn open_device(&self) -> Result<AudioPcmDevice, AudioPcmError> {
        let node = self.open_node().map_err(|source| AudioPcmError::Io {
            operation: "open fake PCM node",
            source,
        })?;
        AudioPcmDevice::open_node(self.endpoint, Box::new(node))
    }

    /// Move the hardware pointer (and the clock) by frames; returns frames moved.
    pub fn advance(&self, frames: u64) -> u64 {
        let mut state = self.lock();
        let moved = state.advance(frames);
        state.sync_readiness();
        moved
    }

    pub fn suspend(&self) -> Result<(), i32> {
        let mut state = self.lock();
        let result = state.suspend();
        state.sync_readiness();
        result
    }

    pub fn force_xrun(&self) -> Result<(), i32> {
        let mut state = self.lock();
        let result = state.force_xrun();
        state.sync_readiness();
        result
    }

    pub fn disconnect(&self) {
        self.lock().disconnect();
    }

    /// Shift both pointers forward by frames (mod boundary), as after a long running time.
    pub fn jump_pointers(&self, frames: u64) {
        let mut state = self.lock();
        state.hw_ptr = state.add_pointer(state.hw_ptr, frames);
        state.appl_ptr = state.add_pointer(state.appl_ptr, frames);
    }

    pub fn push_capture(&self, bytes: &[u8]) {
        let mut state = self.lock();
        state.capture_queue.extend(bytes);
        while state.capture_queue.len() > CAPTURE_QUEUE_LIMIT {
            state.capture_queue.pop_front();
        }
    }

    pub fn set_driver_delay(&self, frames: i64) {
        self.lock().driver_delay = frames;
    }

    pub fn inject(&self, command: u32, fault: FakeFault, repeat: FakeRepeat) {
        self.lock().faults.inject(command, fault, repeat);
    }

    /// Hold the ioctl of command that follows passing calls of it (see FakeGate).
    pub fn gate(&self, command: u32, passing: usize) -> FakeGate {
        self.lock().faults.gate(command, passing)
    }

    pub fn clear_faults(&self) {
        self.lock().faults.clear();
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.lock().calls.snapshot()
    }

    pub fn dropped_calls(&self) -> usize {
        self.lock().calls.dropped()
    }

    pub fn clear_calls(&self) {
        self.lock().calls.clear();
    }

    pub fn written(&self) -> Vec<u8> {
        self.lock().written.bytes.iter().copied().collect()
    }

    pub fn played(&self) -> Vec<u8> {
        self.lock().played.bytes.iter().copied().collect()
    }

    pub fn dropped_log_bytes(&self) -> (usize, usize) {
        let state = self.lock();
        (state.written.dropped, state.played.dropped)
    }

    /// (state, hw_ptr, appl_ptr, avail) as the kernel runtime holds them.
    pub fn pointers(&self) -> (i32, u64, u64, u64) {
        let state = self.lock();
        (state.state, state.hw_ptr, state.appl_ptr, state.avail())
    }

    pub fn boundary(&self) -> u64 {
        self.lock().boundary()
    }

    pub fn is_open(&self) -> bool {
        self.lock().open
    }

    pub fn clock_ns(&self) -> u64 {
        self.lock().clock_ns
    }
}

/// The node the library owns; it shares state with every FakePcm handle of the endpoint.
pub struct FakePcmNode {
    state: Arc<Mutex<PcmState>>,
    polled: Arc<UnixStream>,
}

impl FakePcmNode {
    fn lock(&self) -> MutexGuard<'_, PcmState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Pre-call faults; Some(errno) aborts the call.
    fn pre_fault(state: &mut PcmState, command: u32) -> (Option<i32>, Option<FakeFault>) {
        match state.faults.take(command) {
            Some(FakeFault::Errno(code)) => (Some(code), None),
            Some(FakeFault::Disconnect) => {
                state.disconnect();
                (None, None)
            }
            Some(FakeFault::Suspend) => {
                let _ = state.suspend();
                (None, None)
            }
            Some(FakeFault::Xrun) => {
                let _ = state.force_xrun();
                (None, None)
            }
            other => (None, other),
        }
    }

    fn finish(&mut self, mut state: MutexGuard<'_, PcmState>, call: FakeCall) {
        state.sync_readiness();
        if !Arc::ptr_eq(&self.polled, &state.readiness.polled) {
            self.polled = state.readiness.polled.clone();
        }
        state.calls.push(call);
    }

    fn transfer(
        &mut self,
        command: u32,
        frames: usize,
        mut copy: impl FnMut(&mut PcmState, usize, usize, usize),
    ) -> io::Result<usize> {
        let shared = self.state.clone();
        let mut state = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (abort, post) = Self::pre_fault(&mut state, command);
        let result = match abort {
            Some(code) => Err(code),
            None => {
                let limit = match post {
                    Some(FakeFault::ShortTransfer(limit)) => frames.min(limit),
                    _ => frames,
                };
                let outcome = xfer(&mut state, command, limit, &mut copy);
                match (outcome, post) {
                    (Ok(done), Some(FakeFault::ExtraFrame)) => Ok(done + 1),
                    (Ok(_), Some(FakeFault::ErrnoAfter(code))) => Err(code),
                    (outcome, _) => outcome,
                }
            }
        };
        let call = FakeCall {
            command,
            name: pcm_command_name(command),
            detail: format!("{frames} -> {result:?}"),
            errno: result.err(),
        };
        self.finish(state, call);
        result.map_err(errno)
    }
}

/// __snd_pcm_lib_xfer for the nonblocking node; copy(state, ring_frame, data_frame, count).
fn xfer(
    state: &mut PcmState,
    command: u32,
    size: usize,
    copy: &mut dyn FnMut(&mut PcmState, usize, usize, usize),
) -> Result<usize, i32> {
    if state.disconnected {
        return Err(ENODEV);
    }
    let Some(setup) = state.setup else {
        return Err(EBADFD);
    };
    let interleaved = matches!(command, PCM_WRITEI | PCM_READI);
    if interleaved && setup.access != PCM_ACCESS_RW_INTERLEAVED && setup.channels > 1 {
        return Err(EINVAL);
    }
    if !interleaved && setup.access != PCM_ACCESS_RW_NONINTERLEAVED {
        return Err(EINVAL);
    }
    if size == 0 {
        return Ok(0);
    }
    match state.state {
        PCM_STATE_PREPARED | PCM_STATE_RUNNING | PCM_STATE_PAUSED => {}
        PCM_STATE_XRUN => return Err(EPIPE),
        PCM_STATE_SUSPENDED => return Err(ESTRPIPE),
        _ => return Err(EBADFD),
    }
    let playback = state.playback();
    if !playback
        && state.state == PCM_STATE_PREPARED
        && size as u64 >= state.software.start_threshold
    {
        state.start()?;
    }
    let mut avail = state.avail();
    let (mut remaining, mut done) = (size as u64, 0usize);
    let mut error = None;
    while remaining > 0 {
        if avail == 0 {
            if !playback && state.state == PCM_STATE_DRAINING {
                state.set_state(PCM_STATE_SETUP);
                break;
            }
            error = Some(EAGAIN);
            break;
        }
        let offset = state.appl_ptr % setup.buffer_size;
        let frames = remaining.min(avail).min(setup.buffer_size - offset);
        copy(state, offset as usize, done, frames as usize);
        state.appl_ptr = state.add_pointer(state.appl_ptr, frames);
        remaining -= frames;
        done += frames as usize;
        avail -= frames;
        if playback
            && state.state == PCM_STATE_PREPARED
            && state.hw_avail() >= state.software.start_threshold as i64
        {
            if let Err(code) = state.start() {
                error = Some(code);
                break;
            }
        }
    }
    if done > 0 {
        let _ = state.update_state();
        return Ok(done);
    }
    Err(error.unwrap_or(EAGAIN))
}

impl AudioPcmCharacterNode for FakePcmNode {
    fn ioctl(&mut self, command: u32, record: &mut [u8]) -> io::Result<()> {
        assert_eq!(
            record.len(),
            ioc_size(command),
            "record size of {command:#x}"
        );
        let gate = self.lock().faults.take_gate(command);
        if let Some(gate) = gate {
            gate.hold();
        }
        let shared = self.state.clone();
        let mut state = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (abort, post) = Self::pre_fault(&mut state, command);
        let result = match abort {
            Some(code) => Err(code),
            None if state.disconnected => Err(ENODEV),
            None => {
                let mut reply = record.to_vec();
                let outcome = dispatch(&mut state, command, &mut reply);
                let keep = outcome.is_ok() || matches!(command, PCM_REWIND | PCM_FORWARD);
                if keep {
                    record.copy_from_slice(&reply);
                }
                match (outcome, post) {
                    (Ok(()), Some(FakeFault::Corrupt(corrupt))) => {
                        corrupt(record);
                        Ok(())
                    }
                    (Ok(()), Some(FakeFault::ErrnoAfter(code))) => Err(code),
                    (outcome, _) => outcome,
                }
            }
        };
        let call = FakeCall {
            command,
            name: pcm_command_name(command),
            detail: format!(
                "{} after {}",
                state_name(state.state),
                pcm_command_name(command)
            ),
            errno: result.err(),
        };
        self.finish(state, call);
        result.map_err(errno)
    }

    fn write_interleaved(&mut self, samples: &[u8], frames: usize) -> io::Result<usize> {
        self.transfer(PCM_WRITEI, frames, |state, ring, data, count| {
            let frame_bytes = state.setup.map_or(0, |setup| setup.frame_bytes);
            let source = &samples[data * frame_bytes..(data + count) * frame_bytes];
            state.ring[ring * frame_bytes..(ring + count) * frame_bytes].copy_from_slice(source);
            state.written.extend(source);
        })
    }

    fn read_interleaved(&mut self, samples: &mut [u8], frames: usize) -> io::Result<usize> {
        self.transfer(PCM_READI, frames, |state, ring, data, count| {
            let frame_bytes = state.setup.map_or(0, |setup| setup.frame_bytes);
            let target = &mut samples[data * frame_bytes..(data + count) * frame_bytes];
            target.copy_from_slice(&state.ring[ring * frame_bytes..(ring + count) * frame_bytes]);
        })
    }

    fn write_planar(&mut self, planes: &[&[u8]], frames: usize) -> io::Result<usize> {
        self.transfer(PCM_WRITEN, frames, |state, ring, data, count| {
            let Some(setup) = state.setup else {
                return;
            };
            let mut interleaved = Vec::with_capacity(count * setup.frame_bytes);
            for frame in data..data + count {
                for plane in planes {
                    let start = frame * setup.sample_bytes;
                    interleaved.extend_from_slice(&plane[start..start + setup.sample_bytes]);
                }
            }
            let start = ring * setup.frame_bytes;
            state.ring[start..start + interleaved.len()].copy_from_slice(&interleaved);
            state.written.extend(&interleaved);
        })
    }

    fn read_planar(&mut self, planes: &mut [&mut [u8]], frames: usize) -> io::Result<usize> {
        self.transfer(PCM_READN, frames, |state, ring, data, count| {
            let Some(setup) = state.setup else {
                return;
            };
            for index in 0..count {
                let frame = (ring + index) * setup.frame_bytes;
                for (channel, plane) in planes.iter_mut().enumerate() {
                    let source = frame + channel * setup.sample_bytes;
                    let target = (data + index) * setup.sample_bytes;
                    plane[target..target + setup.sample_bytes]
                        .copy_from_slice(&state.ring[source..source + setup.sample_bytes]);
                }
            }
        })
    }

    fn readiness(&self) -> BorrowedFd<'_> {
        self.polled.as_fd()
    }
}

impl Drop for FakePcmNode {
    // close(2): the substream stops, frees its setup and becomes available again.
    fn drop(&mut self) {
        let mut state = self.lock();
        state.open = false;
        state.reset_runtime();
        state.sync_readiness();
    }
}

/// One ioctl against the endpoint state; record is a scratch copy of the caller's bytes.
fn dispatch(state: &mut PcmState, command: u32, record: &mut [u8]) -> Result<(), i32> {
    match command {
        PCM_PVERSION => put_u32(record, 0, state.spec.protocol),
        PCM_INFO => state.fill_info(record, 0),
        PCM_HW_REFINE => {
            let mut params = HwParams::decode(record);
            hw_params::refine(&mut params, &state.spec.constraints).map_err(|()| EINVAL)?;
            hw_params::fixup_unreferenced(&mut params, &state.spec.constraints);
            params.encode(record);
        }
        PCM_HW_PARAMS => hw_params_ioctl(state, record)?,
        PCM_SW_PARAMS => sw_params_ioctl(state, record)?,
        PCM_STATUS | PCM_STATUS_EXT => status_ioctl(state, record, command == PCM_STATUS_EXT),
        PCM_DELAY => {
            state.hwsync()?;
            put_i64(record, 0, state.delay());
        }
        PCM_SYNC_PTR => sync_ptr_ioctl(state, record)?,
        PCM_CHANNEL_INFO => channel_info_ioctl(state, record)?,
        PCM_PREPARE => prepare(state)?,
        PCM_RESET => {
            if !matches!(
                state.state,
                PCM_STATE_RUNNING | PCM_STATE_PREPARED | PCM_STATE_PAUSED | PCM_STATE_SUSPENDED
            ) {
                return Err(EBADFD);
            }
            state.hw_ptr = if state.running() {
                state.hw_ptr % state.buffer_size()
            } else {
                0
            };
            state.appl_ptr = state.hw_ptr;
        }
        PCM_START => state.start()?,
        PCM_DROP => {
            if matches!(state.state, PCM_STATE_OPEN | PCM_STATE_DISCONNECTED) {
                return Err(EBADFD);
            }
            state.set_state(PCM_STATE_SETUP);
        }
        PCM_DRAIN => drain(state)?,
        PCM_PAUSE => pause(state, get_i32(record, 0) != 0)?,
        PCM_RESUME => {
            if state.state != PCM_STATE_SUSPENDED {
                return Err(EBADFD);
            }
            if state.info_flags() & PCM_INFO_RESUME == 0 {
                return Err(ENOSYS);
            }
            let previous = state.suspended_state;
            state.set_state(previous);
        }
        PCM_REWIND | PCM_FORWARD => move_appl(state, record, command == PCM_REWIND)?,
        _ => return Err(ENOTTY),
    }
    Ok(())
}

fn hw_params_ioctl(state: &mut PcmState, record: &mut [u8]) -> Result<(), i32> {
    if !matches!(
        state.state,
        PCM_STATE_OPEN | PCM_STATE_SETUP | PCM_STATE_PREPARED
    ) {
        return Err(EBADFD);
    }
    let constraints = state.spec.constraints.clone();
    let mut params = HwParams::decode(record);
    hw_params::refine_all_and_choose(&mut params, &constraints).map_err(|()| EINVAL)?;
    hw_params::fixup_unreferenced(&mut params, &constraints);
    let value = |parameter: usize| params.interval(parameter).value();
    let format = params.masks[PARAM_FORMAT].single_value().ok_or(EINVAL)?;
    let access = params.masks[PARAM_ACCESS].single_value().ok_or(EINVAL)?;
    params.masks[PARAM_SUBFORMAT].single_value().ok_or(EINVAL)?;
    let (physical, _) = format_widths(format).ok_or(EINVAL)?;
    let channels = value(PARAM_CHANNELS) as usize;
    let buffer_size = u64::from(value(PARAM_BUFFER_SIZE));
    let sample_bytes = (physical / u8::BITS) as usize;
    let mut boundary = buffer_size.max(1);
    while boundary * 2 <= i64::MAX as u64 - buffer_size {
        boundary *= 2;
    }
    let setup = Setup {
        access,
        channels,
        rate: value(PARAM_RATE),
        period_size: u64::from(value(PARAM_PERIOD_SIZE)),
        buffer_size,
        sample_bytes,
        frame_bytes: sample_bytes * channels,
        boundary,
        info: params.info,
    };
    params.encode(record);
    state.ring = vec![0; buffer_size as usize * setup.frame_bytes];
    state.setup = Some(setup);
    state.software = Software {
        tstamp_mode: 0,
        tstamp_type: 0,
        avail_min: setup.period_size,
        start_threshold: 1,
        stop_threshold: buffer_size,
    };
    state.hw_ptr = 0;
    state.appl_ptr = 0;
    state.hw_wrap = 0;
    state.channel_map = None;
    state.state = PCM_STATE_SETUP;
    Ok(())
}

fn sw_params_ioctl(state: &mut PcmState, record: &mut [u8]) -> Result<(), i32> {
    if state.state == PCM_STATE_OPEN {
        return Err(EBADFD);
    }
    let tstamp_mode = get_i32(record, SW_TSTAMP_MODE);
    let proto = get_u32(record, SW_PROTO);
    let tstamp_type = get_u32(record, SW_TSTAMP_TYPE);
    let avail_min = get_u64(record, SW_AVAIL_MIN);
    let silence_threshold = get_u64(record, SW_SILENCE_THRESHOLD);
    let silence_size = get_u64(record, SW_SILENCE_SIZE);
    let boundary = state.boundary();
    if !(0..=PCM_TSTAMP_ENABLE).contains(&tstamp_mode)
        || (proto >= protocol_version(2, 0, 12) && tstamp_type > PCM_TSTAMP_TYPE_LAST)
        || avail_min == 0
    {
        return Err(EINVAL);
    }
    if silence_size >= boundary {
        if silence_threshold != 0 {
            return Err(EINVAL);
        }
    } else if silence_size > silence_threshold || silence_threshold > state.buffer_size() {
        return Err(EINVAL);
    }
    state.software = Software {
        tstamp_mode,
        tstamp_type: if proto >= protocol_version(2, 0, 12) {
            tstamp_type
        } else {
            state.software.tstamp_type
        },
        avail_min,
        start_threshold: get_u64(record, SW_START_THRESHOLD),
        stop_threshold: get_u64(record, SW_STOP_THRESHOLD),
    };
    put_u64(record, SW_BOUNDARY, boundary);
    if state.running() {
        state.update_state()?;
    }
    Ok(())
}

fn status_ioctl(state: &mut PcmState, record: &mut [u8], extended: bool) {
    let request = if extended {
        get_u32(record, STATUS_AUDIO_TSTAMP_DATA)
    } else {
        0
    };
    record.fill(0);
    put_i32(record, STATUS_STATE, state.state);
    put_i32(record, STATUS_SUSPENDED_STATE, state.suspended_state);
    put_u32(record, STATUS_AUDIO_TSTAMP_DATA, request);
    if state.state == PCM_STATE_OPEN {
        return;
    }
    if state.trigger_ns != 0 {
        put_timespec(record, STATUS_TRIGGER, state.trigger_ns);
    }
    let enabled = state.software.tstamp_mode == PCM_TSTAMP_ENABLE;
    state.refresh_timestamps();
    if state.running() && enabled {
        put_timespec(record, STATUS_TSTAMP, state.tstamp_ns);
        put_timespec(record, STATUS_DRIVER_TSTAMP, state.tstamp_ns);
        let rate = state.setup.map_or(1, |setup| u64::from(setup.rate));
        put_timespec(
            record,
            STATUS_AUDIO_TSTAMP,
            state.audio_frames * NANOSECONDS_PER_SECOND / rate,
        );
        if request & AUDIO_TSTAMP_TYPE_MASK != PCM_AUDIO_TSTAMP_TYPE_COMPAT {
            let report = 1 | (PCM_AUDIO_TSTAMP_TYPE_DEFAULT << 1);
            let data =
                (request & AUDIO_TSTAMP_REQUEST_MASK) | (report << AUDIO_TSTAMP_REPORT_SHIFT);
            put_u32(record, STATUS_AUDIO_TSTAMP_DATA, data);
        }
    } else if enabled {
        put_timespec(record, STATUS_TSTAMP, state.clock_ns);
    }
    put_u64(record, STATUS_APPL_PTR, state.appl_ptr);
    put_u64(record, STATUS_HW_PTR, state.hw_ptr);
    put_u64(record, STATUS_AVAIL, state.avail());
    put_i64(record, STATUS_DELAY, state.delay());
    put_u64(record, STATUS_AVAIL_MAX, state.avail_max);
    state.avail_max = 0;
}

fn sync_ptr_ioctl(state: &mut PcmState, record: &mut [u8]) -> Result<(), i32> {
    let flags = get_u32(record, SYNC_FLAGS);
    if flags & SYNC_PTR_HWSYNC != 0 {
        state.hwsync()?;
    }
    if flags & SYNC_PTR_APPL == 0 {
        let appl = get_u64(record, SYNC_APPL_PTR);
        if appl >= state.boundary() {
            return Err(EINVAL);
        }
        state.appl_ptr = appl;
    }
    if flags & SYNC_PTR_AVAIL_MIN == 0 {
        state.software.avail_min = get_u64(record, SYNC_AVAIL_MIN);
    }
    put_u64(record, SYNC_APPL_PTR, state.appl_ptr);
    put_u64(record, SYNC_AVAIL_MIN, state.software.avail_min);
    put_u64(record, SYNC_STATE, state.state as u32 as u64);
    put_u64(record, SYNC_HW_PTR, state.hw_ptr);
    put_timespec(record, SYNC_TSTAMP, state.tstamp_ns);
    put_u64(
        record,
        SYNC_SUSPENDED_STATE,
        state.suspended_state as u32 as u64,
    );
    let rate = state.setup.map_or(1, |setup| u64::from(setup.rate));
    put_timespec(
        record,
        SYNC_AUDIO_TSTAMP,
        state.audio_frames * NANOSECONDS_PER_SECOND / rate,
    );
    Ok(())
}

fn channel_info_ioctl(state: &mut PcmState, record: &mut [u8]) -> Result<(), i32> {
    let Some(setup) = state.setup else {
        return Err(EBADFD);
    };
    let channel = get_u32(record, CHANNEL_INFO_CHANNEL) as usize;
    if channel >= setup.channels {
        return Err(EINVAL);
    }
    let width = (setup.sample_bytes * u8::BITS as usize) as u32;
    let (offset, first, step) = if setup.info & PCM_INFO_MMAP == 0 {
        (-1, 0, 0)
    } else if matches!(
        setup.access,
        PCM_ACCESS_MMAP_INTERLEAVED | PCM_ACCESS_RW_INTERLEAVED
    ) {
        (0, channel as u32 * width, setup.channels as u32 * width)
    } else {
        let plane_bits = setup.buffer_size as u32 * width;
        (0, channel as u32 * plane_bits, width)
    };
    put_i64(record, CHANNEL_INFO_OFFSET, offset);
    put_u32(record, CHANNEL_INFO_FIRST, first);
    put_u32(record, CHANNEL_INFO_STEP, step);
    Ok(())
}

fn prepare(state: &mut PcmState) -> Result<(), i32> {
    match state.state {
        PCM_STATE_PAUSED | PCM_STATE_SUSPENDED => state.set_state(PCM_STATE_SETUP),
        PCM_STATE_OPEN | PCM_STATE_DISCONNECTED => return Err(EBADFD),
        _ if state.running() => return Err(EBUSY),
        _ => {}
    }
    state.appl_ptr = state.hw_ptr;
    state.state = PCM_STATE_PREPARED;
    Ok(())
}

fn drain(state: &mut PcmState) -> Result<(), i32> {
    if matches!(
        state.state,
        PCM_STATE_OPEN | PCM_STATE_DISCONNECTED | PCM_STATE_SUSPENDED
    ) {
        return Err(EBADFD);
    }
    if state.state == PCM_STATE_PAUSED {
        state.set_state(PCM_STATE_RUNNING);
    }
    if state.playback() {
        match state.state {
            PCM_STATE_PREPARED if state.avail() < state.buffer_size() => {
                state.set_state(PCM_STATE_DRAINING)
            }
            PCM_STATE_PREPARED | PCM_STATE_XRUN => state.set_state(PCM_STATE_SETUP),
            PCM_STATE_RUNNING => state.state = PCM_STATE_DRAINING,
            _ => {}
        }
    } else if state.state == PCM_STATE_RUNNING {
        let next = if state.avail() > 0 {
            PCM_STATE_DRAINING
        } else {
            PCM_STATE_SETUP
        };
        state.set_state(next);
    }
    Err(EAGAIN)
}

fn pause(state: &mut PcmState, push: bool) -> Result<(), i32> {
    if state.info_flags() & PCM_INFO_PAUSE == 0 {
        return Err(ENOSYS);
    }
    let (required, next) = if push {
        (PCM_STATE_RUNNING, PCM_STATE_PAUSED)
    } else {
        (PCM_STATE_PAUSED, PCM_STATE_RUNNING)
    };
    if state.state != required {
        return Err(EBADFD);
    }
    state.set_state(next);
    Ok(())
}

/// snd_pcm_rewind and snd_pcm_forward: the moved count is written back even on error.
fn move_appl(state: &mut PcmState, record: &mut [u8], rewind: bool) -> Result<(), i32> {
    let frames = get_u64(record, 0);
    if frames == 0 {
        put_u64(record, 0, 0);
        return Ok(());
    }
    if let Err(code) = state.hwsync() {
        put_i64(record, 0, -i64::from(code));
        return Err(code);
    }
    let limit = if rewind {
        state.hw_avail()
    } else {
        state.avail() as i64
    };
    let moved = if limit <= 0 {
        0
    } else {
        frames.min(limit as u64)
    };
    let no_rewinds = state.info_flags() & PCM_INFO_NO_REWINDS != 0;
    let applied = if rewind && no_rewinds {
        0
    } else if rewind {
        let boundary = state.boundary();
        state.appl_ptr = (state.appl_ptr + boundary - moved) % boundary;
        moved
    } else {
        state.appl_ptr = state.add_pointer(state.appl_ptr, moved);
        moved
    };
    put_u64(record, 0, applied);
    Ok(())
}
