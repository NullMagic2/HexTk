//! Bounded PCM playback, device-independent mixing, and deferred controls.

use crate::context::{MainContext, TaskId};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::signal::Signal;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::future::Future;
#[cfg(not(target_os = "windows"))]
use std::io::Write;
use std::pin::Pin;
#[cfg(not(target_os = "windows"))]
use std::process::{Command, Stdio};
use std::rc::{Rc, Weak};
use std::task::{Context, Poll, Waker};

pub const MAX_AUDIO_BYTES: usize = 32 * 1024 * 1024;
pub const MIN_SAMPLE_RATE: u32 = 8_000;
pub const MAX_SAMPLE_RATE: u32 = 192_000;
pub const MAX_CHANNELS: u8 = 8;
pub const MAX_PCM_FRAMES: usize = 65_536;

pub type MixerError = ToolkitError;

fn io_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, kind, msg)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormat { pub sample_rate: u32, pub channels: u8 }

impl Default for AudioFormat {
    fn default() -> Self { Self { sample_rate: 44_100, channels: 2 } }
}

impl AudioFormat {
    pub fn new(sample_rate: u32, channels: u8) -> Result<Self, ToolkitError> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(io_err(ErrorKind::InvalidText, "sample rate out of range"));
        }
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(io_err(ErrorKind::InvalidText, "channel count out of range"));
        }
        Ok(Self { sample_rate, channels })
    }
    pub const fn frame_bytes(self) -> usize { self.channels as usize * 2 }
}

#[derive(Clone, Debug)]
pub struct AudioOutput { format: AudioFormat, gain: f32, muted: bool }

impl Default for AudioOutput {
    fn default() -> Self { Self::new(AudioFormat::default()) }
}

impl AudioOutput {
    pub fn new(format: AudioFormat) -> Self { Self { format, gain: 1.0, muted: false } }
    pub const fn format(&self) -> AudioFormat { self.format }
    pub const fn gain(&self) -> f32 { self.gain }
    pub fn set_gain(&mut self, gain: f32) { self.gain = if gain.is_finite() { gain.clamp(0.0, 2.0) } else { 1.0 }; }
    pub const fn is_muted(&self) -> bool { self.muted }
    pub fn set_muted(&mut self, muted: bool) { self.muted = muted; }

    pub fn play_pcm_i16(&self, samples: &[i16]) -> Result<(), ToolkitError> {
        let byte_len = samples.len().saturating_mul(2);
        if byte_len > MAX_AUDIO_BYTES {
            return Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("audio: buffer too large: {byte_len:?}")));
        }
        if !samples.len().is_multiple_of(self.format.channels as usize) {
            return Err(io_err(ErrorKind::InvalidArgument, "audio: unaligned buffer"));
        }
        if self.muted || samples.is_empty() || self.gain == 0.0 { return Ok(()); }
        let mut bytes = Vec::with_capacity(byte_len);
        for &sample in samples {
            let scaled = if (self.gain - 1.0).abs() <= f32::EPSILON {
                sample
            } else {
                (f32::from(sample) * self.gain).round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
            };
            bytes.extend_from_slice(&scaled.to_le_bytes());
        }
        play_raw_pcm(self.format, &bytes)
    }

    pub fn play_tone(&self, frequency_hz: f32, duration_ms: u32) -> Result<(), ToolkitError> {
        if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
            return Err(io_err(ErrorKind::InvalidText, "frequency must be positive"));
        }
        let frames = ((u64::from(self.format.sample_rate) * u64::from(duration_ms)) / 1_000) as usize;
        let channels = self.format.channels as usize;
        let sample_count = frames.saturating_mul(channels);
        if sample_count.saturating_mul(2) > MAX_AUDIO_BYTES {
            return Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("audio: buffer too large: {:?}", sample_count.saturating_mul(2))));
        }
        let mut samples = Vec::with_capacity(sample_count);
        let (rate, fade) = (self.format.sample_rate as f32, (frames / 20).clamp(1, 256));
        for frame in 0..frames {
            let env = if frame < fade { frame as f32 / fade as f32 }
                else if frame + fade > frames { (frames - frame) as f32 / fade as f32 }
                else { 1.0 };
            let phase = 2.0 * std::f32::consts::PI * frequency_hz * (frame as f32 / rate);
            let value = (phase.sin() * env * 12_000.0).round() as i16;
            samples.extend(std::iter::repeat_n(value, channels));
        }
        self.play_pcm_i16(&samples)
    }
}

pub fn play_raw_pcm(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
    if bytes.len() > MAX_AUDIO_BYTES {
        return Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("audio: buffer too large: {:?}", bytes.len())));
    }
    if !bytes.len().is_multiple_of(format.frame_bytes()) {
        return Err(io_err(ErrorKind::InvalidArgument, "audio: unaligned buffer"));
    }
    if bytes.is_empty() { return Ok(()); }
    #[cfg(target_os = "windows")]
    {
        return crate::win32::wasapi::play_raw_pcm_wasapi(format, bytes);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (rate, ch) = (format.sample_rate.to_string(), format.channels.to_string());
        let backends: [(&str, &[&str]); 2] = [
            ("paplay", &["--raw", "--format=s16le", "--rate", &rate, "--channels", &ch]),
            ("aplay", &["-q", "-t", "raw", "-f", "S16_LE", "-r", &rate, "-c", &ch]),
        ];
        for (program, args) in backends {
            match Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() { stdin.write_all(bytes)?; }
                    let status = child.wait()?;
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("audio: playback failed: {:?}", status.code().unwrap_or(-1))))
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(ToolkitError::from(e)),
            }
        }
        Err(io_err(ErrorKind::Unavailable, "audio: no backend available"))
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AudioCardId(u64);

impl AudioCardId {
    pub const fn new(value: u64) -> Self { Self(value) }
    pub const fn value(self) -> u64 { self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChannelPosition {
    FrontLeft, FrontRight, FrontCenter, LowFrequency, RearLeft, RearRight,
    SideLeft, SideRight, RearLeftCenter, RearRightCenter,
}

use ChannelPosition::*;
const STEREO_CHANNELS: [ChannelPosition; 2] = [FrontLeft, FrontRight];
const SURROUND_51_CHANNELS: [ChannelPosition; 6] = [FrontLeft, FrontRight, FrontCenter, LowFrequency, RearLeft, RearRight];
const SURROUND_71_CHANNELS: [ChannelPosition; 8] = [FrontLeft, FrontRight, FrontCenter, LowFrequency, RearLeft, RearRight, SideLeft, SideRight];
const SIDE_51_CHANNELS: [ChannelPosition; 6] = [FrontLeft, FrontRight, FrontCenter, LowFrequency, SideLeft, SideRight];
pub const HDA_SURROUND_71_CHANNELS: [ChannelPosition; 8] = [FrontLeft, FrontRight, RearLeftCenter, RearRightCenter, FrontCenter, LowFrequency, RearLeft, RearRight];
pub const HDA_SURROUND_51_CHANNELS: [ChannelPosition; 6] = [FrontLeft, FrontRight, RearLeft, RearRight, FrontCenter, LowFrequency];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SoundMode { Stereo, Surround51, Surround71 }

impl SoundMode {
    pub const fn channels(self) -> &'static [ChannelPosition] {
        match self {
            Self::Stereo => &STEREO_CHANNELS,
            Self::Surround51 => &SURROUND_51_CHANNELS,
            Self::Surround71 => &SURROUND_71_CHANNELS,
        }
    }

    pub const fn hda_channels(self) -> &'static [ChannelPosition] {
        match self {
            Self::Stereo => &STEREO_CHANNELS,
            Self::Surround51 => &HDA_SURROUND_51_CHANNELS,
            Self::Surround71 => &HDA_SURROUND_71_CHANNELS,
        }
    }

    pub fn accepts_positions(self, positions: &[ChannelPosition]) -> bool {
        let dup = positions.iter().enumerate().any(|(i, p)| positions[..i].contains(p));
        if positions.len() != self.channels().len() || dup { return false; }
        let covers = |layout: &[ChannelPosition]| layout.iter().all(|p| positions.contains(p));
        covers(self.channels())
            || (self == Self::Surround51 && covers(&SIDE_51_CHANNELS))
            || (self == Self::Surround71 && covers(&HDA_SURROUND_71_CHANNELS))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume(f32);

impl Volume {
    pub const SILENT: Self = Self(0.0);
    pub const FULL: Self = Self(1.0);
    pub fn new(value: f32) -> Result<Self, MixerError> {
        if (0.0..=1.0).contains(&value) { Ok(Self(value)) } else { Err(io_err(ErrorKind::InvalidArgument, "mixer: invalid volume")) }
    }
    pub const fn value(self) -> f32 { self.0 }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioCard { id: AudioCardId, name: String, modes: Vec<SoundMode> }

impl AudioCard {
    pub fn new(id: AudioCardId, name: impl Into<String>, modes: Vec<SoundMode>) -> Result<Self, MixerError> {
        let name = name.into();
        if name.trim().is_empty() { return Err(io_err(ErrorKind::InvalidText, "mixer: empty card name")); }
        if modes.is_empty() { return Err(io_err(ErrorKind::InvalidText, "mixer: empty profiles")); }
        if modes.iter().collect::<BTreeSet<_>>().len() != modes.len() {
            return Err(io_err(ErrorKind::AlreadyAttached, "mixer: duplicate profiles"));
        }
        Ok(Self { id, name, modes })
    }
    pub const fn id(&self) -> AudioCardId { self.id }
    pub fn name(&self) -> &str { &self.name }
    pub fn modes(&self) -> &[SoundMode] { &self.modes }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioSelection { pub card: AudioCardId, pub mode: SoundMode }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelControl { pub position: ChannelPosition, pub volume: Volume, pub muted: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct AudioSnapshot {
    pub selection: Option<AudioSelection>,
    pub global_volume: Volume,
    pub channels: Vec<ChannelControl>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioCommand {
    Select(AudioSelection),
    SetGlobalVolume(Volume),
    SetChannelVolume { channel: ChannelPosition, volume: Volume },
    SetChannelMuted { channel: ChannelPosition, muted: bool },
}

pub trait AudioBackend {
    fn cards(&self) -> Vec<AudioCard>;
    fn snapshot(&self) -> AudioSnapshot;
    fn apply(&mut self, command: AudioCommand) -> Result<AudioSnapshot, MixerError>;
}

pub struct VirtualMixer { cards: Vec<AudioCard>, snapshot: AudioSnapshot }

impl VirtualMixer {
    pub fn new(cards: Vec<AudioCard>) -> Result<Self, MixerError> {
        if cards.iter().map(AudioCard::id).collect::<BTreeSet<_>>().len() != cards.len() {
            return Err(io_err(ErrorKind::AlreadyAttached, "mixer: duplicate card"));
        }
        Ok(Self {
            cards,
            snapshot: AudioSnapshot { selection: None, global_volume: Volume::FULL, channels: Vec::new() },
        })
    }

    pub fn render_interleaved(&self, samples: &[f32]) -> Result<Vec<f32>, MixerError> {
        let sel = self.snapshot.selection.ok_or_else(|| io_err(ErrorKind::NotFound, "mixer: no selection"))?;
        let count = sel.mode.channels().len();
        if samples.len() % count != 0 { return Err(io_err(ErrorKind::InvalidArgument, "mixer: invalid pcm shape")); }
        if samples.len() / count > MAX_PCM_FRAMES { return Err(io_err(ErrorKind::InvalidArgument, "mixer: buffer too large")); }
        if samples.iter().any(|s| !(-1.0..=1.0).contains(s)) { return Err(io_err(ErrorKind::InvalidArgument, "mixer: invalid sample")); }
        let global = f64::from(self.snapshot.global_volume.value());
        Ok(samples.chunks_exact(count).flat_map(|frame| {
            frame.iter().zip(&self.snapshot.channels).map(move |(s, c)| {
                if c.muted { 0.0 } else { (f64::from(*s) * f64::from(c.volume.value()) * global) as f32 }
            })
        }).collect())
    }

    fn channel_mut(&mut self, channel: ChannelPosition) -> Result<&mut ChannelControl, MixerError> {
        if self.snapshot.selection.is_none() { return Err(io_err(ErrorKind::NotFound, "mixer: no selection")); }
        self.snapshot.channels.iter_mut().find(|c| c.position == channel)
            .ok_or_else(|| io_err(ErrorKind::Unsupported, "mixer: unsupported channel"))
    }
}

impl AudioBackend for VirtualMixer {
    fn cards(&self) -> Vec<AudioCard> { self.cards.clone() }
    fn snapshot(&self) -> AudioSnapshot { self.snapshot.clone() }

    fn apply(&mut self, command: AudioCommand) -> Result<AudioSnapshot, MixerError> {
        match command {
            AudioCommand::Select(sel) => {
                let card = self.cards.iter().find(|c| c.id == sel.card)
                    .ok_or_else(|| io_err(ErrorKind::NotFound, "mixer: unknown card"))?;
                if !card.modes.contains(&sel.mode) {
                    return Err(io_err(ErrorKind::Unsupported, "mixer: unsupported mode"));
                }
                if self.snapshot.selection != Some(sel) {
                    self.snapshot.selection = Some(sel);
                    self.snapshot.channels = sel.mode.channels().iter()
                        .map(|&position| ChannelControl { position, volume: Volume::FULL, muted: false })
                        .collect();
                }
            }
            AudioCommand::SetGlobalVolume(v) => self.snapshot.global_volume = v,
            AudioCommand::SetChannelVolume { channel, volume } => self.channel_mut(channel)?.volume = volume,
            AudioCommand::SetChannelMuted { channel, muted } => self.channel_mut(channel)?.muted = muted,
        }
        Ok(self.snapshot())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AudioOutcome { Applied(AudioSnapshot), Failed(MixerError), Cancelled, ControllerDropped }

#[derive(Clone, Debug, PartialEq)]
pub struct AudioChange { pub previous: AudioSnapshot, pub current: AudioSnapshot }

#[derive(Default)]
struct Completion { outcome: Option<AudioOutcome>, waker: Option<Waker> }
type SharedCompletion = Rc<RefCell<Completion>>;

fn commit(completion: &SharedCompletion, outcome: AudioOutcome) -> Option<Waker> {
    let mut c = completion.borrow_mut();
    if c.outcome.is_some() { return None; }
    c.outcome = Some(outcome);
    c.waker.take()
}

fn finish(completion: &SharedCompletion, outcome: AudioOutcome) {
    if let Some(w) = commit(completion, outcome) { w.wake(); }
}

struct CompletionGuard(SharedCompletion);
impl Drop for CompletionGuard {
    fn drop(&mut self) { finish(&self.0, AudioOutcome::Cancelled); }
}

#[doc(hidden)]
pub struct ControllerInner<B> {
    context: MainContext,
    backend: RefCell<B>,
    pending: RefCell<Vec<Weak<RefCell<Completion>>>>,
    changed: Signal<AudioChange>,
}

impl<B> Drop for ControllerInner<B> {
    fn drop(&mut self) {
        for c in self.pending.get_mut().drain(..).filter_map(|w| w.upgrade()) {
            finish(&c, AudioOutcome::ControllerDropped);
        }
    }
}

pub struct AudioController<B: AudioBackend + 'static> { inner: Rc<ControllerInner<B>> }

impl<B: AudioBackend + 'static> crate::handle::RcHandle for AudioController<B> {
    type Inner = ControllerInner<B>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}

pub type WeakAudioController<B> = crate::handle::WeakHandle<AudioController<B>>;

impl<B: AudioBackend + 'static> Clone for AudioController<B> {
    fn clone(&self) -> Self { Self { inner: self.inner.clone() } }
}

impl<B: AudioBackend + 'static> AudioController<B> {
    pub fn new(backend: B, context: &MainContext) -> Self {
        Self {
            inner: Rc::new(ControllerInner {
                context: context.clone(),
                backend: RefCell::new(backend),
                pending: RefCell::new(Vec::new()),
                changed: Signal::new(),
            }),
        }
    }
    pub fn cards(&self) -> Vec<AudioCard> { self.inner.backend.borrow().cards() }
    pub fn snapshot(&self) -> AudioSnapshot { self.inner.backend.borrow().snapshot() }
    pub fn downgrade(&self) -> WeakAudioController<B> { crate::handle::RcHandle::downgrade(self) }

    crate::signal_methods! {
        pub connect connect_changed(&AudioChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    pub fn request(&self, command: AudioCommand) -> AudioFuture {
        let completion = SharedCompletion::default();
        let guard = CompletionGuard(completion.clone());
        let controller = Rc::downgrade(&self.inner);
        let task = self.inner.context.post(move || {
            let Some(ctrl) = controller.upgrade() else {
                finish(&guard.0, AudioOutcome::ControllerDropped);
                return;
            };
            let result = {
                let mut b = ctrl.backend.borrow_mut();
                let prev = b.snapshot();
                b.apply(command).map(|cur| (prev, cur))
            };
            let (outcome, change) = match result {
                Ok((previous, current)) => {
                    let ch = (previous != current).then(|| AudioChange { previous, current: current.clone() });
                    (AudioOutcome::Applied(current), ch)
                }
                Err(e) => (AudioOutcome::Failed(e), None),
            };
            let waker = commit(&guard.0, outcome);
            if let Some(ch) = change { ctrl.changed.emit(&ch); }
            if let Some(w) = waker { w.wake(); }
        });
        let mut pending = self.inner.pending.borrow_mut();
        pending.retain(|w| w.upgrade().is_some_and(|c| c.borrow().outcome.is_none()));
        pending.push(Rc::downgrade(&completion));
        AudioFuture { context: self.inner.context.clone(), task, completion }
    }
}

impl AudioController<VirtualMixer> {
    pub fn render_interleaved(&self, samples: &[f32]) -> Result<Vec<f32>, MixerError> {
        self.inner.backend.borrow().render_interleaved(samples)
    }
}

pub struct AudioFuture { context: MainContext, task: TaskId, completion: SharedCompletion }

impl AudioFuture {
    pub fn cancel(&self) -> bool {
        self.completion.borrow().outcome.is_none() && self.context.cancel(self.task)
    }
}

impl Future for AudioFuture {
    type Output = AudioOutcome;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut c = self.completion.borrow_mut();
        if let Some(out) = &c.outcome { return Poll::Ready(out.clone()); }
        if c.waker.as_ref().is_none_or(|w| !w.will_wake(cx.waker())) {
            c.waker = Some(cx.waker().clone());
        }
        Poll::Pending
    }
}

impl Drop for AudioFuture {
    fn drop(&mut self) { self.cancel(); }
}
