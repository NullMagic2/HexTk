//! Module: hex_toolkit.win32.wasapi
//! Purpose: Native Windows WASAPI shared, exclusive event-driven, and hardware
//! DSP offload audio playback plus ABI-checked COM descriptors and PCM helpers.
//! Created: 2026-12-25
//! Architecture: Safe outer module owns COM GUIDs, ABI structs, period math,
//! and format validation under deny(unsafe_code). All unsafe COM vtable and
//! dynamic DLL calls (ole32.dll, avrt.dll, kernel32.dll) live strictly inside
//! the Windows-only native_wasapi leaf submodule.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::audio::{AudioFormat, MAX_AUDIO_BYTES};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::fmt;
use std::mem::{align_of, offset_of, size_of};

/// Standard Windows PCM wave format tag from mmreg.h.
pub const WAVE_FORMAT_PCM: u16 = 1;

/// Shared-mode WASAPI stream (AUDCLNT_SHAREMODE_SHARED).
pub const AUDCLNT_SHAREMODE_SHARED: u32 = 0;

/// Exclusive-mode WASAPI stream (AUDCLNT_SHAREMODE_EXCLUSIVE).
pub const AUDCLNT_SHAREMODE_EXCLUSIVE: u32 = 1;

/// Event-driven buffer readiness callback flag (AUDCLNT_STREAMFLAGS_EVENTCALLBACK).
pub const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;

/// Request Windows audio engine automatic sample-rate and format conversion.
pub const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;

/// Request default-quality sample-rate conversion when AUTOCONVERTPCM is active.
pub const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;

/// Default stream options mask (AUDCLNT_STREAMOPTIONS_NONE).
pub const AUDCLNT_STREAMOPTIONS_NONE: u32 = 0x0;

/// Bypass system APO effects where supported (AUDCLNT_STREAMOPTIONS_RAW).
pub const AUDCLNT_STREAMOPTIONS_RAW: u32 = 0x1;

/// Match endpoint mix format when available (AUDCLNT_STREAMOPTIONS_MATCH_FORMAT).
pub const AUDCLNT_STREAMOPTIONS_MATCH_FORMAT: u32 = 0x2;

/// Request ambisonics stream rendering (AUDCLNT_STREAMOPTIONS_AMBISONICS).
pub const AUDCLNT_STREAMOPTIONS_AMBISONICS: u32 = 0x4;

/// WASAPI data-flow constant for audio rendering endpoints (eRender).
pub const E_RENDER: u32 = 0;

/// WASAPI role constant for console multimedia playback (eConsole).
pub const E_CONSOLE: u32 = 0;

/// Reference-time ticks (100-nanosecond units) per second.
pub const HNS_PER_SECOND: i64 = 10_000_000;

/// Reference-time ticks (100-nanosecond units) per millisecond.
pub const HNS_PER_MILLISECOND: i64 = 10_000;

/// Default shared-mode buffer duration in 100-nanosecond units (100 ms).
pub const DEFAULT_BUFFER_DURATION_HNS: i64 = 1_000_000;

/// Exclusive-mode low-latency target period in 100-nanosecond units (3 ms).
pub const WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS: i64 = 30_000;

/// MMCSS Pro Audio critical thread priority (AVRT_PRIORITY_CRITICAL).
pub const AVRT_PRIORITY_CRITICAL: i32 = 2;

/// HRESULT returned when the audio endpoint was unplugged or reconfigured.
pub const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;

/// HRESULT returned when the audio endpoint rejects the requested format.
pub const AUDCLNT_E_UNSUPPORTED_FORMAT: i32 = 0x8889_0008u32 as i32;

/// HRESULT returned when another client already owns exclusive mode.
pub const AUDCLNT_E_DEVICE_IN_USE: i32 = 0x8889_000Au32 as i32;

/// HRESULT returned when exclusive mode is disabled in endpoint policy.
pub const AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED: i32 = 0x8889_000Eu32 as i32;

/// HRESULT returned when exclusive buffer duration is not hardware-aligned.
pub const AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED: i32 = 0x8889_0019u32 as i32;

/// HRESULT returned when an endpoint cannot host hardware offload streams.
pub const AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE: i32 = 0x8889_0022u32 as i32;

/// HRESULT returned when all hardware offload DSP pins are already allocated.
pub const AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES: i32 = 0x8889_0023u32 as i32;

/// HRESULT returned when hardware offload resources were invalidated by the OS.
pub const AUDCLNT_E_RESOURCES_INVALIDATED: i32 = 0x8889_0026u32 as i32;

/// HRESULT returned when raw APO bypass mode is unsupported on the endpoint.
pub const AUDCLNT_E_RAW_MODE_UNSUPPORTED: i32 = 0x8889_0027u32 as i32;

/// Standard Windows COM GUID (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

const _: () = assert!(size_of::<Guid>() == 16);
const _: () = assert!(align_of::<Guid>() == 4);

/// CLSID_MMDeviceEnumerator ({BCDE0395-E52F-467C-8E3D-C4579291692E}).
pub const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

/// IID_IMMDeviceEnumerator ({A95664D2-9614-4F35-A746-DE8DB63617E6}).
pub const IID_IMMDEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA956_64D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};

/// IID_IAudioClient ({1CB9AD4C-DBFA-4C32-B178-C2F568A703B2}).
pub const IID_IAUDIO_CLIENT: Guid = Guid {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};

/// IID_IAudioClient2 ({726778CD-F60A-4EDA-82DE-E47610CD78AA}).
pub const IID_IAUDIO_CLIENT2: Guid = Guid {
    data1: 0x7267_78CD,
    data2: 0xF60A,
    data3: 0x4EDA,
    data4: [0x82, 0xDE, 0xE4, 0x76, 0x10, 0xCD, 0x78, 0xAA],
};

/// IID_IAudioClient3 ({7ED4EE07-8E67-4CD4-8C1A-2B7A5987AD42}).
pub const IID_IAUDIO_CLIENT3: Guid = Guid {
    data1: 0x7ED4_EE07,
    data2: 0x8E67,
    data3: 0x4CD4,
    data4: [0x8C, 0x1A, 0x2B, 0x7A, 0x59, 0x87, 0xAD, 0x42],
};

/// IID_IAudioRenderClient ({F294ACFC-3146-4483-A7BF-ADDCA7C260E2}).
pub const IID_IAUDIO_RENDER_CLIENT: Guid = Guid {
    data1: 0xF294_ACFC,
    data2: 0x3146,
    data3: 0x4483,
    data4: [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
};

/// IID_ISimpleAudioVolume ({87CE5498-68D6-44E5-9215-6DA47EF883D8}).
pub const IID_ISIMPLE_AUDIO_VOLUME: Guid = Guid {
    data1: 0x87CE_5498,
    data2: 0x68D6,
    data3: 0x44E5,
    data4: [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8],
};

/// Windows AUDIO_STREAM_CATEGORY values matching audiosessiontypes.h.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AudioStreamCategory {
    #[default]
    Other = 0,
    ForegroundOnlyMedia = 1,
    BackgroundCapableMedia = 2,
    Communications = 3,
    Alerts = 4,
    SoundEffects = 5,
    GameEffects = 6,
    GameMedia = 7,
    GameChat = 8,
    Speech = 9,
    Movie = 10,
    Media = 11,
}

const _: () = assert!(size_of::<AudioStreamCategory>() == 4);

/// Windows AudioClientProperties passed to IAudioClient2::SetClientProperties.
/// Layout matches audioclient.h (16 bytes, 4-byte aligned, WINBOOL is i32).
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioClientProperties {
    pub cb_size: u32,
    pub b_is_offload: i32,
    pub e_category: AudioStreamCategory,
    pub options: u32,
}

const _: () = assert!(size_of::<AudioClientProperties>() == 16);
const _: () = assert!(align_of::<AudioClientProperties>() == 4);
const _: () = assert!(offset_of!(AudioClientProperties, cb_size) == 0);
const _: () = assert!(offset_of!(AudioClientProperties, b_is_offload) == 4);
const _: () = assert!(offset_of!(AudioClientProperties, e_category) == 8);
const _: () = assert!(offset_of!(AudioClientProperties, options) == 12);

impl Default for AudioClientProperties {
    fn default() -> Self {
        Self::new(false, AudioStreamCategory::Media, AUDCLNT_STREAMOPTIONS_NONE)
    }
}

impl AudioClientProperties {
    /// Constructs an ABI-valid AudioClientProperties with cb_size initialized to 16.
    pub const fn new(is_offload: bool, category: AudioStreamCategory, options: u32) -> Self {
        Self {
            cb_size: size_of::<Self>() as u32,
            b_is_offload: if is_offload { 1 } else { 0 },
            e_category: category,
            options,
        }
    }

    pub const fn is_offload(&self) -> bool {
        self.b_is_offload != 0
    }
}

/// Windows WAVEFORMATEX header (mmreg.h, packed to exact 18-byte ABI layout).
#[repr(C, packed(2))]
#[derive(Clone, Copy, Default)]
pub struct WaveFormatEx {
    pub w_format_tag: u16,
    pub n_channels: u16,
    pub n_samples_per_sec: u32,
    pub n_avg_bytes_per_sec: u32,
    pub n_block_align: u16,
    pub w_bits_per_sample: u16,
    pub cb_size: u16,
}

const _: () = assert!(size_of::<WaveFormatEx>() == 18);

impl PartialEq for WaveFormatEx {
    fn eq(&self, other: &Self) -> bool {
        let a = (
            self.w_format_tag,
            self.n_channels,
            self.n_samples_per_sec,
            self.n_avg_bytes_per_sec,
            self.n_block_align,
            self.w_bits_per_sample,
            self.cb_size,
        );
        let b = (
            other.w_format_tag,
            other.n_channels,
            other.n_samples_per_sec,
            other.n_avg_bytes_per_sec,
            other.n_block_align,
            other.w_bits_per_sample,
            other.cb_size,
        );
        a == b
    }
}

impl Eq for WaveFormatEx {}

impl fmt::Debug for WaveFormatEx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tag = self.w_format_tag;
        let ch = self.n_channels;
        let rate = self.n_samples_per_sec;
        let avg = self.n_avg_bytes_per_sec;
        let align = self.n_block_align;
        let bits = self.w_bits_per_sample;
        let cb = self.cb_size;
        f.debug_struct("WaveFormatEx")
            .field("w_format_tag", &tag)
            .field("n_channels", &ch)
            .field("n_samples_per_sec", &rate)
            .field("n_avg_bytes_per_sec", &avg)
            .field("n_block_align", &align)
            .field("w_bits_per_sample", &bits)
            .field("cb_size", &cb)
            .finish()
    }
}

/// Probed WASAPI exclusive and hardware DSP offload capabilities for the default endpoint.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WasapiProbeResult {
    pub available: bool,
    pub exclusive_supported: bool,
    pub hardware_offload_supported: bool,
    pub default_period_hns: i64,
    pub min_period_hns: i64,
    pub offload_min_duration_hns: i64,
    pub offload_max_duration_hns: i64,
}

/// Result metadata describing which WASAPI transport mode actually opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasapiOpenOutcome {
    pub exclusive: bool,
    pub hardware_offload: bool,
    pub event_driven: bool,
    pub period_hns: i64,
    pub buffer_frames: u32,
    pub fallback_hresult: Option<i32>,
}

fn wasapi_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, kind, msg)
}

#[cfg(target_os = "windows")]
fn wasapi_msg(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Io, kind, msg)
}

/// Converts a frame count at sample_rate into rounded 100-nanosecond HNS units.
pub const fn frames_to_hns(frames: u32, sample_rate: u32) -> i64 {
    if sample_rate == 0 {
        return 0;
    }
    let numerator = (frames as u64)
        .saturating_mul(HNS_PER_SECOND as u64)
        .saturating_add((sample_rate as u64) / 2);
    (numerator / (sample_rate as u64)) as i64
}

/// Converts 100-nanosecond HNS duration into whole audio frames at sample_rate.
pub const fn hns_to_frames(hns: i64, sample_rate: u32) -> u32 {
    if hns <= 0 || sample_rate == 0 {
        return 0;
    }
    let frames = ((hns as u128) * (sample_rate as u128) + (HNS_PER_SECOND as u128 / 2))
        / (HNS_PER_SECOND as u128);
    if frames > u32::MAX as u128 {
        u32::MAX
    } else {
        frames as u32
    }
}

/// Negotiates an exclusive period honoring the endpoint minimum and default floors.
pub const fn align_exclusive_period_hns(
    requested_hns: i64,
    min_device_period_hns: i64,
    default_device_period_hns: i64,
) -> i64 {
    let min_floor = if min_device_period_hns > 0 {
        min_device_period_hns
    } else if default_device_period_hns > 0 {
        default_device_period_hns
    } else {
        WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS
    };
    let desired = if requested_hns > 0 {
        requested_hns
    } else if min_floor <= WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS {
        min_floor
    } else {
        min_floor
    };
    if desired < min_floor {
        min_floor
    } else {
        desired
    }
}

/// Clamps a hardware offload buffer duration into the endpoint min..=max HNS window.
pub const fn clamp_offload_duration_hns(
    requested_hns: i64,
    min_duration_hns: i64,
    max_duration_hns: i64,
) -> i64 {
    let low = if min_duration_hns > 0 {
        min_duration_hns
    } else {
        HNS_PER_MILLISECOND
    };
    let high = if max_duration_hns >= low {
        max_duration_hns
    } else {
        low
    };
    let req = if requested_hns > 0 {
        requested_hns
    } else {
        DEFAULT_BUFFER_DURATION_HNS
    };
    if req < low {
        low
    } else if req > high {
        high
    } else {
        req
    }
}

/// Builds a 16-bit signed LE PCM WAVEFORMATEX descriptor for format.
pub const fn build_pcm_wave_format(format: AudioFormat) -> WaveFormatEx {
    let channels = format.channels as u16;
    let bits_per_sample: u16 = 16;
    let block_align = channels.saturating_mul(bits_per_sample / 8);
    let avg_bytes_per_sec = format.sample_rate.saturating_mul(block_align as u32);
    WaveFormatEx {
        w_format_tag: WAVE_FORMAT_PCM,
        n_channels: channels,
        n_samples_per_sec: format.sample_rate,
        n_avg_bytes_per_sec: avg_bytes_per_sec,
        n_block_align: block_align,
        w_bits_per_sample: bits_per_sample,
        cb_size: 0,
    }
}

/// Converts packed 16-bit signed little-endian PCM bytes into normalized f32 samples.
pub(crate) fn pcm_s16le_to_f32_interleaved(bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
        out.push((f32::from(sample) / 32_768.0).clamp(-1.0, 1.0));
    }
    out
}

/// Remixes interleaved 16-bit signed PCM frames between arbitrary channel counts.
pub(crate) fn remix_channels_s16le(src: &[i16], src_channels: u8, dst_channels: u8) -> Vec<i16> {
    let src_ch = usize::from(src_channels);
    let dst_ch = usize::from(dst_channels);
    if src_ch == 0 || dst_ch == 0 || src.is_empty() {
        return Vec::new();
    }
    let frames = src.len() / src_ch;
    if frames == 0 {
        return Vec::new();
    }
    if src_ch == dst_ch {
        return src[..frames * src_ch].to_vec();
    }

    let mut out = Vec::with_capacity(frames * dst_ch);
    for frame in src.chunks_exact(src_ch) {
        if src_ch == 1 {
            out.extend(std::iter::repeat_n(frame[0], dst_ch));
        } else if dst_ch == 1 {
            let sum: i32 = frame.iter().map(|&s| i32::from(s)).sum();
            let avg = (sum / src_ch as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            out.push(avg);
        } else if src_ch > dst_ch {
            for d in 0..dst_ch {
                let mut sum: i32 = 0;
                let mut count: i32 = 0;
                let mut s = d;
                while s < src_ch {
                    sum += i32::from(frame[s]);
                    count += 1;
                    s += dst_ch;
                }
                let avg = if count > 0 {
                    (sum / count).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
                } else {
                    0
                };
                out.push(avg);
            }
        } else {
            out.extend_from_slice(frame);
            out.extend(std::iter::repeat_n(0i16, dst_ch - src_ch));
        }
    }
    out
}

fn validate_pcm_input(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
    if format.channels == 0 || format.sample_rate == 0 {
        return Err(wasapi_err(ErrorKind::InvalidArgument, "wasapi: invalid audio format"));
    }
    if bytes.len() > MAX_AUDIO_BYTES {
        return Err(ToolkitError::message(
            ErrorDomain::Io,
            ErrorKind::InvalidArgument,
            format!("wasapi: buffer too large: {:?}", bytes.len()),
        ));
    }
    let frame_bytes = format.frame_bytes();
    if frame_bytes == 0 || !bytes.len().is_multiple_of(frame_bytes) {
        return Err(wasapi_err(ErrorKind::InvalidArgument, "wasapi: unaligned pcm buffer"));
    }
    Ok(())
}

/// Validates and plays raw 16-bit signed LE PCM audio through Windows WASAPI shared mode.
/// Returns Ok on an empty buffer, InvalidArgument on bad inputs, and Unavailable off Windows.
pub(crate) fn play_raw_pcm_wasapi(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
    validate_pcm_input(format, bytes)?;
    if bytes.is_empty() {
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        native_wasapi::play_raw_pcm(format, bytes)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(wasapi_err(ErrorKind::Unavailable, "wasapi: unavailable on non-Windows platform"))
    }
}

/// Plays raw PCM using preferred exclusive or offload mode with automatic shared fallback.
pub fn play_raw_pcm_wasapi_with_mode(
    format: AudioFormat,
    bytes: &[u8],
    prefer_exclusive: bool,
    prefer_offload: bool,
) -> Result<WasapiOpenOutcome, ToolkitError> {
    validate_pcm_input(format, bytes)?;
    if bytes.is_empty() {
        return Ok(WasapiOpenOutcome {
            exclusive: false,
            hardware_offload: false,
            event_driven: false,
            period_hns: 0,
            buffer_frames: 0,
            fallback_hresult: None,
        });
    }

    #[cfg(target_os = "windows")]
    {
        native_wasapi::play_raw_pcm_preferred(format, bytes, prefer_exclusive, prefer_offload)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (prefer_exclusive, prefer_offload);
        Err(wasapi_err(ErrorKind::Unavailable, "wasapi: unavailable on non-Windows platform"))
    }
}

/// Probes whether a default WASAPI audio render endpoint can be opened on this host.
pub(crate) fn probe_wasapi_available() -> bool {
    #[cfg(target_os = "windows")]
    {
        native_wasapi::probe_available()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Probes exclusive and hardware DSP offload capabilities of the default WASAPI endpoint.
pub fn probe_wasapi_offload_caps() -> WasapiProbeResult {
    #[cfg(target_os = "windows")]
    {
        native_wasapi::probe_offload_caps()
    }
    #[cfg(not(target_os = "windows"))]
    {
        WasapiProbeResult::default()
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_wasapi {
    use super::super::ffi::{Hresult, decode_wide};
    use super::{
        AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE,
        AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED, AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES,
        AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT,
        AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDCLNT_STREAMOPTIONS_RAW,
        AVRT_PRIORITY_CRITICAL, AudioClientProperties, AudioStreamCategory,
        CLSID_MMDEVICE_ENUMERATOR, DEFAULT_BUFFER_DURATION_HNS, E_CONSOLE, E_RENDER, Guid,
        IID_IAUDIO_CLIENT, IID_IAUDIO_CLIENT2, IID_IAUDIO_RENDER_CLIENT,
        IID_IMMDEVICE_ENUMERATOR, IID_ISIMPLE_AUDIO_VOLUME, WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS,
        WasapiOpenOutcome, WasapiProbeResult, WaveFormatEx, align_exclusive_period_hns,
        build_pcm_wave_format, clamp_offload_duration_hns, frames_to_hns, wasapi_msg,
    };
    use crate::audio::AudioFormat;
    use crate::error::{ErrorKind, ToolkitError};
    use libloading::Library;
    use std::ffi::c_void;
    use std::ptr;
    use std::time::{Duration, Instant};

    const COINIT_MULTITHREADED: u32 = 0x0;
    const CLSCTX_ALL: u32 = 0x17;
    const S_OK: Hresult = 0;
    const S_FALSE: Hresult = 1;
    const RPC_E_CHANGED_MODE: Hresult = 0x8001_0106u32 as i32;
    const WAIT_OBJECT_0: u32 = 0;
    const PRO_AUDIO_TASK_UTF16: [u16; 10] = [
        b'P' as u16,
        b'r' as u16,
        b'o' as u16,
        b' ' as u16,
        b'A' as u16,
        b'u' as u16,
        b'd' as u16,
        b'i' as u16,
        b'o' as u16,
        0,
    ];

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct IMMDeviceEnumeratorVtbl {
        base: IUnknownVtbl,
        enum_audio_endpoints:
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> Hresult,
        get_default_audio_endpoint:
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> Hresult,
        get_device: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> Hresult,
        register_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
        unregister_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
    }

    #[repr(C)]
    struct IMMDeviceVtbl {
        base: IUnknownVtbl,
        activate: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> Hresult,
        open_property_store:
            unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult,
        get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hresult,
        get_state: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
    }

    #[repr(C)]
    struct IAudioClientVtbl {
        base: IUnknownVtbl,
        initialize: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            i64,
            i64,
            *const WaveFormatEx,
            *const Guid,
        ) -> Hresult,
        get_buffer_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
        get_stream_latency: unsafe extern "system" fn(*mut c_void, *mut i64) -> Hresult,
        get_current_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
        is_format_supported: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const WaveFormatEx,
            *mut *mut WaveFormatEx,
        ) -> Hresult,
        get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> Hresult,
        get_device_period: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> Hresult,
        start: unsafe extern "system" fn(*mut c_void) -> Hresult,
        stop: unsafe extern "system" fn(*mut c_void) -> Hresult,
        reset: unsafe extern "system" fn(*mut c_void) -> Hresult,
        set_event_handle: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
        get_service:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    }

    #[repr(C)]
    struct IAudioClient2Vtbl {
        base: IAudioClientVtbl,
        is_offload_capable: unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> Hresult,
        set_client_properties:
            unsafe extern "system" fn(*mut c_void, *const AudioClientProperties) -> Hresult,
        get_buffer_size_limits: unsafe extern "system" fn(
            *mut c_void,
            *const WaveFormatEx,
            i32,
            *mut i64,
            *mut i64,
        ) -> Hresult,
    }

    #[repr(C)]
    struct IAudioClient3Vtbl {
        base: IAudioClient2Vtbl,
        get_shared_mode_engine_period: unsafe extern "system" fn(
            *mut c_void,
            *const WaveFormatEx,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
        ) -> Hresult,
        get_current_shared_mode_engine_period:
            unsafe extern "system" fn(*mut c_void, *mut *mut WaveFormatEx, *mut u32) -> Hresult,
        initialize_shared_audio_stream: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *const WaveFormatEx,
            *const Guid,
        ) -> Hresult,
    }

    #[repr(C)]
    struct IAudioRenderClientVtbl {
        base: IUnknownVtbl,
        get_buffer: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> Hresult,
        release_buffer: unsafe extern "system" fn(*mut c_void, u32, u32) -> Hresult,
    }

    #[repr(C)]
    struct ISimpleAudioVolumeVtbl {
        base: IUnknownVtbl,
        set_master_volume: unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> Hresult,
        get_master_volume: unsafe extern "system" fn(*mut c_void, *mut f32) -> Hresult,
        set_mute: unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> Hresult,
        get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult,
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn new(ptr: *mut c_void) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn raw(&self) -> *mut c_void {
            self.0
        }

        unsafe fn vtbl<V>(&self) -> &V {
            unsafe { &**(self.0 as *const *const V) }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let vtbl = &**(self.0 as *const *const IUnknownVtbl);
                    let _ = (vtbl.release)(self.0);
                }
            }
        }
    }

    struct Ole32Api {
        _lib: Library,
        co_initialize_ex: unsafe extern "system" fn(*mut c_void, u32) -> Hresult,
        co_uninitialize: unsafe extern "system" fn(),
        co_create_instance: unsafe extern "system" fn(
            *const Guid,
            *mut c_void,
            u32,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult,
        co_task_mem_free: unsafe extern "system" fn(*mut c_void),
    }

    impl Ole32Api {
        fn load() -> Result<Self, ToolkitError> {
            let lib = unsafe { Library::new("ole32.dll") }.map_err(|e| {
                wasapi_msg(ErrorKind::Unavailable, format!("wasapi: failed to load ole32.dll: {e}"))
            })?;
            unsafe {
                let co_initialize_ex = *lib.get(b"CoInitializeEx\0").map_err(|e| {
                    wasapi_msg(ErrorKind::NotFound, format!("wasapi: CoInitializeEx missing: {e}"))
                })?;
                let co_uninitialize = *lib.get(b"CoUninitialize\0").map_err(|e| {
                    wasapi_msg(ErrorKind::NotFound, format!("wasapi: CoUninitialize missing: {e}"))
                })?;
                let co_create_instance = *lib.get(b"CoCreateInstance\0").map_err(|e| {
                    wasapi_msg(ErrorKind::NotFound, format!("wasapi: CoCreateInstance missing: {e}"))
                })?;
                let co_task_mem_free = *lib.get(b"CoTaskMemFree\0").map_err(|e| {
                    wasapi_msg(ErrorKind::NotFound, format!("wasapi: CoTaskMemFree missing: {e}"))
                })?;
                Ok(Self {
                    _lib: lib,
                    co_initialize_ex,
                    co_uninitialize,
                    co_create_instance,
                    co_task_mem_free,
                })
            }
        }

        fn init_com(&self) -> Result<ComInitGuard<'_>, ToolkitError> {
            let hr = unsafe { (self.co_initialize_ex)(ptr::null_mut(), COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(ComInitGuard { api: self, should_uninit: true })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(ComInitGuard { api: self, should_uninit: false })
            } else {
                Err(hr_err("CoInitializeEx", hr))
            }
        }
    }

    struct ComInitGuard<'a> {
        api: &'a Ole32Api,
        should_uninit: bool,
    }

    impl Drop for ComInitGuard<'_> {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { (self.api.co_uninitialize)() };
            }
        }
    }

    struct AvrtApi {
        _lib: Library,
        set_characteristics: unsafe extern "system" fn(*const u16, *mut u32) -> *mut c_void,
        revert_characteristics: unsafe extern "system" fn(*mut c_void) -> i32,
        set_priority: Option<unsafe extern "system" fn(*mut c_void, i32) -> i32>,
    }

    impl AvrtApi {
        fn load() -> Option<Self> {
            let lib = unsafe { Library::new("avrt.dll") }.ok()?;
            unsafe {
                let set_characteristics = *lib.get(b"AvSetMmThreadCharacteristicsW\0").ok()?;
                let revert_characteristics = *lib.get(b"AvRevertMmThreadCharacteristics\0").ok()?;
                let set_priority = lib.get(b"AvSetMmThreadPriority\0").ok().map(|f| *f);
                Some(Self {
                    _lib: lib,
                    set_characteristics,
                    revert_characteristics,
                    set_priority,
                })
            }
        }
    }

    struct MmcssProAudioGuard {
        api: Option<AvrtApi>,
        handle: *mut c_void,
    }

    impl MmcssProAudioGuard {
        fn enter_pro_audio() -> Self {
            let Some(api) = AvrtApi::load() else {
                return Self { api: None, handle: ptr::null_mut() };
            };
            let mut task_index: u32 = 0;
            let handle =
                unsafe { (api.set_characteristics)(PRO_AUDIO_TASK_UTF16.as_ptr(), &mut task_index) };
            if !handle.is_null()
                && let Some(set_prio) = api.set_priority
            {
                unsafe {
                    let _ = set_prio(handle, AVRT_PRIORITY_CRITICAL);
                }
            }
            Self { api: Some(api), handle }
        }
    }

    impl Drop for MmcssProAudioGuard {
        fn drop(&mut self) {
            if !self.handle.is_null()
                && let Some(api) = &self.api
            {
                unsafe {
                    let _ = (api.revert_characteristics)(self.handle);
                }
                self.handle = ptr::null_mut();
            }
        }
    }

    struct Kernel32EventApi {
        _lib: Library,
        create_event_w:
            unsafe extern "system" fn(*mut c_void, i32, i32, *const u16) -> *mut c_void,
        wait_for_single_object: unsafe extern "system" fn(*mut c_void, u32) -> u32,
        close_handle: unsafe extern "system" fn(*mut c_void) -> i32,
    }

    impl Kernel32EventApi {
        fn load() -> Option<Self> {
            let lib = unsafe { Library::new("kernel32.dll") }.ok()?;
            unsafe {
                let create_event_w = *lib.get(b"CreateEventW\0").ok()?;
                let wait_for_single_object = *lib.get(b"WaitForSingleObject\0").ok()?;
                let close_handle = *lib.get(b"CloseHandle\0").ok()?;
                Some(Self {
                    _lib: lib,
                    create_event_w,
                    wait_for_single_object,
                    close_handle,
                })
            }
        }

        fn create_auto_reset_event(self) -> Option<Win32EventGuard> {
            let handle = unsafe { (self.create_event_w)(ptr::null_mut(), 0, 0, ptr::null()) };
            if handle.is_null() {
                None
            } else {
                Some(Win32EventGuard { api: self, handle })
            }
        }
    }

    struct Win32EventGuard {
        api: Kernel32EventApi,
        handle: *mut c_void,
    }

    impl Win32EventGuard {
        fn raw(&self) -> *mut c_void {
            self.handle
        }

        fn wait_ms(&self, timeout_ms: u32) -> bool {
            unsafe { (self.api.wait_for_single_object)(self.handle, timeout_ms) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for Win32EventGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    let _ = (self.api.close_handle)(self.handle);
                }
                self.handle = ptr::null_mut();
            }
        }
    }

    struct OpenedNativeClient {
        client: ComPtr,
        event: Option<Win32EventGuard>,
        outcome: WasapiOpenOutcome,
    }

    fn hr_err(step: &str, hr: Hresult) -> ToolkitError {
        wasapi_msg(
            ErrorKind::Unavailable,
            format!("wasapi: {step} failed (HRESULT=0x{:08x})", hr as u32),
        )
    }

    fn is_fallback_hresult(hr: Hresult) -> bool {
        matches!(
            hr,
            AUDCLNT_E_DEVICE_IN_USE
                | AUDCLNT_E_UNSUPPORTED_FORMAT
                | AUDCLNT_E_DEVICE_INVALIDATED
                | AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED
                | AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE
                | AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES
                | AUDCLNT_E_RESOURCES_INVALIDATED
        )
    }

    fn open_default_render_device(ole: &Ole32Api) -> Result<(ComPtr, Option<String>), ToolkitError> {
        let mut enum_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            (ole.co_create_instance)(
                &CLSID_MMDEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMMDEVICE_ENUMERATOR,
                &mut enum_raw,
            )
        };
        if hr < 0 {
            return Err(hr_err("CoCreateInstance(IMMDeviceEnumerator)", hr));
        }
        let enumerator = ComPtr::new(enum_raw)
            .ok_or_else(|| wasapi_msg(ErrorKind::Unavailable, "wasapi: null IMMDeviceEnumerator"))?;

        let mut dev_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = enumerator.vtbl::<IMMDeviceEnumeratorVtbl>();
            (vtbl.get_default_audio_endpoint)(enumerator.raw(), E_RENDER, E_CONSOLE, &mut dev_raw)
        };
        if hr < 0 {
            return Err(hr_err("GetDefaultAudioEndpoint", hr));
        }
        let device = ComPtr::new(dev_raw)
            .ok_or_else(|| wasapi_msg(ErrorKind::Unavailable, "wasapi: null IMMDevice"))?;

        let mut id_ptr: *mut u16 = ptr::null_mut();
        let endpoint_id = unsafe {
            let vtbl = device.vtbl::<IMMDeviceVtbl>();
            if (vtbl.get_id)(device.raw(), &mut id_ptr) >= 0 && !id_ptr.is_null() {
                let mut len = 0usize;
                while *id_ptr.add(len) != 0 && len < 1024 {
                    len += 1;
                }
                let s = decode_wide(std::slice::from_raw_parts(id_ptr, len));
                (ole.co_task_mem_free)(id_ptr.cast());
                Some(s)
            } else {
                None
            }
        };
        Ok((device, endpoint_id))
    }

    fn activate_audio_client(device: &ComPtr, iid: &Guid) -> Result<ComPtr, Hresult> {
        let mut client_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = device.vtbl::<IMMDeviceVtbl>();
            (vtbl.activate)(device.raw(), iid, CLSCTX_ALL, ptr::null_mut(), &mut client_raw)
        };
        if hr < 0 {
            return Err(hr);
        }
        ComPtr::new(client_raw).ok_or(AUDCLNT_E_DEVICE_INVALIDATED)
    }

    pub(crate) fn probe_available() -> bool {
        let Ok(ole) = Ole32Api::load() else { return false };
        let Ok(_com) = ole.init_com() else { return false };
        open_default_render_device(&ole).is_ok()
    }

    pub(crate) fn probe_offload_caps() -> WasapiProbeResult {
        let Ok(ole) = Ole32Api::load() else { return WasapiProbeResult::default() };
        let Ok(_com) = ole.init_com() else { return WasapiProbeResult::default() };
        let Ok((device, _)) = open_default_render_device(&ole) else {
            return WasapiProbeResult::default();
        };

        let mut default_period_hns: i64 = 0;
        let mut min_period_hns: i64 = 0;
        let mut offload_supported = false;
        let mut offload_min_hns: i64 = 0;
        let mut offload_max_hns: i64 = 0;

        if let Ok(client2) = activate_audio_client(&device, &IID_IAUDIO_CLIENT2) {
            unsafe {
                let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
                let _ = (vtbl.base.get_device_period)(
                    client2.raw(),
                    &mut default_period_hns,
                    &mut min_period_hns,
                );
                let mut capable: i32 = 0;
                if (vtbl.is_offload_capable)(
                    client2.raw(),
                    AudioStreamCategory::Media as u32,
                    &mut capable,
                ) >= 0
                    && capable != 0
                {
                    offload_supported = true;
                    let wf = build_pcm_wave_format(AudioFormat::default());
                    let _ = (vtbl.get_buffer_size_limits)(
                        client2.raw(),
                        &wf,
                        1,
                        &mut offload_min_hns,
                        &mut offload_max_hns,
                    );
                }
            }
        } else if let Ok(client) = activate_audio_client(&device, &IID_IAUDIO_CLIENT) {
            unsafe {
                let vtbl = client.vtbl::<IAudioClientVtbl>();
                let _ = (vtbl.get_device_period)(
                    client.raw(),
                    &mut default_period_hns,
                    &mut min_period_hns,
                );
            }
        }

        WasapiProbeResult {
            available: true,
            exclusive_supported: min_period_hns > 0 || default_period_hns > 0,
            hardware_offload_supported: offload_supported,
            default_period_hns,
            min_period_hns,
            offload_min_duration_hns: offload_min_hns,
            offload_max_duration_hns: offload_max_hns,
        }
    }

    fn set_session_volume_and_mute(
        client: &ComPtr,
        volume: f32,
        muted: bool,
    ) -> Result<(), Hresult> {
        let mut vol_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.get_service)(client.raw(), &IID_ISIMPLE_AUDIO_VOLUME, &mut vol_raw)
        };
        if hr < 0 {
            return Err(hr);
        }
        let vol = ComPtr::new(vol_raw).ok_or(AUDCLNT_E_DEVICE_INVALIDATED)?;
        let clamped = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 };
        let hr = unsafe {
            let vtbl = vol.vtbl::<ISimpleAudioVolumeVtbl>();
            let hr_vol = (vtbl.set_master_volume)(vol.raw(), clamped, ptr::null());
            if hr_vol < 0 {
                return Err(hr_vol);
            }
            (vtbl.set_mute)(vol.raw(), i32::from(muted), ptr::null())
        };
        if hr < 0 { Err(hr) } else { Ok(()) }
    }

    fn try_open_hardware_offload(
        device: &ComPtr,
        format: AudioFormat,
    ) -> Result<OpenedNativeClient, Hresult> {
        let client2 = activate_audio_client(device, &IID_IAUDIO_CLIENT2)?;
        let wf = build_pcm_wave_format(format);
        let mut capable: i32 = 0;
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.is_offload_capable)(client2.raw(), AudioStreamCategory::Media as u32, &mut capable)
        };
        if hr < 0 || capable == 0 {
            return Err(AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE);
        }
        let props = AudioClientProperties::new(
            true,
            AudioStreamCategory::Media,
            AUDCLNT_STREAMOPTIONS_RAW,
        );
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.set_client_properties)(client2.raw(), &props)
        };
        if hr < 0 {
            return Err(hr);
        }
        let mut min_hns: i64 = 0;
        let mut max_hns: i64 = 0;
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.get_buffer_size_limits)(client2.raw(), &wf, 1, &mut min_hns, &mut max_hns)
        };
        if hr < 0 {
            return Err(hr);
        }
        let clamped_hns = clamp_offload_duration_hns(DEFAULT_BUFFER_DURATION_HNS, min_hns, max_hns);
        let event = Kernel32EventApi::load()
            .and_then(Kernel32EventApi::create_auto_reset_event)
            .ok_or(AUDCLNT_E_DEVICE_INVALIDATED)?;
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.base.initialize)(
                client2.raw(),
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                clamped_hns,
                clamped_hns,
                &wf,
                ptr::null(),
            )
        };
        if hr < 0 {
            return Err(hr);
        }
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.base.set_event_handle)(client2.raw(), event.raw())
        };
        if hr < 0 {
            return Err(hr);
        }
        let mut buffer_frames: u32 = 0;
        let hr = unsafe {
            let vtbl = client2.vtbl::<IAudioClient2Vtbl>();
            (vtbl.base.get_buffer_size)(client2.raw(), &mut buffer_frames)
        };
        if hr < 0 || buffer_frames == 0 {
            return Err(hr);
        }
        Ok(OpenedNativeClient {
            client: client2,
            event: Some(event),
            outcome: WasapiOpenOutcome {
                exclusive: false,
                hardware_offload: true,
                event_driven: true,
                period_hns: clamped_hns,
                buffer_frames,
                fallback_hresult: None,
            },
        })
    }

    fn try_open_exclusive_event_driven(
        device: &ComPtr,
        format: AudioFormat,
    ) -> Result<OpenedNativeClient, Hresult> {
        let mut client = activate_audio_client(device, &IID_IAUDIO_CLIENT)?;
        let wf = build_pcm_wave_format(format);
        let mut default_hns: i64 = 0;
        let mut min_hns: i64 = 0;
        unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            let _ = (vtbl.get_device_period)(client.raw(), &mut default_hns, &mut min_hns);
        }
        let mut period_hns = align_exclusive_period_hns(
            WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS,
            min_hns,
            default_hns,
        );
        let event = Kernel32EventApi::load()
            .and_then(Kernel32EventApi::create_auto_reset_event)
            .ok_or(AUDCLNT_E_DEVICE_INVALIDATED)?;

        let mut hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.initialize)(
                client.raw(),
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                period_hns,
                period_hns,
                &wf,
                ptr::null(),
            )
        };

        if hr == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
            let mut aligned_frames: u32 = 0;
            let sz_hr = unsafe {
                let vtbl = client.vtbl::<IAudioClientVtbl>();
                (vtbl.get_buffer_size)(client.raw(), &mut aligned_frames)
            };
            if sz_hr < 0 || aligned_frames == 0 {
                return Err(hr);
            }
            period_hns = frames_to_hns(aligned_frames, format.sample_rate);
            client = activate_audio_client(device, &IID_IAUDIO_CLIENT)?;
            hr = unsafe {
                let vtbl = client.vtbl::<IAudioClientVtbl>();
                (vtbl.initialize)(
                    client.raw(),
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    period_hns,
                    period_hns,
                    &wf,
                    ptr::null(),
                )
            };
        }
        if hr < 0 {
            return Err(hr);
        }
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.set_event_handle)(client.raw(), event.raw())
        };
        if hr < 0 {
            return Err(hr);
        }
        let mut buffer_frames: u32 = 0;
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.get_buffer_size)(client.raw(), &mut buffer_frames)
        };
        if hr < 0 || buffer_frames == 0 {
            return Err(hr);
        }
        Ok(OpenedNativeClient {
            client,
            event: Some(event),
            outcome: WasapiOpenOutcome {
                exclusive: true,
                hardware_offload: false,
                event_driven: true,
                period_hns,
                buffer_frames,
                fallback_hresult: None,
            },
        })
    }

    fn open_shared_client(
        device: &ComPtr,
        format: AudioFormat,
        fallback_hresult: Option<i32>,
    ) -> Result<OpenedNativeClient, ToolkitError> {
        let client = activate_audio_client(device, &IID_IAUDIO_CLIENT)
            .map_err(|hr| hr_err("IMMDevice::Activate(IAudioClient)", hr))?;
        let wf = build_pcm_wave_format(format);
        let stream_flags =
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.initialize)(
                client.raw(),
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags,
                DEFAULT_BUFFER_DURATION_HNS,
                0,
                &wf,
                ptr::null(),
            )
        };
        if hr < 0 {
            return Err(hr_err("IAudioClient::Initialize", hr));
        }
        let mut buffer_frames: u32 = 0;
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.get_buffer_size)(client.raw(), &mut buffer_frames)
        };
        if hr < 0 || buffer_frames == 0 {
            return Err(hr_err("IAudioClient::GetBufferSize", hr));
        }
        Ok(OpenedNativeClient {
            client,
            event: None,
            outcome: WasapiOpenOutcome {
                exclusive: false,
                hardware_offload: false,
                event_driven: false,
                period_hns: DEFAULT_BUFFER_DURATION_HNS,
                buffer_frames,
                fallback_hresult,
            },
        })
    }

    fn pump_client_pcm(
        opened: &OpenedNativeClient,
        format: AudioFormat,
        bytes: &[u8],
    ) -> Result<(), ToolkitError> {
        let client = &opened.client;
        let buffer_frames = opened.outcome.buffer_frames;
        let mut render_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.get_service)(client.raw(), &IID_IAUDIO_RENDER_CLIENT, &mut render_raw)
        };
        if hr < 0 {
            return Err(hr_err("IAudioClient::GetService(IAudioRenderClient)", hr));
        }
        let render = ComPtr::new(render_raw)
            .ok_or_else(|| wasapi_msg(ErrorKind::Unavailable, "wasapi: null IAudioRenderClient"))?;

        let frame_bytes = format.frame_bytes();
        let total_frames = bytes.len() / frame_bytes;
        let mut frames_written = 0usize;

        let write_chunk = |render: &ComPtr,
                           offset_frames: usize,
                           count_frames: usize|
         -> Result<(), ToolkitError> {
            if count_frames == 0 {
                return Ok(());
            }
            let mut dst: *mut u8 = ptr::null_mut();
            let hr = unsafe {
                let vtbl = render.vtbl::<IAudioRenderClientVtbl>();
                (vtbl.get_buffer)(render.raw(), count_frames as u32, &mut dst)
            };
            if hr < 0 || dst.is_null() {
                return Err(hr_err("IAudioRenderClient::GetBuffer", hr));
            }
            let byte_off = offset_frames * frame_bytes;
            let byte_len = count_frames * frame_bytes;
            unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr().add(byte_off), dst, byte_len);
                let vtbl = render.vtbl::<IAudioRenderClientVtbl>();
                let rel_hr = (vtbl.release_buffer)(render.raw(), count_frames as u32, 0);
                if rel_hr < 0 {
                    return Err(hr_err("IAudioRenderClient::ReleaseBuffer", rel_hr));
                }
            }
            Ok(())
        };

        let initial = total_frames.min(buffer_frames as usize);
        write_chunk(&render, 0, initial)?;
        frames_written += initial;

        let hr = unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            (vtbl.start)(client.raw())
        };
        if hr < 0 {
            return Err(hr_err("IAudioClient::Start", hr));
        }

        let expected_ms =
            ((total_frames as u64).saturating_mul(1_000) / u64::from(format.sample_rate.max(1)))
                .saturating_add(5_000);
        let deadline = Instant::now() + Duration::from_millis(expected_ms);

        let stream_result = (|| -> Result<(), ToolkitError> {
            while frames_written < total_frames {
                let avail = if let Some(ev) = &opened.event {
                    if !ev.wait_ms(200) && Instant::now() >= deadline {
                        return Err(wasapi_msg(
                            ErrorKind::Unavailable,
                            "wasapi: timed out waiting for event-driven buffer callback",
                        ));
                    }
                    if opened.outcome.exclusive {
                        buffer_frames as usize
                    } else {
                        let mut padding: u32 = 0;
                        let hr = unsafe {
                            let vtbl = client.vtbl::<IAudioClientVtbl>();
                            (vtbl.get_current_padding)(client.raw(), &mut padding)
                        };
                        if hr < 0 {
                            return Err(hr_err("IAudioClient::GetCurrentPadding", hr));
                        }
                        buffer_frames.saturating_sub(padding) as usize
                    }
                } else {
                    let mut padding: u32 = 0;
                    let hr = unsafe {
                        let vtbl = client.vtbl::<IAudioClientVtbl>();
                        (vtbl.get_current_padding)(client.raw(), &mut padding)
                    };
                    if hr < 0 {
                        return Err(hr_err("IAudioClient::GetCurrentPadding", hr));
                    }
                    buffer_frames.saturating_sub(padding) as usize
                };

                if avail == 0 {
                    if Instant::now() >= deadline {
                        return Err(wasapi_msg(
                            ErrorKind::Unavailable,
                            "wasapi: audio playback timed out waiting for buffer space",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let chunk = (total_frames - frames_written).min(avail);
                write_chunk(&render, frames_written, chunk)?;
                frames_written += chunk;
            }

            let drain_deadline = Instant::now() + Duration::from_millis(2_000);
            loop {
                if opened.outcome.exclusive {
                    if let Some(ev) = &opened.event {
                        let _ = ev.wait_ms(50);
                    }
                    break;
                }
                let mut padding: u32 = 0;
                let hr = unsafe {
                    let vtbl = client.vtbl::<IAudioClientVtbl>();
                    (vtbl.get_current_padding)(client.raw(), &mut padding)
                };
                if hr < 0 || padding == 0 || Instant::now() >= drain_deadline {
                    break;
                }
                let remaining_ms =
                    ((u64::from(padding) * 1_000) / u64::from(format.sample_rate.max(1)))
                        .clamp(1, 20);
                std::thread::sleep(Duration::from_millis(remaining_ms));
            }
            Ok(())
        })();

        unsafe {
            let vtbl = client.vtbl::<IAudioClientVtbl>();
            let _ = (vtbl.stop)(client.raw());
        }
        stream_result
    }

    pub(crate) fn play_raw_pcm(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
        let ole = Ole32Api::load()?;
        let _com = ole.init_com()?;
        let (device, _endpoint_id) = open_default_render_device(&ole)?;
        let opened = open_shared_client(&device, format, None)?;
        pump_client_pcm(&opened, format, bytes)
    }

    pub(crate) fn play_raw_pcm_preferred(
        format: AudioFormat,
        bytes: &[u8],
        prefer_exclusive: bool,
        prefer_offload: bool,
    ) -> Result<WasapiOpenOutcome, ToolkitError> {
        let ole = Ole32Api::load()?;
        let _com = ole.init_com()?;
        let _mmcss = if prefer_exclusive {
            Some(MmcssProAudioGuard::enter_pro_audio())
        } else {
            None
        };
        let (device, _endpoint_id) = open_default_render_device(&ole)?;

        let mut fallback_hr: Option<i32> = None;
        let opened = if prefer_offload {
            match try_open_hardware_offload(&device, format) {
                Ok(stream) => stream,
                Err(hr) => {
                    fallback_hr = Some(hr);
                    open_shared_client(&device, format, fallback_hr)?
                }
            }
        } else if prefer_exclusive {
            match try_open_exclusive_event_driven(&device, format) {
                Ok(stream) => stream,
                Err(hr) if is_fallback_hresult(hr) => {
                    fallback_hr = Some(hr);
                    open_shared_client(&device, format, fallback_hr)?
                }
                Err(hr) => {
                    fallback_hr = Some(hr);
                    open_shared_client(&device, format, fallback_hr)?
                }
            }
        } else {
            open_shared_client(&device, format, None)?
        };

        let _ = set_session_volume_and_mute(&opened.client, 1.0, false);
        pump_client_pcm(&opened, format, bytes)?;
        Ok(opened.outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_format_ex_layout_and_math() {
        assert_eq!(size_of::<WaveFormatEx>(), 18);

        let stereo_48k = AudioFormat::new(48_000, 2).unwrap();
        let wf = build_pcm_wave_format(stereo_48k);
        assert_eq!({ wf.w_format_tag }, WAVE_FORMAT_PCM);
        assert_eq!({ wf.n_channels }, 2);
        assert_eq!({ wf.n_samples_per_sec }, 48_000);
        assert_eq!({ wf.w_bits_per_sample }, 16);
        assert_eq!({ wf.n_block_align }, 4);
        assert_eq!({ wf.n_avg_bytes_per_sec }, 192_000);
        assert_eq!({ wf.cb_size }, 0);

        let surround_44k = AudioFormat::new(44_100, 6).unwrap();
        let wf6 = build_pcm_wave_format(surround_44k);
        assert_eq!({ wf6.n_channels }, 6);
        assert_eq!({ wf6.n_block_align }, 12);
        assert_eq!({ wf6.n_avg_bytes_per_sec }, 529_200);
    }

    #[test]
    fn pcm_s16le_to_f32_and_channel_remix_roundtrips() {
        let samples = [i16::MIN, -16_384i16, 0i16, 16_384i16, i16::MAX];
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let floats = pcm_s16le_to_f32_interleaved(&bytes);
        assert_eq!(floats.len(), 5);
        assert!((floats[0] + 1.0).abs() < 1e-6);
        assert!((floats[1] + 0.5).abs() < 1e-6);
        assert_eq!(floats[2], 0.0);
        assert!((floats[3] - 0.5).abs() < 1e-6);
        assert!(floats[4] > 0.999 && floats[4] <= 1.0);

        let mono = [1_000i16, -2_000, 12_345, -30_000];
        let stereo = remix_channels_s16le(&mono, 1, 2);
        assert_eq!(stereo, vec![1_000, 1_000, -2_000, -2_000, 12_345, 12_345, -30_000, -30_000]);
        let back_to_mono = remix_channels_s16le(&stereo, 2, 1);
        assert_eq!(back_to_mono, mono.to_vec());

        let quad = remix_channels_s16le(&[1_000, -1_000], 2, 4);
        assert_eq!(quad, vec![1_000, -1_000, 0, 0]);
        let down = remix_channels_s16le(&[1_000, 2_000, 3_000, 4_000], 4, 2);
        assert_eq!(down, vec![2_000, 3_000]);
        assert!(remix_channels_s16le(&mono, 0, 2).is_empty());
        assert!(remix_channels_s16le(&mono, 1, 0).is_empty());
    }

    #[test]
    fn play_raw_pcm_wasapi_validates_empty_alignment_and_bounds() {
        let fmt = AudioFormat::new(44_100, 2).unwrap();
        assert_eq!(play_raw_pcm_wasapi(fmt, &[]), Ok(()));

        let unaligned = play_raw_pcm_wasapi(fmt, &[0u8; 3]).unwrap_err();
        assert_eq!(unaligned.kind(), ErrorKind::InvalidArgument);

        let bad_fmt = AudioFormat { sample_rate: 44_100, channels: 0 };
        let bad_err = play_raw_pcm_wasapi(bad_fmt, &[0u8; 4]).unwrap_err();
        assert_eq!(bad_err.kind(), ErrorKind::InvalidArgument);

        #[cfg(not(target_os = "windows"))]
        {
            assert!(!probe_wasapi_available());
            let err = play_raw_pcm_wasapi(fmt, &[0u8; 4]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Unavailable);
        }
    }
}
