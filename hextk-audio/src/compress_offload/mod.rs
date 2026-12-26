//! Module: hextk_audio::compress_offload
//! Purpose: Safe Linux ALSA Compress Offload and Intel SOF / ASoC DSP integration.
//! Created: 2026-12-26
//! Architecture: All unsafe kernel ioctl/poll/write syscalls stay isolated in linux_uapi.
//! This module provides a validated compress stream state machine, gapless track transitions,
//! SOF DSP topology & hardware kcontrol discovery, deterministic mock backend, and automatic
//! transparent fallback to AudioPcmDevice mmap PCM when hardware offload is disabled or absent.

#![deny(unsafe_code)]

mod linux_uapi;

use crate::accel::{
    AlsaCompressCaps, AudioAccelController, AudioAccelTelemetry, AudioFallbackReason,
    hardware_dsp_offload, sound_acceleration,
};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub use linux_uapi::{
    CompressUapiLayout, MAX_NUM_BITRATES, MAX_NUM_CODEC_DESCRIPTORS, MAX_NUM_CODECS,
    MAX_NUM_SAMPLE_RATES, NativePollOutcome, SND_AUDIOCODEC_AAC, SND_AUDIOCODEC_ALAC,
    SND_AUDIOCODEC_FLAC, SND_AUDIOCODEC_MP3, SND_AUDIOCODEC_OPUS_RAW, SND_AUDIOCODEC_PCM,
    SND_AUDIOCODEC_VORBIS, SND_COMPRESS_ACCEL, SND_COMPRESS_CAPTURE, SND_COMPRESS_PLAYBACK,
    SNDRV_COMPRESS_AVAIL, SNDRV_COMPRESS_AVAIL64, SNDRV_COMPRESS_DRAIN,
    SNDRV_COMPRESS_ENCODER_DELAY, SNDRV_COMPRESS_ENCODER_PADDING, SNDRV_COMPRESS_GET_CAPS,
    SNDRV_COMPRESS_GET_CODEC_CAPS, SNDRV_COMPRESS_GET_METADATA, SNDRV_COMPRESS_GET_PARAMS,
    SNDRV_COMPRESS_IOCTL_VERSION, SNDRV_COMPRESS_NEXT_TRACK, SNDRV_COMPRESS_PARTIAL_DRAIN,
    SNDRV_COMPRESS_PAUSE, SNDRV_COMPRESS_RESUME, SNDRV_COMPRESS_SET_METADATA,
    SNDRV_COMPRESS_SET_PARAMS, SNDRV_COMPRESS_START, SNDRV_COMPRESS_STOP, SNDRV_COMPRESS_TSTAMP,
    SNDRV_COMPRESS_TSTAMP64, SNDRV_COMPRESS_VERSION, uapi_layout,
};

/// Default fragment size requested when configuring a hardware compress ring (32 KiB).
pub const DEFAULT_COMPRESS_FRAGMENT_SIZE: u32 = 32 * 1024;
/// Default number of fragments requested in a hardware compress ring.
pub const DEFAULT_COMPRESS_FRAGMENTS: u32 = 8;

/// Audio codec identifiers supported by Linux ALSA compress offload DSPs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum CompressCodec {
    Pcm,
    Mp3,
    Aac,
    Vorbis,
    Flac,
    Alac,
    Opus,
}

impl CompressCodec {
    pub const fn to_uapi_id(self) -> u32 {
        match self {
            Self::Pcm => SND_AUDIOCODEC_PCM,
            Self::Mp3 => SND_AUDIOCODEC_MP3,
            Self::Aac => SND_AUDIOCODEC_AAC,
            Self::Vorbis => SND_AUDIOCODEC_VORBIS,
            Self::Flac => SND_AUDIOCODEC_FLAC,
            Self::Alac => SND_AUDIOCODEC_ALAC,
            Self::Opus => SND_AUDIOCODEC_OPUS_RAW,
        }
    }

    pub const fn from_uapi_id(id: u32) -> Option<Self> {
        match id {
            SND_AUDIOCODEC_PCM => Some(Self::Pcm),
            SND_AUDIOCODEC_MP3 => Some(Self::Mp3),
            SND_AUDIOCODEC_AAC => Some(Self::Aac),
            SND_AUDIOCODEC_VORBIS => Some(Self::Vorbis),
            SND_AUDIOCODEC_FLAC => Some(Self::Flac),
            SND_AUDIOCODEC_ALAC => Some(Self::Alac),
            SND_AUDIOCODEC_OPUS_RAW => Some(Self::Opus),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Pcm => "PCM",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Vorbis => "Vorbis",
            Self::Flac => "FLAC",
            Self::Alac => "ALAC",
            Self::Opus => "Opus",
        }
    }
}

/// Direction supported by a Linux compress offload node.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CompressDirection {
    #[default]
    Playback,
    Capture,
    Accel,
}

impl CompressDirection {
    pub const fn from_uapi(raw: u32) -> Self {
        match raw {
            SND_COMPRESS_CAPTURE => Self::Capture,
            SND_COMPRESS_ACCEL => Self::Accel,
            _ => Self::Playback,
        }
    }

    pub const fn to_uapi(self) -> u32 {
        match self {
            Self::Playback => SND_COMPRESS_PLAYBACK,
            Self::Capture => SND_COMPRESS_CAPTURE,
            Self::Accel => SND_COMPRESS_ACCEL,
        }
    }
}

/// Validated lifecycle state of a hardware compress offload stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressStreamState {
    Open,
    Configured,
    Prepared,
    Running,
    Paused,
    Draining,
    PartialDraining,
    Stopped,
    FallbackPcm,
}

impl CompressStreamState {
    pub const fn is_hardware_active(self) -> bool {
        matches!(
            self,
            Self::Running | Self::Paused | Self::Draining | Self::PartialDraining
        )
    }

    pub const fn is_fallback_pcm(self) -> bool {
        matches!(self, Self::FallbackPcm)
    }
}

/// Hardware capabilities reported by SNDRV_COMPRESS_GET_CAPS.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompressCaps {
    pub protocol_version: u32,
    pub direction: CompressDirection,
    pub min_fragment_size: u32,
    pub max_fragment_size: u32,
    pub min_fragments: u32,
    pub max_fragments: u32,
    pub supported_codecs: Vec<CompressCodec>,
}

impl Default for CompressCaps {
    fn default() -> Self {
        Self {
            protocol_version: SNDRV_COMPRESS_VERSION,
            direction: CompressDirection::Playback,
            min_fragment_size: 4_096,
            max_fragment_size: 256 * 1024,
            min_fragments: 2,
            max_fragments: 32,
            supported_codecs: vec![
                CompressCodec::Pcm,
                CompressCodec::Mp3,
                CompressCodec::Aac,
                CompressCodec::Flac,
                CompressCodec::Opus,
            ],
        }
    }
}

impl CompressCaps {
    pub fn supports_codec(&self, codec: CompressCodec) -> bool {
        self.supported_codecs.contains(&codec)
    }

    /// Clamps requested fragment size and count into the DSP hardware limits.
    pub fn clamp_buffer(&self, fragment_size: u32, fragments: u32) -> (u32, u32) {
        let min_fs = self.min_fragment_size.max(1);
        let max_fs = self.max_fragment_size.max(min_fs);
        let min_fr = self.min_fragments.max(1);
        let max_fr = self.max_fragments.max(min_fr);
        (
            fragment_size.clamp(min_fs, max_fs),
            fragments.clamp(min_fr, max_fr),
        )
    }
}

/// Detailed capability descriptors returned by SNDRV_COMPRESS_GET_CODEC_CAPS.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompressCodecCaps {
    pub codec: CompressCodec,
    pub max_channels: u32,
    pub sample_rates: Vec<u32>,
    pub bit_rates: Vec<u32>,
    pub min_buffer_bytes: u32,
    pub profiles: u32,
    pub modes: u32,
    pub formats: u32,
}

impl CompressCodecCaps {
    pub fn default_for(codec: CompressCodec) -> Self {
        Self {
            codec,
            max_channels: 2,
            sample_rates: vec![44_100, 48_000, 96_000],
            bit_rates: vec![128_000, 192_000, 320_000],
            min_buffer_bytes: 8_192,
            profiles: 1,
            modes: 1,
            formats: 1,
        }
    }
}

/// Stream and codec configuration passed to SNDRV_COMPRESS_SET_PARAMS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompressParams {
    pub codec: CompressCodec,
    pub channels: u32,
    pub sample_rate: u32,
    pub bit_rate: u32,
    pub fragment_size: u32,
    pub fragments: u32,
    pub no_wake_mode: bool,
    pub profile: u32,
    pub format: u32,
    pub align: u32,
}

impl CompressParams {
    pub const fn new(codec: CompressCodec, channels: u32, sample_rate: u32, bit_rate: u32) -> Self {
        Self {
            codec,
            channels,
            sample_rate,
            bit_rate,
            fragment_size: DEFAULT_COMPRESS_FRAGMENT_SIZE,
            fragments: DEFAULT_COMPRESS_FRAGMENTS,
            no_wake_mode: false,
            profile: 0,
            format: 0,
            align: 0,
        }
    }

    pub const fn pcm(channels: u32, sample_rate: u32) -> Self {
        Self::new(CompressCodec::Pcm, channels, sample_rate, 0)
    }

    pub const fn mp3(channels: u32, sample_rate: u32, bit_rate: u32) -> Self {
        Self::new(CompressCodec::Mp3, channels, sample_rate, bit_rate)
    }

    pub const fn aac(channels: u32, sample_rate: u32, bit_rate: u32) -> Self {
        Self::new(CompressCodec::Aac, channels, sample_rate, bit_rate)
    }

    pub const fn flac(channels: u32, sample_rate: u32) -> Self {
        Self::new(CompressCodec::Flac, channels, sample_rate, 0)
    }

    pub const fn opus(channels: u32, sample_rate: u32, bit_rate: u32) -> Self {
        Self::new(CompressCodec::Opus, channels, sample_rate, bit_rate)
    }

    pub const fn with_ring(mut self, fragment_size: u32, fragments: u32) -> Self {
        self.fragment_size = fragment_size;
        self.fragments = fragments;
        self
    }

    pub const fn ring_capacity_bytes(&self) -> u64 {
        (self.fragment_size as u64).saturating_mul(self.fragments as u64)
    }
}

/// Gapless encoder delay and trailing padding metadata (in PCM frames).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompressGaplessMetadata {
    pub encoder_delay: u32,
    pub encoder_padding: u32,
}

/// Hardware playback timestamp reported by SNDRV_COMPRESS_TSTAMP / TSTAMP64.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompressTimestamp {
    pub byte_offset: u32,
    pub copied_total: u64,
    pub pcm_frames: u64,
    pub pcm_io_frames: u64,
    pub sampling_rate: u32,
}

impl CompressTimestamp {
    /// Converts rendered hardware pcm_io_frames into playback position in microseconds.
    pub const fn playback_position_us(&self) -> u64 {
        if self.sampling_rate == 0 {
            return 0;
        }
        (self.pcm_io_frames.saturating_mul(1_000_000)) / (self.sampling_rate as u64)
    }
}

/// Available ring buffer space and paired timestamp from SNDRV_COMPRESS_AVAIL.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompressAvail {
    pub avail_bytes: u64,
    pub timestamp: CompressTimestamp,
}

/// Structured errors returned by ALSA compress offload operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CompressError {
    DeviceNotFound { path: PathBuf },
    PermissionDenied { path: PathBuf },
    UnsupportedCodec(CompressCodec),
    UnsupportedPlatform,
    InvalidState { state: CompressStreamState, operation: &'static str },
    InvalidParameter(&'static str),
    WouldBlock,
    BrokenPipe,
    DeviceDisconnected,
    HardwareOffloadDisabled,
    Io { operation: &'static str, code: Option<i32>, message: String },
}

impl CompressError {
    pub fn from_io(operation: &'static str, err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::NotFound => Self::DeviceNotFound {
                path: PathBuf::new(),
            },
            io::ErrorKind::PermissionDenied => Self::PermissionDenied {
                path: PathBuf::new(),
            },
            io::ErrorKind::WouldBlock => Self::WouldBlock,
            io::ErrorKind::BrokenPipe => Self::BrokenPipe,
            io::ErrorKind::Unsupported => Self::UnsupportedPlatform,
            _ => match err.raw_os_error() {
                Some(19) | Some(6) => Self::DeviceDisconnected,
                Some(32) => Self::BrokenPipe,
                Some(11) => Self::WouldBlock,
                code => Self::Io {
                    operation,
                    code,
                    message: err.to_string(),
                },
            },
        }
    }

    pub const fn fallback_reason(&self) -> AudioFallbackReason {
        match self {
            Self::UnsupportedCodec(_) => AudioFallbackReason::UnsupportedHardwareFormat,
            Self::DeviceDisconnected | Self::BrokenPipe => AudioFallbackReason::EndpointDisconnected,
            _ => AudioFallbackReason::HardwareOffloadUnavailable,
        }
    }
}

impl fmt::Display for CompressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceNotFound { path } => {
                write!(f, "alsa compress device not found: {}", path.display())
            }
            Self::PermissionDenied { path } => {
                write!(f, "alsa compress permission denied: {}", path.display())
            }
            Self::UnsupportedCodec(codec) => {
                write!(f, "alsa compress codec unsupported by DSP: {}", codec.name())
            }
            Self::UnsupportedPlatform => {
                f.write_str("alsa compress offload is only supported on Linux")
            }
            Self::InvalidState { state, operation } => {
                write!(f, "alsa compress invalid state {state:?} for {operation}")
            }
            Self::InvalidParameter(msg) => write!(f, "alsa compress invalid parameter: {msg}"),
            Self::WouldBlock => f.write_str("alsa compress ring buffer full (EAGAIN)"),
            Self::BrokenPipe => f.write_str("alsa compress stream xrun or broken pipe"),
            Self::DeviceDisconnected => f.write_str("alsa compress device disconnected"),
            Self::HardwareOffloadDisabled => {
                f.write_str("hardware DSP offload disabled by sound acceleration toggle")
            }
            Self::Io {
                operation,
                code,
                message,
            } => write!(f, "alsa compress {operation} failed (errno={code:?}): {message}"),
        }
    }
}

impl Error for CompressError {}

/// Vendor classification for detected ASoC / SOF DSP audio cards.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SofDspVendor {
    IntelSof,
    AmdAcp,
    QualcommAsoc,
    GenericAsocDsp,
}

/// Hardware DSP mixer/EQ control role identified on a SOF or ASoC sound card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SofControlKind {
    Volume,
    Equalizer,
    DspPipeline,
    Mute,
}

/// Hardware kcontrol hint discovered for a SOF or ASoC card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SofHardwareControlHint {
    pub name: String,
    pub kind: SofControlKind,
}

/// Discovered /dev/snd/comprC{card}D{device} character device descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SofCompressNode {
    pub card_index: u32,
    pub device_index: u32,
    pub path: PathBuf,
    pub direction_hint: Option<CompressDirection>,
}

/// Discovered Intel SOF or ASoC DSP card with paired compress nodes and hardware kcontrols.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SofDspCardInfo {
    pub card_index: u32,
    pub card_id: String,
    pub driver_name: Option<String>,
    pub vendor: SofDspVendor,
    pub compress_nodes: Vec<SofCompressNode>,
    pub hardware_kcontrols: Vec<SofHardwareControlHint>,
}

/// Complete Linux SOF / ASoC DSP offload topology snapshot.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SofDspTopology {
    pub cards: Vec<SofDspCardInfo>,
    pub all_compress_nodes: Vec<SofCompressNode>,
}

impl SofDspTopology {
    pub fn has_compress_offload(&self) -> bool {
        !self.all_compress_nodes.is_empty()
    }

    pub fn has_sof_dsp(&self) -> bool {
        !self.cards.is_empty()
    }

    pub fn first_compress_node(&self) -> Option<&SofCompressNode> {
        self.all_compress_nodes.first()
    }

    pub fn card_for_index(&self, card_index: u32) -> Option<&SofDspCardInfo> {
        self.cards.iter().find(|c| c.card_index == card_index)
    }

    /// Converts this topology into the compact AlsaCompressCaps used by AudioAccelCapabilities.
    pub fn to_alsa_compress_caps(&self) -> AlsaCompressCaps {
        let mut compress_nodes: Vec<String> = self
            .all_compress_nodes
            .iter()
            .map(|n| n.path.to_string_lossy().into_owned())
            .collect();
        compress_nodes.sort();
        let mut sof_dsp_cards: Vec<String> = self
            .cards
            .iter()
            .map(|c| format!("card{}:{}", c.card_index, c.card_id))
            .collect();
        sof_dsp_cards.sort();
        AlsaCompressCaps {
            compress_nodes,
            sof_dsp_cards,
        }
    }
}

/// Parses a Linux /dev/snd/comprC{card}D{device} filename into (card_index, device_index).
pub fn parse_compress_node_name(name: &str) -> Option<(u32, u32)> {
    let rest = name.strip_prefix("comprC")?;
    let (card_part, dev_part) = rest.split_once('D')?;
    if card_part.is_empty() || dev_part.is_empty() {
        return None;
    }
    let card = card_part.parse::<u32>().ok()?;
    let device = dev_part.parse::<u32>().ok()?;
    Some((card, device))
}

/// Classifies ALSA kcontrol names into SOF DSP volume, EQ, mute, or pipeline controls.
pub fn classify_sof_kcontrols<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Vec<SofHardwareControlHint> {
    let mut hints = Vec::new();
    for raw in names {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let kind = if lower.contains("eq")
            || lower.contains("iir")
            || lower.contains("fir")
            || lower.contains("tdfb")
            || lower.contains("drc")
        {
            Some(SofControlKind::Equalizer)
        } else if lower.contains("switch") || lower.contains("mute") {
            Some(SofControlKind::Mute)
        } else if lower.contains("pga")
            || lower.contains("gain")
            || lower.contains("volume")
            || lower.contains("master playback")
        {
            Some(SofControlKind::Volume)
        } else if lower.contains("sof")
            || lower.contains("dsp")
            || lower.contains("kpb")
            || lower.contains("src")
        {
            Some(SofControlKind::DspPipeline)
        } else {
            None
        };
        if let Some(kind) = kind {
            hints.push(SofHardwareControlHint {
                name: trimmed.to_owned(),
                kind,
            });
        }
    }
    hints.sort_by(|a, b| a.name.cmp(&b.name));
    hints.dedup();
    hints
}

pub(crate) fn classify_sof_vendor(card_id: &str, driver: Option<&str>) -> Option<SofDspVendor> {
    let id_lower = card_id.to_ascii_lowercase();
    let drv_lower = driver.unwrap_or("").to_ascii_lowercase();
    if id_lower.contains("sof") || drv_lower.contains("snd-sof") || drv_lower.contains("sof") {
        Some(SofDspVendor::IntelSof)
    } else if id_lower.contains("acp") || drv_lower.contains("acp") {
        Some(SofDspVendor::AmdAcp)
    } else if id_lower.contains("q6") || id_lower.contains("qcom") || drv_lower.contains("q6dsp") {
        Some(SofDspVendor::QualcommAsoc)
    } else if id_lower.contains("dsp") || drv_lower.contains("asoc") {
        Some(SofDspVendor::GenericAsocDsp)
    } else {
        None
    }
}

/// Discovers Linux /dev/snd/compr* nodes and Intel SOF / ASoC DSP cards from standard paths.
pub fn discover_sof_dsp_topology() -> SofDspTopology {
    #[cfg(target_os = "linux")]
    {
        discover_sof_dsp_topology_in(
            Path::new("/dev/snd"),
            Path::new("/sys/class/sound"),
            Some(Path::new("/proc/asound")),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        SofDspTopology::default()
    }
}

/// Discovers SOF DSP and compress offload topology from custom roots (for deterministic tests).
pub fn discover_sof_dsp_topology_in(
    dev_snd: &Path,
    sys_sound: &Path,
    proc_asound: Option<&Path>,
) -> SofDspTopology {
    let mut nodes_by_card: BTreeMap<u32, Vec<SofCompressNode>> = BTreeMap::new();
    let mut all_compress_nodes = Vec::new();

    if let Ok(entries) = std::fs::read_dir(dev_snd) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if let Some((card_index, device_index)) = parse_compress_node_name(name_str) {
                let node = SofCompressNode {
                    card_index,
                    device_index,
                    path: entry.path(),
                    direction_hint: Some(CompressDirection::Playback),
                };
                nodes_by_card.entry(card_index).or_default().push(node.clone());
                all_compress_nodes.push(node);
            }
        }
    }
    all_compress_nodes.sort_by_key(|n| (n.card_index, n.device_index));
    for list in nodes_by_card.values_mut() {
        list.sort_by_key(|n| n.device_index);
    }

    let mut cards = Vec::new();
    if let Ok(entries) = std::fs::read_dir(sys_sound) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(card_name) = name.to_str() else {
                continue;
            };
            let Some(index_str) = card_name.strip_prefix("card") else {
                continue;
            };
            if index_str.is_empty() || !index_str.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(card_index) = index_str.parse::<u32>() else {
                continue;
            };
            let card_dir = entry.path();
            let card_id = std::fs::read_to_string(card_dir.join("id"))
                .map(|s| s.trim().to_owned())
                .unwrap_or_default();
            let driver_name = read_card_driver_name(&card_dir);
            let compress_nodes = nodes_by_card.remove(&card_index).unwrap_or_default();

            let vendor = classify_sof_vendor(&card_id, driver_name.as_deref()).or_else(|| {
                if !compress_nodes.is_empty() {
                    Some(SofDspVendor::GenericAsocDsp)
                } else {
                    None
                }
            });
            let Some(vendor) = vendor else {
                continue;
            };

            let hardware_kcontrols = read_card_kcontrol_hints(proc_asound, card_index);
            cards.push(SofDspCardInfo {
                card_index,
                card_id,
                driver_name,
                vendor,
                compress_nodes,
                hardware_kcontrols,
            });
        }
    }

    // Include any compress nodes whose card did not have a matching sysfs entry.
    for (card_index, compress_nodes) in nodes_by_card {
        cards.push(SofDspCardInfo {
            card_index,
            card_id: format!("compress-card{card_index}"),
            driver_name: None,
            vendor: SofDspVendor::GenericAsocDsp,
            compress_nodes,
            hardware_kcontrols: read_card_kcontrol_hints(proc_asound, card_index),
        });
    }

    cards.sort_by_key(|c| c.card_index);
    SofDspTopology {
        cards,
        all_compress_nodes,
    }
}

fn read_card_driver_name(card_dir: &Path) -> Option<String> {
    if let Ok(driver_file) = std::fs::read_to_string(card_dir.join("driver")) {
        let trimmed = driver_file.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let Ok(target) = std::fs::read_link(card_dir.join("device").join("driver"))
        && let Some(name) = target.file_name().and_then(|n| n.to_str())
    {
        return Some(name.to_owned());
    }
    None
}

fn read_card_kcontrol_hints(
    proc_asound: Option<&Path>,
    card_index: u32,
) -> Vec<SofHardwareControlHint> {
    let Some(proc_root) = proc_asound else {
        return Vec::new();
    };
    let mut raw_names = Vec::new();
    let card_proc = proc_root.join(format!("card{card_index}"));
    for candidate in ["kcontrols", "controls", "sof_controls"] {
        if let Ok(text) = std::fs::read_to_string(card_proc.join(candidate)) {
            for line in text.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    raw_names.push(trimmed.to_owned());
                }
            }
        }
    }
    let refs: Vec<&str> = raw_names.iter().map(String::as_str).collect();
    classify_sof_kcontrols(refs)
}

/// Abstract ALSA compress offload transport backend (real Linux UAPI or deterministic mock).
pub trait CompressBackend: Send {
    fn protocol_version(&self) -> Result<u32, CompressError>;
    fn get_caps(&self) -> Result<CompressCaps, CompressError>;
    fn get_codec_caps(&self, codec: CompressCodec) -> Result<CompressCodecCaps, CompressError>;
    fn set_params(&mut self, params: CompressParams) -> Result<(), CompressError>;
    fn get_params(&self) -> Result<CompressParams, CompressError>;
    fn set_metadata(&mut self, metadata: CompressGaplessMetadata) -> Result<(), CompressError>;
    fn get_metadata(&self) -> Result<CompressGaplessMetadata, CompressError>;
    fn avail(&self) -> Result<CompressAvail, CompressError>;
    fn tstamp(&self) -> Result<CompressTimestamp, CompressError>;
    fn write_nonblocking(&mut self, data: &[u8]) -> Result<usize, CompressError>;
    fn poll_writable(&mut self, timeout_ms: i32) -> Result<NativePollOutcome, CompressError>;
    fn start(&mut self) -> Result<(), CompressError>;
    fn stop(&mut self) -> Result<(), CompressError>;
    fn pause(&mut self) -> Result<(), CompressError>;
    fn resume(&mut self) -> Result<(), CompressError>;
    fn drain(&mut self) -> Result<(), CompressError>;
    fn next_track(&mut self) -> Result<(), CompressError>;
    fn partial_drain(&mut self) -> Result<(), CompressError>;
}

/// Native Linux /dev/snd/comprC*D* backend backed by isolated linux_uapi ioctl/poll calls.
pub struct NativeLinuxCompressBackend {
    device: linux_uapi::LinuxCompressDevice,
    last_params: Option<CompressParams>,
    last_metadata: CompressGaplessMetadata,
}

impl NativeLinuxCompressBackend {
    pub fn open_card_device(card: u32, device: u32) -> Result<Self, CompressError> {
        let path = PathBuf::from(format!("/dev/snd/comprC{card}D{device}"));
        Self::open_path(&path)
    }

    pub fn open_path(path: &Path) -> Result<Self, CompressError> {
        let device = linux_uapi::LinuxCompressDevice::open_path(path).map_err(|err| match err.kind()
        {
            io::ErrorKind::NotFound => CompressError::DeviceNotFound {
                path: path.to_path_buf(),
            },
            io::ErrorKind::PermissionDenied => CompressError::PermissionDenied {
                path: path.to_path_buf(),
            },
            _ => CompressError::from_io("open", err),
        })?;
        Ok(Self {
            device,
            last_params: None,
            last_metadata: CompressGaplessMetadata::default(),
        })
    }

    pub fn path(&self) -> &Path {
        self.device.path()
    }
}

impl CompressBackend for NativeLinuxCompressBackend {
    fn protocol_version(&self) -> Result<u32, CompressError> {
        self.device
            .get_version()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_IOCTL_VERSION", e))
    }

    fn get_caps(&self) -> Result<CompressCaps, CompressError> {
        let protocol_version = self.protocol_version().unwrap_or(SNDRV_COMPRESS_VERSION);
        let raw = self
            .device
            .get_caps()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_GET_CAPS", e))?;
        let count = ({ raw.num_codecs } as usize).min(MAX_NUM_CODECS);
        let codecs_raw = { raw.codecs };
        let mut supported_codecs = Vec::new();
        for &codec_id in codecs_raw.iter().take(count) {
            if let Some(codec) = CompressCodec::from_uapi_id(codec_id)
                && !supported_codecs.contains(&codec)
            {
                supported_codecs.push(codec);
            }
        }
        Ok(CompressCaps {
            protocol_version,
            direction: CompressDirection::from_uapi(raw.direction),
            min_fragment_size: { raw.min_fragment_size },
            max_fragment_size: { raw.max_fragment_size },
            min_fragments: { raw.min_fragments },
            max_fragments: { raw.max_fragments },
            supported_codecs,
        })
    }

    fn get_codec_caps(&self, codec: CompressCodec) -> Result<CompressCodecCaps, CompressError> {
        let raw = self
            .device
            .get_codec_caps(codec.to_uapi_id())
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_GET_CODEC_CAPS", e))?;
        let num_desc = ({ raw.num_descriptors } as usize).min(MAX_NUM_CODEC_DESCRIPTORS);
        if num_desc == 0 {
            return Err(CompressError::UnsupportedCodec(codec));
        }
        let desc = raw.descriptor[0];
        let num_sr = ({ desc.num_sample_rates } as usize).min(MAX_NUM_SAMPLE_RATES);
        let num_br = ({ desc.num_bitrates } as usize).min(MAX_NUM_BITRATES);
        let sr_arr = { desc.sample_rates };
        let br_arr = { desc.bit_rate };
        Ok(CompressCodecCaps {
            codec,
            max_channels: { desc.max_ch },
            sample_rates: sr_arr[..num_sr].to_vec(),
            bit_rates: br_arr[..num_br].to_vec(),
            min_buffer_bytes: { desc.min_buffer },
            profiles: { desc.profiles },
            modes: { desc.modes },
            formats: { desc.formats },
        })
    }

    fn set_params(&mut self, params: CompressParams) -> Result<(), CompressError> {
        let uapi = linux_uapi::SndComprParams {
            buffer: linux_uapi::SndCompressedBuffer {
                fragment_size: params.fragment_size,
                fragments: params.fragments,
            },
            codec: linux_uapi::SndCodec {
                id: params.codec.to_uapi_id(),
                ch_in: params.channels,
                ch_out: params.channels,
                sample_rate: params.sample_rate,
                bit_rate: params.bit_rate,
                rate_control: 0,
                profile: params.profile,
                level: 0,
                ch_mode: 0,
                format: params.format,
                align: params.align,
                options: linux_uapi::SndCodecOptions::default(),
                pcm_format: 0,
                reserved: [0; 2],
            },
            no_wake_mode: u8::from(params.no_wake_mode),
        };
        self.device
            .set_params(&uapi)
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_SET_PARAMS", e))?;
        self.last_params = Some(params);
        Ok(())
    }

    fn get_params(&self) -> Result<CompressParams, CompressError> {
        let codec = self
            .device
            .get_params()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_GET_PARAMS", e))?;
        let codec_enum = CompressCodec::from_uapi_id(codec.id)
            .ok_or(CompressError::InvalidParameter("unknown codec id"))?;
        let base = self.last_params.unwrap_or_else(|| {
            CompressParams::new(codec_enum, codec.ch_in, codec.sample_rate, codec.bit_rate)
        });
        Ok(CompressParams {
            codec: codec_enum,
            channels: { codec.ch_in },
            sample_rate: { codec.sample_rate },
            bit_rate: { codec.bit_rate },
            profile: { codec.profile },
            format: { codec.format },
            align: { codec.align },
            ..base
        })
    }

    fn set_metadata(&mut self, metadata: CompressGaplessMetadata) -> Result<(), CompressError> {
        let delay = linux_uapi::SndComprMetadata {
            key: SNDRV_COMPRESS_ENCODER_DELAY,
            value: [metadata.encoder_delay, 0, 0, 0, 0, 0, 0, 0],
        };
        self.device
            .set_metadata(&delay)
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_SET_METADATA(delay)", e))?;
        let padding = linux_uapi::SndComprMetadata {
            key: SNDRV_COMPRESS_ENCODER_PADDING,
            value: [metadata.encoder_padding, 0, 0, 0, 0, 0, 0, 0],
        };
        self.device
            .set_metadata(&padding)
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_SET_METADATA(padding)", e))?;
        self.last_metadata = metadata;
        Ok(())
    }

    fn get_metadata(&self) -> Result<CompressGaplessMetadata, CompressError> {
        let delay = self
            .device
            .get_metadata(SNDRV_COMPRESS_ENCODER_DELAY)
            .map(|m| { m.value }[0])
            .unwrap_or(self.last_metadata.encoder_delay);
        let padding = self
            .device
            .get_metadata(SNDRV_COMPRESS_ENCODER_PADDING)
            .map(|m| { m.value }[0])
            .unwrap_or(self.last_metadata.encoder_padding);
        Ok(CompressGaplessMetadata {
            encoder_delay: delay,
            encoder_padding: padding,
        })
    }

    fn avail(&self) -> Result<CompressAvail, CompressError> {
        let raw = self
            .device
            .avail()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_AVAIL", e))?;
        let ts = { raw.tstamp };
        Ok(CompressAvail {
            avail_bytes: { raw.avail },
            timestamp: CompressTimestamp {
                byte_offset: { ts.byte_offset },
                copied_total: { ts.copied_total },
                pcm_frames: { ts.pcm_frames },
                pcm_io_frames: { ts.pcm_io_frames },
                sampling_rate: { ts.sampling_rate },
            },
        })
    }

    fn tstamp(&self) -> Result<CompressTimestamp, CompressError> {
        let ts = self
            .device
            .tstamp()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_TSTAMP", e))?;
        Ok(CompressTimestamp {
            byte_offset: { ts.byte_offset },
            copied_total: { ts.copied_total },
            pcm_frames: { ts.pcm_frames },
            pcm_io_frames: { ts.pcm_io_frames },
            sampling_rate: { ts.sampling_rate },
        })
    }

    fn write_nonblocking(&mut self, data: &[u8]) -> Result<usize, CompressError> {
        self.device
            .write_nonblocking(data)
            .map_err(|e| CompressError::from_io("write", e))
    }

    fn poll_writable(&mut self, timeout_ms: i32) -> Result<NativePollOutcome, CompressError> {
        self.device
            .poll_writable(timeout_ms)
            .map_err(|e| CompressError::from_io("poll", e))
    }

    fn start(&mut self) -> Result<(), CompressError> {
        self.device
            .start()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_START", e))
    }

    fn stop(&mut self) -> Result<(), CompressError> {
        self.device
            .stop()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_STOP", e))
    }

    fn pause(&mut self) -> Result<(), CompressError> {
        self.device
            .pause()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_PAUSE", e))
    }

    fn resume(&mut self) -> Result<(), CompressError> {
        self.device
            .resume()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_RESUME", e))
    }

    fn drain(&mut self) -> Result<(), CompressError> {
        self.device
            .drain()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_DRAIN", e))
    }

    fn next_track(&mut self) -> Result<(), CompressError> {
        self.device
            .next_track()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_NEXT_TRACK", e))
    }

    fn partial_drain(&mut self) -> Result<(), CompressError> {
        self.device
            .partial_drain()
            .map_err(|e| CompressError::from_io("SNDRV_COMPRESS_PARTIAL_DRAIN", e))
    }
}

/// Recorded operation log entry emitted by MockCompressBackend for deterministic tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MockCompressOp {
    GetCaps,
    GetCodecCaps(CompressCodec),
    SetParams(CompressCodec, u32, u32),
    SetMetadata(CompressGaplessMetadata),
    Write(usize),
    PollWritable,
    Start,
    Pause,
    Resume,
    NextTrack,
    PartialDrain,
    Drain,
    Stop,
}

/// Deterministic in-memory ALSA compress offload DSP simulator for offline CI and unit tests.
#[derive(Clone, Debug)]
pub struct MockCompressBackend {
    pub caps: CompressCaps,
    pub active_params: Option<CompressParams>,
    pub metadata: CompressGaplessMetadata,
    pub ring_capacity: u64,
    pub buffered_bytes: u64,
    pub copied_total: u64,
    pub pcm_frames: u64,
    pub pcm_io_frames: u64,
    pub running: bool,
    pub paused: bool,
    pub next_track_armed: bool,
    pub gapless_transitions: u64,
    pub xrun_count: u64,
    pub fail_open_caps: Option<CompressError>,
    pub fail_next_write: Option<CompressError>,
    pub disconnect_on_next_op: bool,
    pub recorded_ops: Vec<MockCompressOp>,
}

impl Default for MockCompressBackend {
    fn default() -> Self {
        Self::new(CompressCaps::default())
    }
}

impl MockCompressBackend {
    pub fn new(caps: CompressCaps) -> Self {
        Self {
            caps,
            active_params: None,
            metadata: CompressGaplessMetadata::default(),
            ring_capacity: (DEFAULT_COMPRESS_FRAGMENT_SIZE as u64)
                * (DEFAULT_COMPRESS_FRAGMENTS as u64),
            buffered_bytes: 0,
            copied_total: 0,
            pcm_frames: 0,
            pcm_io_frames: 0,
            running: false,
            paused: false,
            next_track_armed: false,
            gapless_transitions: 0,
            xrun_count: 0,
            fail_open_caps: None,
            fail_next_write: None,
            disconnect_on_next_op: false,
            recorded_ops: Vec::new(),
        }
    }

    /// Simulates the hardware DSP consuming compressed bytes and advancing decoded PCM frames.
    pub fn simulate_dsp_consume(&mut self, bytes: u64, decoded_frames: u64) {
        let consumed = bytes.min(self.buffered_bytes);
        self.buffered_bytes -= consumed;
        self.pcm_frames = self.pcm_frames.saturating_add(decoded_frames);
        self.pcm_io_frames = self.pcm_io_frames.saturating_add(decoded_frames);
    }

    fn check_disconnect(&mut self) -> Result<(), CompressError> {
        if self.disconnect_on_next_op {
            self.disconnect_on_next_op = false;
            return Err(CompressError::DeviceDisconnected);
        }
        Ok(())
    }

    fn current_timestamp(&self) -> CompressTimestamp {
        let rate = self.active_params.map(|p| p.sample_rate).unwrap_or(48_000);
        let byte_offset = if self.ring_capacity > 0 {
            (self.copied_total % self.ring_capacity) as u32
        } else {
            0
        };
        CompressTimestamp {
            byte_offset,
            copied_total: self.copied_total,
            pcm_frames: self.pcm_frames,
            pcm_io_frames: self.pcm_io_frames,
            sampling_rate: rate,
        }
    }
}

impl CompressBackend for MockCompressBackend {
    fn protocol_version(&self) -> Result<u32, CompressError> {
        Ok(self.caps.protocol_version)
    }

    fn get_caps(&self) -> Result<CompressCaps, CompressError> {
        if let Some(err) = &self.fail_open_caps {
            return Err(err.clone());
        }
        Ok(self.caps.clone())
    }

    fn get_codec_caps(&self, codec: CompressCodec) -> Result<CompressCodecCaps, CompressError> {
        if !self.caps.supports_codec(codec) {
            return Err(CompressError::UnsupportedCodec(codec));
        }
        Ok(CompressCodecCaps::default_for(codec))
    }

    fn set_params(&mut self, params: CompressParams) -> Result<(), CompressError> {
        self.check_disconnect()?;
        if !self.caps.supports_codec(params.codec) {
            return Err(CompressError::UnsupportedCodec(params.codec));
        }
        self.active_params = Some(params);
        self.ring_capacity = params.ring_capacity_bytes().max(1);
        self.recorded_ops.push(MockCompressOp::SetParams(
            params.codec,
            params.fragment_size,
            params.fragments,
        ));
        Ok(())
    }

    fn get_params(&self) -> Result<CompressParams, CompressError> {
        self.active_params
            .ok_or(CompressError::InvalidState {
                state: CompressStreamState::Open,
                operation: "get_params",
            })
    }

    fn set_metadata(&mut self, metadata: CompressGaplessMetadata) -> Result<(), CompressError> {
        self.check_disconnect()?;
        self.metadata = metadata;
        self.recorded_ops.push(MockCompressOp::SetMetadata(metadata));
        Ok(())
    }

    fn get_metadata(&self) -> Result<CompressGaplessMetadata, CompressError> {
        Ok(self.metadata)
    }

    fn avail(&self) -> Result<CompressAvail, CompressError> {
        Ok(CompressAvail {
            avail_bytes: self.ring_capacity.saturating_sub(self.buffered_bytes),
            timestamp: self.current_timestamp(),
        })
    }

    fn tstamp(&self) -> Result<CompressTimestamp, CompressError> {
        Ok(self.current_timestamp())
    }

    fn write_nonblocking(&mut self, data: &[u8]) -> Result<usize, CompressError> {
        self.check_disconnect()?;
        if let Some(err) = self.fail_next_write.take() {
            return Err(err);
        }
        let free = self.ring_capacity.saturating_sub(self.buffered_bytes) as usize;
        if free == 0 {
            return Err(CompressError::WouldBlock);
        }
        let written = data.len().min(free);
        self.buffered_bytes = self.buffered_bytes.saturating_add(written as u64);
        self.copied_total = self.copied_total.saturating_add(written as u64);
        self.recorded_ops.push(MockCompressOp::Write(written));
        Ok(written)
    }

    fn poll_writable(&mut self, _timeout_ms: i32) -> Result<NativePollOutcome, CompressError> {
        self.recorded_ops.push(MockCompressOp::PollWritable);
        if self.disconnect_on_next_op {
            self.disconnect_on_next_op = false;
            return Ok(NativePollOutcome::HungUp);
        }
        if self.buffered_bytes < self.ring_capacity {
            Ok(NativePollOutcome::Writable)
        } else {
            Ok(NativePollOutcome::Timeout)
        }
    }

    fn start(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        self.running = true;
        self.paused = false;
        self.recorded_ops.push(MockCompressOp::Start);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), CompressError> {
        self.running = false;
        self.paused = false;
        self.buffered_bytes = 0;
        self.next_track_armed = false;
        self.recorded_ops.push(MockCompressOp::Stop);
        Ok(())
    }

    fn pause(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        self.paused = true;
        self.recorded_ops.push(MockCompressOp::Pause);
        Ok(())
    }

    fn resume(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        self.paused = false;
        self.recorded_ops.push(MockCompressOp::Resume);
        Ok(())
    }

    fn drain(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        let pending = self.buffered_bytes;
        self.simulate_dsp_consume(pending, pending / 4);
        self.running = false;
        self.paused = false;
        self.recorded_ops.push(MockCompressOp::Drain);
        Ok(())
    }

    fn next_track(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        self.next_track_armed = true;
        self.recorded_ops.push(MockCompressOp::NextTrack);
        Ok(())
    }

    fn partial_drain(&mut self) -> Result<(), CompressError> {
        self.check_disconnect()?;
        if !self.next_track_armed {
            return Err(CompressError::InvalidState {
                state: CompressStreamState::Running,
                operation: "partial_drain without next_track",
            });
        }
        // DSP finishes previous track samples seamlessly without stopping DAC DMA (zero xruns).
        let pending = self.buffered_bytes;
        self.simulate_dsp_consume(pending, pending / 4);
        self.next_track_armed = false;
        self.gapless_transitions += 1;
        self.recorded_ops.push(MockCompressOp::PartialDrain);
        Ok(())
    }
}

/// Summary returned when attempting to open or configure a compress offload session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompressWriteReport {
    pub bytes_written: usize,
    pub waited_on_poll: bool,
    pub fell_back_to_pcm: bool,
}

/// Safe ALSA Compress Offload session with validated state machine, gapless track handoff,
/// transparent global acceleration toggle integration, and automatic PCM fallback signaling.
pub struct CompressOffloadSession<B: CompressBackend> {
    backend: Option<B>,
    caps: Option<CompressCaps>,
    params: Option<CompressParams>,
    state: CompressStreamState,
    controller: Option<AudioAccelController>,
    telemetry: Arc<AudioAccelTelemetry>,
    fallback_history: Vec<AudioFallbackReason>,
    total_bytes_written: u64,
    gapless_tracks_switched: u64,
    next_track_queued: bool,
}

impl<B: CompressBackend> CompressOffloadSession<B> {
    /// Opens a compress offload session, transparently honoring global acceleration toggles.
    /// When hardware offload is disabled or probing fails, enters FallbackPcm cleanly.
    pub fn open(backend: B, controller: Option<AudioAccelController>) -> Self {
        let telemetry = controller
            .as_ref()
            .map(AudioAccelController::telemetry)
            .unwrap_or_else(|| Arc::new(AudioAccelTelemetry::new()));
        let mut fallback_history = Vec::new();

        let offload_allowed = if let Some(ctrl) = &controller {
            let cfg = ctrl.config();
            cfg.enabled && cfg.features.hardware_offload
        } else {
            sound_acceleration() && hardware_dsp_offload()
        };

        if !offload_allowed {
            record_fallback(
                AudioFallbackReason::HardwareOffloadUnavailable,
                controller.as_ref(),
                &telemetry,
                &mut fallback_history,
            );
            return Self {
                backend: None,
                caps: None,
                params: None,
                state: CompressStreamState::FallbackPcm,
                controller,
                telemetry,
                fallback_history,
                total_bytes_written: 0,
                gapless_tracks_switched: 0,
                next_track_queued: false,
            };
        }

        match backend.get_caps() {
            Ok(caps) => Self {
                backend: Some(backend),
                caps: Some(caps),
                params: None,
                state: CompressStreamState::Open,
                controller,
                telemetry,
                fallback_history,
                total_bytes_written: 0,
                gapless_tracks_switched: 0,
                next_track_queued: false,
            },
            Err(err) => {
                record_fallback(
                    err.fallback_reason(),
                    controller.as_ref(),
                    &telemetry,
                    &mut fallback_history,
                );
                Self {
                    backend: None,
                    caps: None,
                    params: None,
                    state: CompressStreamState::FallbackPcm,
                    controller,
                    telemetry,
                    fallback_history,
                    total_bytes_written: 0,
                    gapless_tracks_switched: 0,
                    next_track_queued: false,
                }
            }
        }
    }

    /// Creates a FallbackPcm session when no /dev/snd/compr* hardware node exists on the host.
    pub fn fallback_pcm(
        reason: AudioFallbackReason,
        controller: Option<AudioAccelController>,
    ) -> Self {
        let telemetry = controller
            .as_ref()
            .map(AudioAccelController::telemetry)
            .unwrap_or_else(|| Arc::new(AudioAccelTelemetry::new()));
        let mut fallback_history = Vec::new();
        record_fallback(reason, controller.as_ref(), &telemetry, &mut fallback_history);
        Self {
            backend: None,
            caps: None,
            params: None,
            state: CompressStreamState::FallbackPcm,
            controller,
            telemetry,
            fallback_history,
            total_bytes_written: 0,
            gapless_tracks_switched: 0,
            next_track_queued: false,
        }
    }

    pub const fn state(&self) -> CompressStreamState {
        self.state
    }

    pub const fn is_fallback_pcm(&self) -> bool {
        self.state.is_fallback_pcm()
    }

    pub fn caps(&self) -> Option<&CompressCaps> {
        self.caps.as_ref()
    }

    pub const fn params(&self) -> Option<CompressParams> {
        self.params
    }

    pub fn fallback_history(&self) -> &[AudioFallbackReason] {
        &self.fallback_history
    }

    pub fn last_fallback_reason(&self) -> Option<AudioFallbackReason> {
        self.fallback_history.last().copied()
    }

    pub const fn total_bytes_written(&self) -> u64 {
        self.total_bytes_written
    }

    pub const fn gapless_tracks_switched(&self) -> u64 {
        self.gapless_tracks_switched
    }

    pub fn telemetry(&self) -> Arc<AudioAccelTelemetry> {
        Arc::clone(&self.telemetry)
    }

    pub fn backend(&self) -> Option<&B> {
        self.backend.as_ref()
    }

    pub fn backend_mut(&mut self) -> Option<&mut B> {
        self.backend.as_mut()
    }

    /// Negotiates and configures stream/codec parameters, clamping ring geometry to DSP caps.
    /// Automatically transitions to FallbackPcm if the DSP does not support the requested codec.
    pub fn configure(&mut self, requested: CompressParams) -> Result<CompressParams, CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(requested);
        }
        if !matches!(
            self.state,
            CompressStreamState::Open | CompressStreamState::Configured | CompressStreamState::Stopped
        ) {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "configure",
            });
        }
        if requested.channels == 0 || requested.sample_rate == 0 {
            return Err(CompressError::InvalidParameter(
                "channels and sample_rate must be non-zero",
            ));
        }

        let Some(caps) = &self.caps else {
            self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
            return Ok(requested);
        };

        if !caps.supports_codec(requested.codec) {
            self.enter_fallback(AudioFallbackReason::UnsupportedHardwareFormat);
            return Ok(requested);
        }

        let (clamped_frag_size, clamped_frags) =
            caps.clamp_buffer(requested.fragment_size, requested.fragments);
        let negotiated = CompressParams {
            fragment_size: clamped_frag_size,
            fragments: clamped_frags,
            ..requested
        };

        let Some(backend) = self.backend.as_mut() else {
            self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
            return Ok(requested);
        };

        match backend.set_params(negotiated) {
            Ok(()) => {
                self.params = Some(negotiated);
                self.state = CompressStreamState::Configured;
                Ok(negotiated)
            }
            Err(err) => {
                self.enter_fallback(err.fallback_reason());
                Ok(requested)
            }
        }
    }

    /// Sets gapless encoder delay and padding metadata on the DSP before playback or next_track.
    pub fn set_gapless_metadata(
        &mut self,
        metadata: CompressGaplessMetadata,
    ) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        let Some(backend) = self.backend.as_mut() else {
            return Err(CompressError::HardwareOffloadDisabled);
        };
        backend.set_metadata(metadata)
    }

    /// Writes compressed bitstream bytes using O_NONBLOCK with poll() pacing when the ring is full.
    pub fn write_chunk(
        &mut self,
        data: &[u8],
        poll_timeout_ms: i32,
    ) -> Result<CompressWriteReport, CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(CompressWriteReport {
                bytes_written: 0,
                waited_on_poll: false,
                fell_back_to_pcm: true,
            });
        }
        if !matches!(
            self.state,
            CompressStreamState::Configured
                | CompressStreamState::Prepared
                | CompressStreamState::Running
                | CompressStreamState::Paused
        ) {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "write_chunk",
            });
        }
        if data.is_empty() {
            return Ok(CompressWriteReport {
                bytes_written: 0,
                waited_on_poll: false,
                fell_back_to_pcm: false,
            });
        }

        let start = Instant::now();
        let mut waited = false;

        let write_result = {
            let Some(backend) = self.backend.as_mut() else {
                self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
                return Ok(CompressWriteReport {
                    bytes_written: 0,
                    waited_on_poll: false,
                    fell_back_to_pcm: true,
                });
            };
            match backend.write_nonblocking(data) {
                Ok(n) => Ok(n),
                Err(CompressError::WouldBlock) => {
                    waited = true;
                    match backend.poll_writable(poll_timeout_ms)? {
                        NativePollOutcome::Writable => backend.write_nonblocking(data),
                        NativePollOutcome::Timeout => Ok(0),
                        NativePollOutcome::HungUp | NativePollOutcome::Error => {
                            Err(CompressError::DeviceDisconnected)
                        }
                    }
                }
                Err(other) => Err(other),
            }
        };

        match write_result {
            Ok(bytes_written) => {
                self.total_bytes_written =
                    self.total_bytes_written.saturating_add(bytes_written as u64);
                if self.state == CompressStreamState::Configured && bytes_written > 0 {
                    self.state = CompressStreamState::Prepared;
                }
                let elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
                let approx_frames = (bytes_written / 4).min(u32::MAX as usize) as u32;
                self.telemetry.record_block(approx_frames, elapsed_us);
                Ok(CompressWriteReport {
                    bytes_written,
                    waited_on_poll: waited,
                    fell_back_to_pcm: false,
                })
            }
            Err(CompressError::DeviceDisconnected) => {
                self.enter_fallback(AudioFallbackReason::EndpointDisconnected);
                Ok(CompressWriteReport {
                    bytes_written: 0,
                    waited_on_poll: waited,
                    fell_back_to_pcm: true,
                })
            }
            Err(CompressError::BrokenPipe) => {
                self.telemetry.record_xrun();
                Err(CompressError::BrokenPipe)
            }
            Err(err) => Err(err),
        }
    }

    /// Starts hardware DSP playback via SNDRV_COMPRESS_START.
    pub fn start(&mut self) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        if !matches!(
            self.state,
            CompressStreamState::Configured | CompressStreamState::Prepared
        ) {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "start",
            });
        }
        let Some(backend) = self.backend.as_mut() else {
            self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
            return Ok(());
        };
        backend.start()?;
        self.state = CompressStreamState::Running;
        self.telemetry.set_offload_active(true);
        if let Some(ctrl) = &self.controller {
            let _ = ctrl.refresh_stats();
        }
        Ok(())
    }

    /// Pauses a running DSP compress stream via SNDRV_COMPRESS_PAUSE.
    pub fn pause(&mut self) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        if self.state != CompressStreamState::Running {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "pause",
            });
        }
        if let Some(backend) = self.backend.as_mut() {
            backend.pause()?;
        }
        self.state = CompressStreamState::Paused;
        Ok(())
    }

    /// Resumes a paused DSP compress stream via SNDRV_COMPRESS_RESUME.
    pub fn resume(&mut self) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        if self.state != CompressStreamState::Paused {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "resume",
            });
        }
        if let Some(backend) = self.backend.as_mut() {
            backend.resume()?;
        }
        self.state = CompressStreamState::Running;
        Ok(())
    }

    /// Signals a gapless track boundary via NEXT_TRACK, optional next codec params, and PARTIAL_DRAIN.
    pub fn transition_gapless_track(
        &mut self,
        next_params: CompressParams,
        next_metadata: CompressGaplessMetadata,
    ) -> Result<CompressParams, CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(next_params);
        }
        if self.state != CompressStreamState::Running {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "transition_gapless_track",
            });
        }
        let Some(caps) = &self.caps else {
            self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
            return Ok(next_params);
        };
        if !caps.supports_codec(next_params.codec) {
            self.enter_fallback(AudioFallbackReason::UnsupportedHardwareFormat);
            return Ok(next_params);
        }
        let (fs, frags) = caps.clamp_buffer(next_params.fragment_size, next_params.fragments);
        let negotiated = CompressParams {
            fragment_size: fs,
            fragments: frags,
            ..next_params
        };
        let Some(backend) = self.backend.as_mut() else {
            self.enter_fallback(AudioFallbackReason::HardwareOffloadUnavailable);
            return Ok(next_params);
        };

        // Linux ALSA compress gapless sequence: NEXT_TRACK -> SET_METADATA -> SET_PARAMS -> PARTIAL_DRAIN.
        backend.next_track()?;
        self.next_track_queued = true;
        backend.set_metadata(next_metadata)?;
        backend.set_params(negotiated)?;
        self.state = CompressStreamState::PartialDraining;
        backend.partial_drain()?;

        self.params = Some(negotiated);
        self.next_track_queued = false;
        self.gapless_tracks_switched += 1;
        self.state = CompressStreamState::Running;
        Ok(negotiated)
    }

    /// Plays all queued compressed samples to completion via SNDRV_COMPRESS_DRAIN and stops cleanly.
    pub fn drain(&mut self) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        if !matches!(
            self.state,
            CompressStreamState::Running | CompressStreamState::Paused
        ) {
            return Err(CompressError::InvalidState {
                state: self.state,
                operation: "drain",
            });
        }
        self.state = CompressStreamState::Draining;
        if let Some(backend) = self.backend.as_mut() {
            backend.drain()?;
        }
        self.state = CompressStreamState::Stopped;
        self.telemetry.set_offload_active(false);
        if let Some(ctrl) = &self.controller {
            let _ = ctrl.refresh_stats();
        }
        Ok(())
    }

    /// Stops playback immediately, discarding buffered compressed frames in the DSP ring.
    pub fn stop(&mut self) -> Result<(), CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Ok(());
        }
        if matches!(self.state, CompressStreamState::Open | CompressStreamState::Stopped) {
            return Ok(());
        }
        if let Some(backend) = self.backend.as_mut() {
            backend.stop()?;
        }
        self.next_track_queued = false;
        self.state = CompressStreamState::Stopped;
        self.telemetry.set_offload_active(false);
        if let Some(ctrl) = &self.controller {
            let _ = ctrl.refresh_stats();
        }
        Ok(())
    }

    /// Queries free bytes and current hardware timestamp from SNDRV_COMPRESS_AVAIL.
    pub fn avail(&self) -> Result<CompressAvail, CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Err(CompressError::HardwareOffloadDisabled);
        }
        let Some(backend) = self.backend.as_ref() else {
            return Err(CompressError::HardwareOffloadDisabled);
        };
        backend.avail()
    }

    /// Queries hardware playback timestamp from SNDRV_COMPRESS_TSTAMP / TSTAMP64.
    pub fn timestamp(&self) -> Result<CompressTimestamp, CompressError> {
        if self.state == CompressStreamState::FallbackPcm {
            return Err(CompressError::HardwareOffloadDisabled);
        }
        let Some(backend) = self.backend.as_ref() else {
            return Err(CompressError::HardwareOffloadDisabled);
        };
        backend.tstamp()
    }

    fn enter_fallback(&mut self, reason: AudioFallbackReason) {
        if let Some(backend) = self.backend.as_mut()
            && self.state.is_hardware_active()
        {
            let _ = backend.stop();
        }
        self.backend = None;
        self.state = CompressStreamState::FallbackPcm;
        record_fallback(
            reason,
            self.controller.as_ref(),
            &self.telemetry,
            &mut self.fallback_history,
        );
    }
}

impl<B: CompressBackend> Drop for CompressOffloadSession<B> {
    fn drop(&mut self) {
        if self.state.is_hardware_active() {
            let _ = self.stop();
        } else {
            self.telemetry.set_offload_active(false);
        }
    }
}

impl CompressOffloadSession<NativeLinuxCompressBackend> {
    /// Opens the first available /dev/snd/comprC*D* device on Linux, or enters FallbackPcm cleanly.
    pub fn open_auto(controller: Option<AudioAccelController>) -> Self {
        let topology = discover_sof_dsp_topology();
        let Some(node) = topology.first_compress_node() else {
            return Self::fallback_pcm(AudioFallbackReason::HardwareOffloadUnavailable, controller);
        };
        match NativeLinuxCompressBackend::open_path(&node.path) {
            Ok(backend) => Self::open(backend, controller),
            Err(err) => Self::fallback_pcm(err.fallback_reason(), controller),
        }
    }
}

fn record_fallback(
    reason: AudioFallbackReason,
    controller: Option<&AudioAccelController>,
    telemetry: &AudioAccelTelemetry,
    history: &mut Vec<AudioFallbackReason>,
) {
    history.push(reason);
    if let Some(ctrl) = controller {
        let _ = ctrl.record_runtime_fallback(reason);
    } else {
        telemetry.record_fallback();
        telemetry.set_offload_active(false);
    }
}
