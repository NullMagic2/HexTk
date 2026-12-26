//! Native Windows WASAPI shared-mode PCM audio playback and pure-Rust PCM helpers.
//!
//! Dynamically loads `ole32.dll` (`CoInitializeEx`, `CoUninitialize`, `CoCreateInstance`,
//! `CoTaskMemFree`) and drives `IMMDeviceEnumerator` -> `IMMDevice` -> `IAudioClient` ->
//! `IAudioRenderClient` with Windows 10/11 built-in format conversion & resampling
//! (`AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`).
//!
//! All `unsafe` COM vtable & DLL calls are strictly isolated inside
//! `#[cfg(target_os = "windows")] mod native_wasapi`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::audio::{AudioFormat, MAX_AUDIO_BYTES};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::fmt;
use std::mem::size_of;

/// Standard Windows PCM wave format tag (`mmreg.h`).
pub(crate) const WAVE_FORMAT_PCM: u16 = 1;
/// Shared-mode WASAPI stream (`AUDCLNT_SHAREMODE_SHARED`).
pub(crate) const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
/// Request Windows audio engine automatic sample-rate / format conversion.
pub(crate) const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
/// Request default-quality sample-rate conversion when `AUTOCONVERTPCM` is active.
pub(crate) const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
/// WASAPI data-flow constant for audio rendering endpoints (`eRender`).
pub(crate) const E_RENDER: u32 = 0;
/// WASAPI role constant for console / default multimedia playback (`eConsole`).
pub(crate) const E_CONSOLE: u32 = 0;
/// Default shared-mode buffer duration in 100-nanosecond reference-time units (100 ms).
pub(crate) const DEFAULT_BUFFER_DURATION_HNS: i64 = 1_000_000;

/// Standard Windows COM `GUID` (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}
const _: () = assert!(size_of::<Guid>() == 16);

/// `CLSID_MMDeviceEnumerator` (`{BCDE0395-E52F-467C-8E3D-C4579291692E}`).
pub(crate) const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

/// `IID_IMMDeviceEnumerator` (`{A95664D2-9614-4F35-A746-DE8DB63617E6}`).
pub(crate) const IID_IMMDEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA956_64D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};

/// `IID_IAudioClient` (`{1CB9AD4C-DBFA-4C32-B178-C2F568A703B2}`).
pub(crate) const IID_IAUDIO_CLIENT: Guid = Guid {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};

/// `IID_IAudioRenderClient` (`{F294ACFC-3146-4483-A7BF-ADDCA7C260E2}`).
pub(crate) const IID_IAUDIO_RENDER_CLIENT: Guid = Guid {
    data1: 0xF294_ACFC,
    data2: 0x3146,
    data3: 0x4483,
    data4: [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
};

/// Windows `WAVEFORMATEX` header (`mmreg.h`, packed to exact 18-byte ABI layout).
#[repr(C, packed(2))]
#[derive(Clone, Copy, Default)]
pub(crate) struct WaveFormatEx {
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

fn wasapi_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, kind, msg)
}

#[cfg(target_os = "windows")]
fn wasapi_msg(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Io, kind, msg)
}

/// Builds a 16-bit signed LE PCM `WAVEFORMATEX` descriptor for `format`.
pub(crate) const fn build_pcm_wave_format(format: AudioFormat) -> WaveFormatEx {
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

/// Converts packed 16-bit signed little-endian PCM bytes into normalized `[-1.0, 1.0]` `f32` samples.
pub(crate) fn pcm_s16le_to_f32_interleaved(bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
        out.push((f32::from(sample) / 32_768.0).clamp(-1.0, 1.0));
    }
    out
}

/// Remixes interleaved 16-bit signed PCM frames between arbitrary channel counts
/// (mono <-> stereo, multi-channel downmix, and multi-channel upmix).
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
            // Mono upmix: duplicate sample across all destination channels.
            out.extend(std::iter::repeat_n(frame[0], dst_ch));
        } else if dst_ch == 1 {
            // Multi-channel downmix to mono: arithmetic mean across all source channels.
            let sum: i32 = frame.iter().map(|&s| i32::from(s)).sum();
            let avg = (sum / src_ch as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            out.push(avg);
        } else if src_ch > dst_ch {
            // Multi-channel downmix: fold source channels into destination buckets evenly.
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
            // Multi-channel upmix (src_ch >= 2, dst_ch > src_ch): copy existing channels and zero-fill rest.
            out.extend_from_slice(frame);
            out.extend(std::iter::repeat_n(0i16, dst_ch - src_ch));
        }
    }
    out
}

/// Validates and plays raw 16-bit signed LE PCM audio through Windows WASAPI shared mode.
///
/// Returns `Ok(())` immediately on an empty buffer, `ErrorKind::InvalidArgument` on invalid
/// channel/size/alignment inputs, and `ErrorKind::Unavailable` on non-Windows platforms.
pub(crate) fn play_raw_pcm_wasapi(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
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

/// Probes whether a default WASAPI audio render endpoint can be opened on this host.
/// Always returns `false` on non-Windows targets.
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

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_wasapi {
    use super::super::ffi::{Hresult, decode_wide};
    use super::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, CLSID_MMDEVICE_ENUMERATOR,
        DEFAULT_BUFFER_DURATION_HNS, E_CONSOLE, E_RENDER, Guid, IID_IAUDIO_CLIENT,
        IID_IAUDIO_RENDER_CLIENT, IID_IMMDEVICE_ENUMERATOR, WaveFormatEx, build_pcm_wave_format,
        wasapi_msg,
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
    struct IAudioRenderClientVtbl {
        base: IUnknownVtbl,
        get_buffer: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> Hresult,
        release_buffer: unsafe extern "system" fn(*mut c_void, u32, u32) -> Hresult,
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

    fn hr_err(step: &str, hr: Hresult) -> ToolkitError {
        wasapi_msg(
            ErrorKind::Unavailable,
            format!("wasapi: {step} failed (HRESULT=0x{:08x})", hr as u32),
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

    pub(crate) fn probe_available() -> bool {
        let Ok(ole) = Ole32Api::load() else { return false };
        let Ok(_com) = ole.init_com() else { return false };
        open_default_render_device(&ole).is_ok()
    }

    pub(crate) fn play_raw_pcm(format: AudioFormat, bytes: &[u8]) -> Result<(), ToolkitError> {
        let ole = Ole32Api::load()?;
        let _com = ole.init_com()?;
        let (device, _endpoint_id) = open_default_render_device(&ole)?;

        let mut client_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = device.vtbl::<IMMDeviceVtbl>();
            (vtbl.activate)(
                device.raw(),
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL,
                ptr::null_mut(),
                &mut client_raw,
            )
        };
        if hr < 0 {
            return Err(hr_err("IMMDevice::Activate(IAudioClient)", hr));
        }
        let client = ComPtr::new(client_raw)
            .ok_or_else(|| wasapi_msg(ErrorKind::Unavailable, "wasapi: null IAudioClient"))?;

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

        let write_chunk = |render: &ComPtr, offset_frames: usize, count_frames: usize| -> Result<(), ToolkitError> {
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

        // Pre-fill up to one buffer before starting the audio stream.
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
                let mut padding: u32 = 0;
                let hr = unsafe {
                    let vtbl = client.vtbl::<IAudioClientVtbl>();
                    (vtbl.get_current_padding)(client.raw(), &mut padding)
                };
                if hr < 0 {
                    return Err(hr_err("IAudioClient::GetCurrentPadding", hr));
                }
                let avail = buffer_frames.saturating_sub(padding) as usize;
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

            // Drain remaining queued frames cleanly before stopping the endpoint.
            let drain_deadline = Instant::now() + Duration::from_millis(2_000);
            loop {
                let mut padding: u32 = 0;
                let hr = unsafe {
                    let vtbl = client.vtbl::<IAudioClientVtbl>();
                    (vtbl.get_current_padding)(client.raw(), &mut padding)
                };
                if hr < 0 || padding == 0 || Instant::now() >= drain_deadline {
                    break;
                }
                let remaining_ms =
                    ((u64::from(padding) * 1_000) / u64::from(format.sample_rate.max(1))).clamp(1, 20);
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

        // Mono -> Stereo -> Mono round-trip
        let mono = [1_000i16, -2_000, 12_345, -30_000];
        let stereo = remix_channels_s16le(&mono, 1, 2);
        assert_eq!(stereo, vec![1_000, 1_000, -2_000, -2_000, 12_345, 12_345, -30_000, -30_000]);
        let back_to_mono = remix_channels_s16le(&stereo, 2, 1);
        assert_eq!(back_to_mono, mono.to_vec());

        // Stereo -> Quad upmix & Quad -> Stereo downmix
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
        // Empty payload is always a no-op success on all platforms.
        assert_eq!(play_raw_pcm_wasapi(fmt, &[]), Ok(()));

        // Unaligned payload (frame_bytes = 4) fails before touching OS audio.
        let unaligned = play_raw_pcm_wasapi(fmt, &[0u8; 3]).unwrap_err();
        assert_eq!(unaligned.kind(), ErrorKind::InvalidArgument);

        // Invalid format (0 channels) rejected.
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
