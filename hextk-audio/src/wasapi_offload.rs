//! Module: hextk_audio::wasapi_offload
//! Purpose: Safe cross-platform Windows WASAPI Exclusive Mode and Hardware DSP
//! Offload session controller with event-driven pacing and automatic fallback.
//! Created: 2026-12-26
//! Architecture: Sits above hex_toolkit's Win32 WASAPI ABI descriptors and
//! integrates with hextk_audio::accel global toggles, AudioAccelController,
//! and lock-free AudioAccelTelemetry. All unsafe COM calls stay in hex_toolkit.

#![deny(unsafe_code)]

use crate::accel::{
    AudioAccelController, AudioAccelTelemetry, AudioFallbackReason, WasapiAccelCaps,
    hardware_dsp_offload, sound_acceleration,
};
use hex_toolkit::audio::AudioFormat;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

pub use hex_toolkit::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES, AUDCLNT_E_RAW_MODE_UNSUPPORTED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDCLNT_STREAMOPTIONS_AMBISONICS, AUDCLNT_STREAMOPTIONS_MATCH_FORMAT,
    AUDCLNT_STREAMOPTIONS_NONE, AUDCLNT_STREAMOPTIONS_RAW, AVRT_PRIORITY_CRITICAL,
    AudioClientProperties, AudioStreamCategory, CLSID_MMDEVICE_ENUMERATOR,
    DEFAULT_BUFFER_DURATION_HNS, E_CONSOLE, E_RENDER, Guid, HNS_PER_MILLISECOND, HNS_PER_SECOND,
    IID_IAUDIO_CLIENT, IID_IAUDIO_CLIENT2, IID_IAUDIO_CLIENT3, IID_IAUDIO_RENDER_CLIENT,
    IID_IMMDEVICE_ENUMERATOR, IID_ISIMPLE_AUDIO_VOLUME, WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS,
    WAVE_FORMAT_PCM, WasapiOpenOutcome, WasapiProbeResult, WaveFormatEx,
    align_exclusive_period_hns, build_pcm_wave_format, clamp_offload_duration_hns, frames_to_hns,
    hns_to_frames,
};

/// Maximum target hardware period for exclusive low-latency mode (3 ms in HNS).
pub const WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS: i64 = WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS;

/// Default shared-mode fallback buffer duration (20 ms in HNS).
pub const WASAPI_DEFAULT_SHARED_BUFFER_HNS: i64 = 200_000;

/// Default hardware offload buffer request before endpoint clamping (100 ms in HNS).
pub const WASAPI_DEFAULT_OFFLOAD_BUFFER_HNS: i64 = DEFAULT_BUFFER_DURATION_HNS;

/// Minimum scalar gain accepted by hardware endpoint volume delegation.
pub const WASAPI_MIN_VOLUME: f32 = 0.0;

/// Maximum scalar gain accepted by hardware endpoint volume delegation.
pub const WASAPI_MAX_VOLUME: f32 = 1.0;

/// Operating transport mode for a WASAPI audio render session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WasapiStreamMode {
    #[default]
    Shared,
    ExclusiveEventDriven,
    HardwareOffload,
}

impl WasapiStreamMode {
    pub const fn share_mode_flag(self) -> u32 {
        match self {
            Self::ExclusiveEventDriven => AUDCLNT_SHAREMODE_EXCLUSIVE,
            Self::Shared | Self::HardwareOffload => AUDCLNT_SHAREMODE_SHARED,
        }
    }

    pub const fn is_event_driven(self) -> bool {
        matches!(self, Self::ExclusiveEventDriven | Self::HardwareOffload)
    }

    pub const fn is_hardware_accelerated(self) -> bool {
        !matches!(self, Self::Shared)
    }

    pub const fn is_offload(self) -> bool {
        matches!(self, Self::HardwareOffload)
    }
}

/// Hardware capabilities reported by a WASAPI render endpoint.
/// Period and buffer durations are expressed in 100-nanosecond HNS units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WasapiEndpointCaps {
    pub endpoint_id: String,
    pub exclusive_supported: bool,
    pub hardware_offload_supported: bool,
    pub raw_mode_supported: bool,
    pub default_period_hns: i64,
    pub min_period_hns: i64,
    pub offload_min_duration_hns: i64,
    pub offload_max_duration_hns: i64,
    pub supported_sample_rates: Vec<u32>,
    pub supported_channels: Vec<u8>,
    pub aligned_exclusive_frames: Option<u32>,
}

impl Default for WasapiEndpointCaps {
    fn default() -> Self {
        Self {
            endpoint_id: "default-render".to_owned(),
            exclusive_supported: true,
            hardware_offload_supported: true,
            raw_mode_supported: true,
            default_period_hns: 100_000,
            min_period_hns: 26_667,
            offload_min_duration_hns: 500_000,
            offload_max_duration_hns: 2_000_000,
            supported_sample_rates: vec![44_100, 48_000, 96_000],
            supported_channels: vec![1, 2],
            aligned_exclusive_frames: None,
        }
    }
}

impl WasapiEndpointCaps {
    pub fn supports_format(&self, format: AudioFormat) -> bool {
        let rate_ok = self.supported_sample_rates.is_empty()
            || self.supported_sample_rates.contains(&format.sample_rate);
        let ch_ok = self.supported_channels.is_empty()
            || self.supported_channels.contains(&format.channels);
        rate_ok && ch_ok
    }

    pub fn to_accel_caps(&self) -> WasapiAccelCaps {
        let min_us = (self.min_period_hns.max(0) / 10).min(i64::from(u32::MAX)) as u32;
        WasapiAccelCaps {
            exclusive_supported: self.exclusive_supported,
            hardware_offload_supported: self.hardware_offload_supported,
            min_period_us: min_us,
        }
    }
}

/// Requested stream parameters for opening a WASAPI render session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasapiStreamConfig {
    pub format: AudioFormat,
    pub requested_mode: WasapiStreamMode,
    pub category: AudioStreamCategory,
    pub raw_mode: bool,
    pub target_period_hns: i64,
    pub requested_buffer_hns: i64,
    pub use_mmcss_pro_audio: bool,
}

impl Default for WasapiStreamConfig {
    fn default() -> Self {
        Self::shared(AudioFormat::default())
    }
}

impl WasapiStreamConfig {
    pub const fn shared(format: AudioFormat) -> Self {
        Self {
            format,
            requested_mode: WasapiStreamMode::Shared,
            category: AudioStreamCategory::Media,
            raw_mode: false,
            target_period_hns: WASAPI_DEFAULT_SHARED_BUFFER_HNS,
            requested_buffer_hns: WASAPI_DEFAULT_SHARED_BUFFER_HNS,
            use_mmcss_pro_audio: false,
        }
    }

    pub const fn exclusive_low_latency(format: AudioFormat) -> Self {
        Self {
            format,
            requested_mode: WasapiStreamMode::ExclusiveEventDriven,
            category: AudioStreamCategory::GameEffects,
            raw_mode: true,
            target_period_hns: WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS,
            requested_buffer_hns: WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS,
            use_mmcss_pro_audio: true,
        }
    }

    pub const fn hardware_offload(format: AudioFormat, requested_buffer_hns: i64) -> Self {
        Self {
            format,
            requested_mode: WasapiStreamMode::HardwareOffload,
            category: AudioStreamCategory::Media,
            raw_mode: true,
            target_period_hns: 0,
            requested_buffer_hns,
            use_mmcss_pro_audio: false,
        }
    }

    /// Builds the ABI AudioClientProperties descriptor for active_mode.
    pub const fn client_properties(&self, active_mode: WasapiStreamMode) -> AudioClientProperties {
        let is_offload = matches!(active_mode, WasapiStreamMode::HardwareOffload);
        let options = if self.raw_mode && !matches!(active_mode, WasapiStreamMode::Shared) {
            AUDCLNT_STREAMOPTIONS_RAW
        } else {
            AUDCLNT_STREAMOPTIONS_NONE
        };
        AudioClientProperties::new(is_offload, self.category, options)
    }
}

/// Structured errors returned by a WASAPI backend implementation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WasapiBackendError {
    DeviceInUse,
    UnsupportedFormat,
    EndpointDisconnected,
    BufferSizeNotAligned { aligned_frames: u32 },
    OffloadNotCapable,
    ExclusiveNotAllowed,
    InvalidBufferAlignment,
    BackendUnavailable { hresult: i32 },
}

impl WasapiBackendError {
    pub const fn from_hresult(hr: i32) -> Self {
        match hr {
            AUDCLNT_E_DEVICE_IN_USE => Self::DeviceInUse,
            AUDCLNT_E_UNSUPPORTED_FORMAT => Self::UnsupportedFormat,
            AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED => {
                Self::EndpointDisconnected
            }
            AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => Self::ExclusiveNotAllowed,
            AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE | AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES => {
                Self::OffloadNotCapable
            }
            AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => Self::BufferSizeNotAligned { aligned_frames: 0 },
            other => Self::BackendUnavailable { hresult: other },
        }
    }

    pub const fn to_hresult(self) -> i32 {
        match self {
            Self::DeviceInUse => AUDCLNT_E_DEVICE_IN_USE,
            Self::UnsupportedFormat => AUDCLNT_E_UNSUPPORTED_FORMAT,
            Self::EndpointDisconnected => AUDCLNT_E_DEVICE_INVALIDATED,
            Self::BufferSizeNotAligned { .. } => AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED,
            Self::OffloadNotCapable => AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE,
            Self::ExclusiveNotAllowed => AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
            Self::InvalidBufferAlignment => AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED,
            Self::BackendUnavailable { hresult } => hresult,
        }
    }

    pub const fn fallback_reason(self) -> Option<AudioFallbackReason> {
        match self {
            Self::DeviceInUse | Self::ExclusiveNotAllowed => {
                Some(AudioFallbackReason::ExclusiveDeviceBusy)
            }
            Self::UnsupportedFormat => Some(AudioFallbackReason::UnsupportedHardwareFormat),
            Self::EndpointDisconnected => Some(AudioFallbackReason::EndpointDisconnected),
            Self::OffloadNotCapable => Some(AudioFallbackReason::HardwareOffloadUnavailable),
            Self::BufferSizeNotAligned { .. }
            | Self::InvalidBufferAlignment
            | Self::BackendUnavailable { .. } => None,
        }
    }
}

impl fmt::Display for WasapiBackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::DeviceInUse => f.write_str("wasapi: endpoint already in exclusive use"),
            Self::UnsupportedFormat => f.write_str("wasapi: unsupported hardware audio format"),
            Self::EndpointDisconnected => f.write_str("wasapi: audio endpoint disconnected"),
            Self::BufferSizeNotAligned { aligned_frames } => {
                write!(f, "wasapi: buffer not hardware-aligned (aligned_frames={aligned_frames})")
            }
            Self::OffloadNotCapable => f.write_str("wasapi: endpoint not offload capable"),
            Self::ExclusiveNotAllowed => f.write_str("wasapi: exclusive mode disallowed by policy"),
            Self::InvalidBufferAlignment => {
                f.write_str("wasapi: interleaved pcm slice length not aligned to channel count")
            }
            Self::BackendUnavailable { hresult } => {
                write!(f, "wasapi: backend unavailable (HRESULT=0x{:08x})", hresult as u32)
            }
        }
    }
}

impl std::error::Error for WasapiBackendError {}

/// Active stream descriptor returned by WasapiStreamBackend::open_stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasapiOpenedStream {
    pub mode: WasapiStreamMode,
    pub format: AudioFormat,
    pub period_hns: i64,
    pub buffer_duration_hns: i64,
    pub buffer_frames: u32,
    pub event_driven: bool,
    pub mmcss_pro_audio_active: bool,
    pub client_properties: AudioClientProperties,
}

/// Summary of one rendered audio block from WasapiOffloadSession::pump_block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasapiPumpReport {
    pub frames_rendered: u32,
    pub mode: WasapiStreamMode,
    pub recovered_from_fallback: bool,
    pub event_waited: bool,
}

/// Abstract WASAPI transport backend implemented by native Win32 or deterministic mocks.
pub trait WasapiStreamBackend: Send {
    fn probe_endpoint_caps(&self) -> Result<WasapiEndpointCaps, WasapiBackendError>;

    fn open_stream(
        &mut self,
        mode: WasapiStreamMode,
        format: AudioFormat,
        period_hns: i64,
        buffer_duration_hns: i64,
        properties: AudioClientProperties,
        use_mmcss: bool,
    ) -> Result<WasapiOpenedStream, WasapiBackendError>;

    fn wait_for_event(&mut self, timeout_ms: u32) -> Result<(), WasapiBackendError>;

    fn render_frames(&mut self, pcm_interleaved: &[f32]) -> Result<u32, WasapiBackendError>;

    fn set_hardware_volume(&mut self, level: f32) -> Result<f32, WasapiBackendError>;

    fn set_hardware_mute(&mut self, muted: bool) -> Result<bool, WasapiBackendError>;

    fn close_stream(&mut self);
}

/// Recorded open attempt captured by MockWasapiBackend for deterministic verification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasapiOpenAttempt {
    pub mode: WasapiStreamMode,
    pub period_hns: i64,
    pub buffer_duration_hns: i64,
    pub properties: AudioClientProperties,
    pub use_mmcss: bool,
}

/// Deterministic in-memory WASAPI backend for cross-platform Linux and CI testing.
/// Supports fault injection for exclusive conflicts, alignment retries, and hot-unplug.
#[derive(Clone, Debug)]
pub struct MockWasapiBackend {
    pub caps: WasapiEndpointCaps,
    pub fail_exclusive_with: Option<WasapiBackendError>,
    pub fail_offload_with: Option<WasapiBackendError>,
    pub fail_shared_with: Option<WasapiBackendError>,
    pub simulate_alignment_retry_once: bool,
    pub disconnect_after_renders: Option<u64>,
    pub open_attempts: Vec<WasapiOpenAttempt>,
    pub event_waits: u64,
    pub render_calls: u64,
    pub total_frames_rendered: u64,
    pub hardware_volume: f32,
    pub hardware_muted: bool,
    pub volume_calls: u64,
    pub mute_calls: u64,
    pub close_count: u64,
    pub active_stream: Option<WasapiOpenedStream>,
    alignment_retried: bool,
    disconnect_triggered: bool,
}

impl Default for MockWasapiBackend {
    fn default() -> Self {
        Self::new(WasapiEndpointCaps::default())
    }
}

impl MockWasapiBackend {
    pub fn new(caps: WasapiEndpointCaps) -> Self {
        Self {
            caps,
            fail_exclusive_with: None,
            fail_offload_with: None,
            fail_shared_with: None,
            simulate_alignment_retry_once: false,
            disconnect_after_renders: None,
            open_attempts: Vec::new(),
            event_waits: 0,
            render_calls: 0,
            total_frames_rendered: 0,
            hardware_volume: 1.0,
            hardware_muted: false,
            volume_calls: 0,
            mute_calls: 0,
            close_count: 0,
            active_stream: None,
            alignment_retried: false,
            disconnect_triggered: false,
        }
    }

    /// Simulates a live endpoint hot-unplug on the next wait, render, or volume call.
    pub fn trigger_hot_unplug(&mut self) {
        self.disconnect_after_renders = Some(self.render_calls);
        self.disconnect_triggered = false;
    }

    fn should_disconnect_now(&mut self) -> bool {
        if self.disconnect_triggered {
            return false;
        }
        if let Some(limit) = self.disconnect_after_renders
            && self.render_calls >= limit
        {
            self.disconnect_triggered = true;
            return true;
        }
        false
    }
}

impl WasapiStreamBackend for MockWasapiBackend {
    fn probe_endpoint_caps(&self) -> Result<WasapiEndpointCaps, WasapiBackendError> {
        Ok(self.caps.clone())
    }

    fn open_stream(
        &mut self,
        mode: WasapiStreamMode,
        format: AudioFormat,
        period_hns: i64,
        buffer_duration_hns: i64,
        properties: AudioClientProperties,
        use_mmcss: bool,
    ) -> Result<WasapiOpenedStream, WasapiBackendError> {
        self.open_attempts.push(WasapiOpenAttempt {
            mode,
            period_hns,
            buffer_duration_hns,
            properties,
            use_mmcss,
        });

        match mode {
            WasapiStreamMode::ExclusiveEventDriven => {
                if let Some(err) = self.fail_exclusive_with {
                    return Err(err);
                }
                if !self.caps.exclusive_supported {
                    return Err(WasapiBackendError::ExclusiveNotAllowed);
                }
                if !self.caps.supports_format(format) {
                    return Err(WasapiBackendError::UnsupportedFormat);
                }
                if self.simulate_alignment_retry_once && !self.alignment_retried {
                    self.alignment_retried = true;
                    let aligned_frames = self
                        .caps
                        .aligned_exclusive_frames
                        .unwrap_or_else(|| hns_to_frames(self.caps.min_period_hns, format.sample_rate).max(64));
                    return Err(WasapiBackendError::BufferSizeNotAligned { aligned_frames });
                }
            }
            WasapiStreamMode::HardwareOffload => {
                if let Some(err) = self.fail_offload_with {
                    return Err(err);
                }
                if !self.caps.hardware_offload_supported {
                    return Err(WasapiBackendError::OffloadNotCapable);
                }
                if !self.caps.supports_format(format) {
                    return Err(WasapiBackendError::UnsupportedFormat);
                }
            }
            WasapiStreamMode::Shared => {
                if let Some(err) = self.fail_shared_with {
                    return Err(err);
                }
            }
        }

        let buffer_frames = hns_to_frames(buffer_duration_hns, format.sample_rate).max(1);
        let opened = WasapiOpenedStream {
            mode,
            format,
            period_hns,
            buffer_duration_hns,
            buffer_frames,
            event_driven: mode.is_event_driven(),
            mmcss_pro_audio_active: use_mmcss && matches!(mode, WasapiStreamMode::ExclusiveEventDriven),
            client_properties: properties,
        };
        self.active_stream = Some(opened);
        Ok(opened)
    }

    fn wait_for_event(&mut self, _timeout_ms: u32) -> Result<(), WasapiBackendError> {
        let Some(stream) = self.active_stream else {
            return Err(WasapiBackendError::EndpointDisconnected);
        };
        if stream.mode.is_hardware_accelerated() && self.should_disconnect_now() {
            return Err(WasapiBackendError::EndpointDisconnected);
        }
        self.event_waits += 1;
        Ok(())
    }

    fn render_frames(&mut self, pcm_interleaved: &[f32]) -> Result<u32, WasapiBackendError> {
        let Some(stream) = self.active_stream else {
            return Err(WasapiBackendError::EndpointDisconnected);
        };
        let channels = usize::from(stream.format.channels);
        if channels == 0 || !pcm_interleaved.len().is_multiple_of(channels) {
            return Err(WasapiBackendError::InvalidBufferAlignment);
        }
        if stream.mode.is_hardware_accelerated() && self.should_disconnect_now() {
            return Err(WasapiBackendError::EndpointDisconnected);
        }
        let frames = (pcm_interleaved.len() / channels) as u32;
        self.render_calls += 1;
        self.total_frames_rendered += u64::from(frames);
        Ok(frames)
    }

    fn set_hardware_volume(&mut self, level: f32) -> Result<f32, WasapiBackendError> {
        let clamped = if level.is_finite() {
            level.clamp(WASAPI_MIN_VOLUME, WASAPI_MAX_VOLUME)
        } else {
            WASAPI_MAX_VOLUME
        };
        self.hardware_volume = clamped;
        self.volume_calls += 1;
        Ok(clamped)
    }

    fn set_hardware_mute(&mut self, muted: bool) -> Result<bool, WasapiBackendError> {
        self.hardware_muted = muted;
        self.mute_calls += 1;
        Ok(muted)
    }

    fn close_stream(&mut self) {
        if self.active_stream.take().is_some() {
            self.close_count += 1;
        }
    }
}

fn hardware_offload_allowed(controller: Option<&AudioAccelController>) -> bool {
    if !sound_acceleration() || !hardware_dsp_offload() {
        return false;
    }
    if let Some(ctrl) = controller {
        let cfg = ctrl.config();
        if !cfg.enabled || !cfg.features.hardware_offload {
            return false;
        }
    }
    true
}

/// Safe cross-platform WASAPI Exclusive and Hardware DSP Offload session controller.
/// Honors global acceleration toggles, negotiates low-latency periods and offload
/// buffer limits, delegates endpoint volume/mute, and falls back cleanly to Shared.
pub struct WasapiOffloadSession<B: WasapiStreamBackend> {
    backend: B,
    config: WasapiStreamConfig,
    caps: WasapiEndpointCaps,
    active: WasapiOpenedStream,
    controller: Option<AudioAccelController>,
    telemetry: Arc<AudioAccelTelemetry>,
    fallback_history: Vec<AudioFallbackReason>,
    volume: f32,
    muted: bool,
    events_serviced: u64,
    closed: bool,
}

impl<B: WasapiStreamBackend> WasapiOffloadSession<B> {
    /// Opens a WASAPI render session honoring global toggles, endpoint caps, and fallback.
    /// When sound acceleration or hardware DSP offload is disabled, opens Shared directly.
    pub fn open(
        mut backend: B,
        config: WasapiStreamConfig,
        controller: Option<AudioAccelController>,
    ) -> Result<Self, WasapiBackendError> {
        let telemetry = controller
            .as_ref()
            .map(AudioAccelController::telemetry)
            .unwrap_or_else(|| Arc::new(AudioAccelTelemetry::new()));
        let caps = backend.probe_endpoint_caps()?;
        let mut fallback_history = Vec::new();

        let effective_mode = if hardware_offload_allowed(controller.as_ref()) {
            config.requested_mode
        } else {
            WasapiStreamMode::Shared
        };

        let active = match effective_mode {
            WasapiStreamMode::Shared => open_shared_mode(&mut backend, config)?,
            WasapiStreamMode::ExclusiveEventDriven => open_exclusive_with_fallback(
                &mut backend,
                config,
                &caps,
                controller.as_ref(),
                &telemetry,
                &mut fallback_history,
            )?,
            WasapiStreamMode::HardwareOffload => open_offload_with_fallback(
                &mut backend,
                config,
                &caps,
                controller.as_ref(),
                &telemetry,
                &mut fallback_history,
            )?,
        };

        telemetry.set_offload_active(active.mode.is_offload());
        if let Some(ctrl) = &controller {
            let _ = ctrl.refresh_stats();
        }

        Ok(Self {
            backend,
            config,
            caps,
            active,
            controller,
            telemetry,
            fallback_history,
            volume: WASAPI_MAX_VOLUME,
            muted: false,
            events_serviced: 0,
            closed: false,
        })
    }

    pub const fn active_stream(&self) -> WasapiOpenedStream {
        self.active
    }

    pub const fn mode(&self) -> WasapiStreamMode {
        self.active.mode
    }

    pub const fn config(&self) -> WasapiStreamConfig {
        self.config
    }

    pub fn endpoint_caps(&self) -> &WasapiEndpointCaps {
        &self.caps
    }

    pub const fn negotiated_period_hns(&self) -> i64 {
        self.active.period_hns
    }

    pub const fn negotiated_period_us(&self) -> u32 {
        let us = self.active.period_hns / 10;
        if us <= 0 {
            0
        } else if us > u32::MAX as i64 {
            u32::MAX
        } else {
            us as u32
        }
    }

    pub const fn negotiated_buffer_hns(&self) -> i64 {
        self.active.buffer_duration_hns
    }

    pub const fn volume(&self) -> f32 {
        self.volume
    }

    pub const fn is_muted(&self) -> bool {
        self.muted
    }

    pub const fn events_serviced(&self) -> u64 {
        self.events_serviced
    }

    pub fn fallback_history(&self) -> &[AudioFallbackReason] {
        &self.fallback_history
    }

    pub fn last_fallback_reason(&self) -> Option<AudioFallbackReason> {
        self.fallback_history.last().copied()
    }

    pub fn telemetry(&self) -> Arc<AudioAccelTelemetry> {
        Arc::clone(&self.telemetry)
    }

    pub fn controller(&self) -> Option<&AudioAccelController> {
        self.controller.as_ref()
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Waits on the WASAPI event handle when event-driven and renders one interleaved block.
    /// Automatically recovers to Shared mode if the hardware endpoint hot-unplugs mid-stream.
    pub fn pump_block(
        &mut self,
        pcm_interleaved: &[f32],
        timeout_ms: u32,
    ) -> Result<WasapiPumpReport, WasapiBackendError> {
        let channels = usize::from(self.active.format.channels);
        if channels == 0 || !pcm_interleaved.len().is_multiple_of(channels) {
            return Err(WasapiBackendError::InvalidBufferAlignment);
        }

        let start = Instant::now();
        let mut recovered = false;
        let mut event_waited = false;

        if self.active.event_driven {
            match self.backend.wait_for_event(timeout_ms) {
                Ok(()) => {
                    self.events_serviced += 1;
                    event_waited = true;
                }
                Err(WasapiBackendError::EndpointDisconnected) => {
                    self.recover_to_shared(AudioFallbackReason::EndpointDisconnected)?;
                    recovered = true;
                }
                Err(err) => return Err(err),
            }
        }

        let frames_rendered = match self.backend.render_frames(pcm_interleaved) {
            Ok(frames) => frames,
            Err(WasapiBackendError::EndpointDisconnected) if self.active.mode.is_hardware_accelerated() => {
                self.recover_to_shared(AudioFallbackReason::EndpointDisconnected)?;
                recovered = true;
                self.backend.render_frames(pcm_interleaved)?
            }
            Err(err) => return Err(err),
        };

        let elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.telemetry.record_block(frames_rendered, elapsed_us);
        Ok(WasapiPumpReport {
            frames_rendered,
            mode: self.active.mode,
            recovered_from_fallback: recovered,
            event_waited,
        })
    }

    /// Delegates scalar endpoint volume (clamped to 0.0..=1.0) to ISimpleAudioVolume.
    pub fn set_hardware_volume(&mut self, level: f32) -> Result<f32, WasapiBackendError> {
        let clamped = if level.is_finite() {
            level.clamp(WASAPI_MIN_VOLUME, WASAPI_MAX_VOLUME)
        } else {
            WASAPI_MAX_VOLUME
        };
        let applied = match self.backend.set_hardware_volume(clamped) {
            Ok(v) => v,
            Err(WasapiBackendError::EndpointDisconnected)
                if self.active.mode.is_hardware_accelerated() =>
            {
                self.recover_to_shared(AudioFallbackReason::EndpointDisconnected)?;
                self.backend.set_hardware_volume(clamped)?
            }
            Err(err) => return Err(err),
        };
        self.volume = applied;
        Ok(applied)
    }

    /// Delegates hardware endpoint mute control to ISimpleAudioVolume.
    pub fn set_hardware_mute(&mut self, muted: bool) -> Result<bool, WasapiBackendError> {
        let applied = match self.backend.set_hardware_mute(muted) {
            Ok(m) => m,
            Err(WasapiBackendError::EndpointDisconnected)
                if self.active.mode.is_hardware_accelerated() =>
            {
                self.recover_to_shared(AudioFallbackReason::EndpointDisconnected)?;
                self.backend.set_hardware_mute(muted)?
            }
            Err(err) => return Err(err),
        };
        self.muted = applied;
        Ok(applied)
    }

    /// Closes the active stream cleanly and marks hardware offload inactive in telemetry.
    pub fn close(&mut self) {
        if !self.closed {
            self.backend.close_stream();
            self.telemetry.set_offload_active(false);
            self.closed = true;
        }
    }

    fn recover_to_shared(&mut self, reason: AudioFallbackReason) -> Result<(), WasapiBackendError> {
        self.backend.close_stream();
        record_fallback_transition(
            reason,
            self.controller.as_ref(),
            &self.telemetry,
            &mut self.fallback_history,
        );
        self.active = open_shared_mode(&mut self.backend, self.config)?;
        self.telemetry.set_offload_active(false);
        let _ = self.backend.set_hardware_volume(self.volume);
        let _ = self.backend.set_hardware_mute(self.muted);
        Ok(())
    }
}

impl<B: WasapiStreamBackend> Drop for WasapiOffloadSession<B> {
    fn drop(&mut self) {
        self.close();
    }
}

fn record_fallback_transition(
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

fn open_shared_mode<B: WasapiStreamBackend>(
    backend: &mut B,
    config: WasapiStreamConfig,
) -> Result<WasapiOpenedStream, WasapiBackendError> {
    let buffer_hns = if config.requested_buffer_hns > 0 {
        config.requested_buffer_hns.max(WASAPI_DEFAULT_SHARED_BUFFER_HNS)
    } else {
        WASAPI_DEFAULT_SHARED_BUFFER_HNS
    };
    let props = config.client_properties(WasapiStreamMode::Shared);
    backend.open_stream(
        WasapiStreamMode::Shared,
        config.format,
        buffer_hns,
        buffer_hns,
        props,
        false,
    )
}

fn negotiate_exclusive_period_hns(config: WasapiStreamConfig, caps: &WasapiEndpointCaps) -> i64 {
    let capped_target = if config.target_period_hns > 0 {
        config.target_period_hns.min(WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS)
    } else {
        WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS
    };
    align_exclusive_period_hns(capped_target, caps.min_period_hns, caps.default_period_hns)
}

fn open_exclusive_with_fallback<B: WasapiStreamBackend>(
    backend: &mut B,
    config: WasapiStreamConfig,
    caps: &WasapiEndpointCaps,
    controller: Option<&AudioAccelController>,
    telemetry: &AudioAccelTelemetry,
    fallback_history: &mut Vec<AudioFallbackReason>,
) -> Result<WasapiOpenedStream, WasapiBackendError> {
    if !caps.exclusive_supported {
        record_fallback_transition(
            AudioFallbackReason::HardwareOffloadUnavailable,
            controller,
            telemetry,
            fallback_history,
        );
        return open_shared_mode(backend, config);
    }

    let period_hns = negotiate_exclusive_period_hns(config, caps);
    let props = config.client_properties(WasapiStreamMode::ExclusiveEventDriven);

    let first_attempt = backend.open_stream(
        WasapiStreamMode::ExclusiveEventDriven,
        config.format,
        period_hns,
        period_hns,
        props,
        config.use_mmcss_pro_audio,
    );

    let final_attempt = match first_attempt {
        Ok(stream) => Ok(stream),
        Err(WasapiBackendError::BufferSizeNotAligned { aligned_frames }) if aligned_frames > 0 => {
            let aligned_hns = frames_to_hns(aligned_frames, config.format.sample_rate);
            backend.open_stream(
                WasapiStreamMode::ExclusiveEventDriven,
                config.format,
                aligned_hns,
                aligned_hns,
                props,
                config.use_mmcss_pro_audio,
            )
        }
        Err(other) => Err(other),
    };

    match final_attempt {
        Ok(stream) => Ok(stream),
        Err(err) => {
            let reason = err
                .fallback_reason()
                .unwrap_or(AudioFallbackReason::HardwareOffloadUnavailable);
            record_fallback_transition(reason, controller, telemetry, fallback_history);
            open_shared_mode(backend, config)
        }
    }
}

fn open_offload_with_fallback<B: WasapiStreamBackend>(
    backend: &mut B,
    config: WasapiStreamConfig,
    caps: &WasapiEndpointCaps,
    controller: Option<&AudioAccelController>,
    telemetry: &AudioAccelTelemetry,
    fallback_history: &mut Vec<AudioFallbackReason>,
) -> Result<WasapiOpenedStream, WasapiBackendError> {
    if !caps.hardware_offload_supported {
        record_fallback_transition(
            AudioFallbackReason::HardwareOffloadUnavailable,
            controller,
            telemetry,
            fallback_history,
        );
        return open_shared_mode(backend, config);
    }

    let clamped_hns = clamp_offload_duration_hns(
        config.requested_buffer_hns,
        caps.offload_min_duration_hns,
        caps.offload_max_duration_hns,
    );
    let props = config.client_properties(WasapiStreamMode::HardwareOffload);

    match backend.open_stream(
        WasapiStreamMode::HardwareOffload,
        config.format,
        clamped_hns,
        clamped_hns,
        props,
        false,
    ) {
        Ok(stream) => Ok(stream),
        Err(err) => {
            let reason = err
                .fallback_reason()
                .unwrap_or(AudioFallbackReason::HardwareOffloadUnavailable);
            record_fallback_transition(reason, controller, telemetry, fallback_history);
            open_shared_mode(backend, config)
        }
    }
}
