//! Module: hextk_audio::accel
//! Purpose: Runtime capability discovery, unified sound acceleration policy,
//! deterministic fallback planning, parity validation, and lock-free RT telemetry.
//! Created: 2026-12-26
//! Architecture: Pure safe Rust control plane shared by SIMD, WASAPI offload,
//! ALSA compress/SOF, Vulkan Compute, and 3D spatial backends. Hot-path telemetry
//! uses fixed-size atomics with zero heap allocations or mutex locks.

#![deny(unsafe_code)]

use hex_toolkit::gpu::probe_vulkan_audio_compute_caps;
use hex_toolkit::observable::Observable;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Instant;

/// Default maximum RMS deviation allowed between SIMD kernels and the scalar reference.
pub const DEFAULT_SIMD_MAX_RMS_DRIFT: f32 = 1e-6;

/// Default maximum RMS deviation allowed between Vulkan Compute shaders and CPU reference.
pub const DEFAULT_GPU_MAX_RMS_DRIFT: f32 = 1e-5;

/// Default voice threshold above which Auto policy promotes mixing to Vulkan Compute.
pub const DEFAULT_GPU_COMPUTE_VOICE_THRESHOLD: u32 = 64;

/// Fixed ring capacity for zero-allocation real-time DSP block latency samples.
pub const ACCEL_LATENCY_WINDOW: usize = 64;

/// CPU SIMD instruction set selected for software DSP kernels.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum SimdIsa {
    #[default]
    Scalar,
    X86Sse42,
    X86Avx2Fma,
    Aarch64Neon,
}

impl SimdIsa {
    /// Detects the highest supported audio DSP SIMD tier on the current host CPU.
    pub fn detect_host() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                return Self::X86Avx2Fma;
            }
            if std::arch::is_x86_feature_detected!("sse4.2") {
                return Self::X86Sse42;
            }
            return Self::Scalar;
        }
        #[cfg(target_arch = "aarch64")]
        {
            if std::arch::is_aarch64_feature_detected!("neon") {
                return Self::Aarch64Neon;
            }
            return Self::Scalar;
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
        {
            Self::Scalar
        }
    }

    pub const fn lane_width_f32(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::X86Sse42 | Self::Aarch64Neon => 4,
            Self::X86Avx2Fma => 8,
        }
    }

    pub const fn is_simd(self) -> bool {
        !matches!(self, Self::Scalar)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::X86Sse42 => "x86-sse4.2",
            Self::X86Avx2Fma => "x86-avx2-fma",
            Self::Aarch64Neon => "aarch64-neon",
        }
    }
}

impl fmt::Display for SimdIsa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Probed Vulkan compute capability for GPU audio DSP (SA06).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VulkanAudioComputeCaps {
    pub available: bool,
    pub hardware_gpu: bool,
    pub device_name: Option<String>,
    pub dedicated_compute_queue: bool,
    pub subgroup_size: u32,
    pub max_workgroup_invocations: u32,
}

impl VulkanAudioComputeCaps {
    pub const fn is_hardware_compute_ready(&self) -> bool {
        self.available && self.hardware_gpu
    }
}

/// Probed Linux ALSA compress offload and Intel SOF/ASoC DSP capability (SA05).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AlsaCompressCaps {
    pub compress_nodes: Vec<String>,
    pub sof_dsp_cards: Vec<String>,
}

impl AlsaCompressCaps {
    pub fn available(&self) -> bool {
        !self.compress_nodes.is_empty()
    }

    pub fn has_sof_dsp(&self) -> bool {
        !self.sof_dsp_cards.is_empty()
    }
}

/// Probed Windows WASAPI exclusive and hardware offload capability (SA04).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WasapiAccelCaps {
    pub exclusive_supported: bool,
    pub hardware_offload_supported: bool,
    pub min_period_us: u32,
}

/// Probed 3D spatial audio backend availability (SA07).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpatialAudioCaps {
    pub builtin_hrtf: bool,
    pub openal_library_found: bool,
    pub windows_spatial_audio: bool,
}

impl Default for SpatialAudioCaps {
    fn default() -> Self {
        Self {
            builtin_hrtf: true,
            openal_library_found: false,
            windows_spatial_audio: false,
        }
    }
}

/// Full hardware and ISA capability snapshot used to resolve an acceleration plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioAccelCapabilities {
    pub simd: SimdIsa,
    pub vulkan_compute: VulkanAudioComputeCaps,
    pub alsa_compress: AlsaCompressCaps,
    pub wasapi: WasapiAccelCaps,
    pub spatial: SpatialAudioCaps,
    pub probe_duration_us: u64,
}

impl Default for AudioAccelCapabilities {
    fn default() -> Self {
        Self {
            simd: SimdIsa::Scalar,
            vulkan_compute: VulkanAudioComputeCaps::default(),
            alsa_compress: AlsaCompressCaps::default(),
            wasapi: WasapiAccelCaps::default(),
            spatial: SpatialAudioCaps::default(),
            probe_duration_us: 0,
        }
    }
}

static CACHED_CAPS: OnceLock<AudioAccelCapabilities> = OnceLock::new();

impl AudioAccelCapabilities {
    /// Returns the cached host capability snapshot, probing once on first call.
    pub fn probe() -> Self {
        CACHED_CAPS.get_or_init(Self::probe_uncached).clone()
    }

    /// Probes host CPU, OS audio offload nodes, spatial libraries, and Vulkan compute freshly.
    pub fn probe_uncached() -> Self {
        Self::probe_with_options(true)
    }

    /// Fast probe skipping Vulkan loader initialization (completes well under 2 ms).
    pub fn probe_fast() -> Self {
        Self::probe_with_options(false)
    }

    fn probe_with_options(include_vulkan: bool) -> Self {
        let start = Instant::now();
        let simd = SimdIsa::detect_host();
        let alsa_compress = probe_alsa_compress_caps();
        let wasapi = probe_wasapi_caps();
        let spatial = probe_spatial_caps();
        let vulkan_compute = if include_vulkan {
            probe_vulkan_audio_caps()
        } else {
            VulkanAudioComputeCaps::default()
        };
        let probe_duration_us = start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
        Self {
            simd,
            vulkan_compute,
            alsa_compress,
            wasapi,
            spatial,
            probe_duration_us,
        }
    }
}

fn probe_vulkan_audio_caps() -> VulkanAudioComputeCaps {
    if std::env::var_os("HEXTK_AUDIO_NO_GPU").is_some() {
        return VulkanAudioComputeCaps::default();
    }
    let probed = probe_vulkan_audio_compute_caps();
    if !probed.available {
        return VulkanAudioComputeCaps::default();
    }
    let subgroup_size = if probed.subgroup_size > 0 {
        probed.subgroup_size
    } else if probed.hardware_gpu {
        32
    } else {
        0
    };
    VulkanAudioComputeCaps {
        available: true,
        hardware_gpu: probed.hardware_gpu,
        device_name: probed.device_name,
        dedicated_compute_queue: probed.dedicated_compute_queue,
        subgroup_size,
        max_workgroup_invocations: probed.max_workgroup_invocations,
    }
}

fn probe_alsa_compress_caps() -> AlsaCompressCaps {
    #[cfg(target_os = "linux")]
    {
        probe_alsa_compress_in_paths(Path::new("/dev/snd"), Path::new("/sys/class/sound"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        AlsaCompressCaps::default()
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn probe_alsa_compress_in_paths(dev_snd: &Path, sys_sound: &Path) -> AlsaCompressCaps {
    crate::compress_offload::discover_sof_dsp_topology_in(dev_snd, sys_sound, None)
        .to_alsa_compress_caps()
}

fn probe_wasapi_caps() -> WasapiAccelCaps {
    #[cfg(target_os = "windows")]
    {
        let probed = hex_toolkit::probe_wasapi_offload_caps();
        let min_period_us = if probed.min_period_hns > 0 {
            (probed.min_period_hns / 10).min(i64::from(u32::MAX)) as u32
        } else {
            3_000
        };
        WasapiAccelCaps {
            exclusive_supported: probed.exclusive_supported,
            hardware_offload_supported: probed.hardware_offload_supported,
            min_period_us,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        WasapiAccelCaps::default()
    }
}

fn probe_spatial_caps() -> SpatialAudioCaps {
    #[cfg(target_os = "linux")]
    let openal_library_found = [
        "/usr/lib/x86_64-linux-gnu/libopenal.so.1",
        "/usr/lib/aarch64-linux-gnu/libopenal.so.1",
        "/usr/lib64/libopenal.so.1",
        "/usr/lib/libopenal.so.1",
    ]
    .iter()
    .any(|p| Path::new(p).exists());

    #[cfg(target_os = "windows")]
    let openal_library_found = std::env::var_os("SystemRoot")
        .map(|root| Path::new(&root).join("System32").join("OpenAL32.dll").exists())
        .unwrap_or(false);

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let openal_library_found = false;

    #[cfg(target_os = "windows")]
    let windows_spatial_audio = hex_toolkit::probe_windows_spatial_audio_caps().available;
    #[cfg(not(target_os = "windows"))]
    let windows_spatial_audio = false;

    SpatialAudioCaps {
        builtin_hrtf: true,
        openal_library_found,
        windows_spatial_audio,
    }
}

/// Per-feature enable flags for sound acceleration.
/// Disabling master sound acceleration preserves these per-feature preferences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioAccelFeatures {
    pub simd: bool,
    pub gpu_compute: bool,
    pub hardware_offload: bool,
    pub spatial_hardware: bool,
}

impl Default for AudioAccelFeatures {
    fn default() -> Self {
        Self::all_enabled()
    }
}

impl AudioAccelFeatures {
    pub const fn all_enabled() -> Self {
        Self {
            simd: true,
            gpu_compute: true,
            hardware_offload: true,
            spatial_hardware: true,
        }
    }

    pub const fn all_disabled() -> Self {
        Self {
            simd: false,
            gpu_compute: false,
            hardware_offload: false,
            spatial_hardware: false,
        }
    }
}

/// Transparent user-facing sound acceleration configuration.
/// Enabled by default with Auto policy so applications get hardware/SIMD acceleration
/// automatically without manual backend plumbing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioAccelConfig {
    pub enabled: bool,
    pub policy: AudioAccelPolicy,
    pub features: AudioAccelFeatures,
}

impl Default for AudioAccelConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            policy: AudioAccelPolicy::Auto,
            features: AudioAccelFeatures::all_enabled(),
        }
    }
}

impl AudioAccelConfig {
    /// Returns a capability view masked by this config's master switch and feature toggles.
    pub fn apply_to_capabilities(&self, caps: &AudioAccelCapabilities) -> AudioAccelCapabilities {
        if !self.enabled {
            return AudioAccelCapabilities {
                simd: SimdIsa::Scalar,
                vulkan_compute: VulkanAudioComputeCaps::default(),
                alsa_compress: AlsaCompressCaps::default(),
                wasapi: WasapiAccelCaps::default(),
                spatial: SpatialAudioCaps {
                    builtin_hrtf: caps.spatial.builtin_hrtf,
                    openal_library_found: false,
                    windows_spatial_audio: false,
                },
                probe_duration_us: caps.probe_duration_us,
            };
        }
        let mut masked = caps.clone();
        if !self.features.simd {
            masked.simd = SimdIsa::Scalar;
        }
        if !self.features.gpu_compute {
            masked.vulkan_compute = VulkanAudioComputeCaps::default();
        }
        if !self.features.hardware_offload {
            masked.alsa_compress = AlsaCompressCaps::default();
            masked.wasapi = WasapiAccelCaps::default();
        }
        if !self.features.spatial_hardware {
            masked.spatial.openal_library_found = false;
            masked.spatial.windows_spatial_audio = false;
        }
        masked
    }

    /// Resolves an AudioAccelPlan respecting both master enablement and per-feature toggles.
    pub fn resolve(
        &self,
        caps: &AudioAccelCapabilities,
        workload: &AudioWorkloadHint,
    ) -> AudioAccelPlan {
        if !self.enabled {
            return resolve_accel_plan(AudioAccelPolicy::ScalarReference, caps, workload);
        }
        let masked = self.apply_to_capabilities(caps);
        resolve_accel_plan(self.policy, &masked, workload)
    }
}

struct GlobalSoundAccelState {
    config: RwLock<AudioAccelConfig>,
    observable: Observable<AudioAccelConfig>,
}

static GLOBAL_SOUND_ACCEL: OnceLock<GlobalSoundAccelState> = OnceLock::new();

fn global_state() -> &'static GlobalSoundAccelState {
    GLOBAL_SOUND_ACCEL.get_or_init(|| {
        let initial = AudioAccelConfig::default();
        GlobalSoundAccelState {
            config: RwLock::new(initial),
            observable: Observable::new(initial),
        }
    })
}

fn update_global_config(edit: impl FnOnce(&mut AudioAccelConfig)) -> AudioAccelConfig {
    let state = global_state();
    let updated = {
        let mut guard = state.config.write().unwrap_or_else(|e| e.into_inner());
        edit(&mut guard);
        *guard
    };
    state.observable.set(updated);
    updated
}

/// Returns whether global sound acceleration is enabled (true by default).
pub fn sound_acceleration() -> bool {
    sound_acceleration_config().enabled
}

/// Enables or disables global sound acceleration while preserving per-feature flags.
pub fn set_sound_acceleration(enabled: bool) {
    let _ = update_global_config(|cfg| cfg.enabled = enabled);
}

/// Flips global sound acceleration on/off and returns the new enabled state.
pub fn toggle_sound_acceleration() -> bool {
    update_global_config(|cfg| cfg.enabled = !cfg.enabled).enabled
}

/// Returns the current global sound acceleration configuration.
pub fn sound_acceleration_config() -> AudioAccelConfig {
    *global_state()
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
}

/// Replaces the entire global sound acceleration configuration.
pub fn set_sound_acceleration_config(config: AudioAccelConfig) {
    let _ = update_global_config(|cfg| *cfg = config);
}

/// Resets global sound acceleration back to transparent defaults (Auto, all features on).
pub fn reset_sound_acceleration() {
    set_sound_acceleration_config(AudioAccelConfig::default());
}

/// Reactive observable of the global sound acceleration configuration for UI toggles.
pub fn sound_acceleration_observable() -> Observable<AudioAccelConfig> {
    global_state().observable.clone()
}

/// Returns whether explicit CPU SIMD DSP kernels are globally enabled.
pub fn simd_acceleration() -> bool {
    let cfg = sound_acceleration_config();
    cfg.enabled && cfg.features.simd
}

/// Enables or disables explicit CPU SIMD DSP kernels globally.
pub fn set_simd_acceleration(enabled: bool) {
    let _ = update_global_config(|cfg| cfg.features.simd = enabled);
}

/// Returns whether Vulkan Compute audio processing is globally enabled.
pub fn gpu_audio_acceleration() -> bool {
    let cfg = sound_acceleration_config();
    cfg.enabled && cfg.features.gpu_compute
}

/// Enables or disables Vulkan Compute audio processing globally.
pub fn set_gpu_audio_acceleration(enabled: bool) {
    let _ = update_global_config(|cfg| cfg.features.gpu_compute = enabled);
}

/// Returns whether OS hardware DSP offload (WASAPI exclusive/offload, ALSA compress/SOF) is enabled.
pub fn hardware_dsp_offload() -> bool {
    let cfg = sound_acceleration_config();
    cfg.enabled && cfg.features.hardware_offload
}

/// Enables or disables OS hardware DSP offload globally.
pub fn set_hardware_dsp_offload(enabled: bool) {
    let _ = update_global_config(|cfg| cfg.features.hardware_offload = enabled);
}

/// Returns whether hardware/OpenAL/Windows 3D spatial backends are globally enabled.
pub fn spatial_hardware_acceleration() -> bool {
    let cfg = sound_acceleration_config();
    cfg.enabled && cfg.features.spatial_hardware
}

/// Enables or disables hardware/OpenAL/Windows 3D spatial backends globally.
pub fn set_spatial_hardware_acceleration(enabled: bool) {
    let _ = update_global_config(|cfg| cfg.features.spatial_hardware = enabled);
}

/// Sets the global sound acceleration policy (Auto, PreferHardwareOffload, etc.).
pub fn set_sound_acceleration_policy(policy: AudioAccelPolicy) {
    let _ = update_global_config(|cfg| cfg.policy = policy);
}

/// Resolves an acceleration plan automatically using the current global config and cached probe.
pub fn resolve_global_accel_plan(workload: &AudioWorkloadHint) -> AudioAccelPlan {
    let cfg = sound_acceleration_config();
    let caps = AudioAccelCapabilities::probe();
    cfg.resolve(&caps, workload)
}

/// Caller-selected sound acceleration preference policy.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AudioAccelPolicy {
    #[default]
    Auto,
    PreferHardwareOffload,
    PreferGpuCompute,
    CpuSimdOnly,
    ScalarReference,
}

/// Workload description guiding backend selection under Auto and GPU policies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioWorkloadHint {
    pub voice_count: u32,
    pub channels: u8,
    pub block_frames: u32,
    pub sample_rate: u32,
    pub convolution_reverb: bool,
    pub spatial_3d: bool,
    pub compressed_passthrough: bool,
    pub ultra_low_latency: bool,
}

impl Default for AudioWorkloadHint {
    fn default() -> Self {
        Self {
            voice_count: 8,
            channels: 2,
            block_frames: 256,
            sample_rate: 48_000,
            convolution_reverb: false,
            spatial_3d: false,
            compressed_passthrough: false,
            ultra_low_latency: false,
        }
    }
}

impl AudioWorkloadHint {
    pub const fn benefits_from_gpu_compute(&self) -> bool {
        self.convolution_reverb || self.voice_count >= DEFAULT_GPU_COMPUTE_VOICE_THRESHOLD
    }
}

/// Selected DSP execution tier for mixing, ramping, resampling, and convolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioDspBackend {
    Scalar,
    CpuSimd(SimdIsa),
    VulkanCompute,
}

impl AudioDspBackend {
    pub const fn max_rms_drift(self) -> f32 {
        match self {
            Self::Scalar => 0.0,
            Self::CpuSimd(_) => DEFAULT_SIMD_MAX_RMS_DRIFT,
            Self::VulkanCompute => DEFAULT_GPU_MAX_RMS_DRIFT,
        }
    }
}

/// Selected hardware output transport mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioOutputMode {
    StandardShared,
    AlsaMmapDirect,
    AlsaCompressOffload,
    WasapiExclusive,
    WasapiHardwareOffload,
}

/// Selected 3D spatialization backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioSpatialBackend {
    Disabled,
    BuiltinHrtf,
    OpenAlDynamic,
    WindowsSpatialAudio,
}

/// Structured reason recorded whenever execution falls back from a preferred tier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioFallbackReason {
    VulkanComputeUnavailable,
    HardwareOffloadUnavailable,
    GpuDeadlineExceeded,
    GpuDeviceLost,
    ExclusiveDeviceBusy,
    UnsupportedHardwareFormat,
    EndpointDisconnected,
    SpatialBackendUnavailable,
}

/// Deterministic resolved acceleration plan for one audio session or mixer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioAccelPlan {
    pub requested: AudioAccelPolicy,
    pub dsp: AudioDspBackend,
    pub output: AudioOutputMode,
    pub spatial: AudioSpatialBackend,
    pub fallback_reason: Option<AudioFallbackReason>,
    pub max_rms_drift: f32,
}

fn best_cpu_dsp(caps: &AudioAccelCapabilities) -> AudioDspBackend {
    if caps.simd.is_simd() {
        AudioDspBackend::CpuSimd(caps.simd)
    } else {
        AudioDspBackend::Scalar
    }
}

fn select_spatial(
    policy: AudioAccelPolicy,
    caps: &AudioAccelCapabilities,
    workload: &AudioWorkloadHint,
) -> AudioSpatialBackend {
    if !workload.spatial_3d {
        return AudioSpatialBackend::Disabled;
    }
    match policy {
        AudioAccelPolicy::ScalarReference | AudioAccelPolicy::CpuSimdOnly => {
            AudioSpatialBackend::BuiltinHrtf
        }
        AudioAccelPolicy::PreferGpuCompute => AudioSpatialBackend::BuiltinHrtf,
        AudioAccelPolicy::Auto | AudioAccelPolicy::PreferHardwareOffload => {
            if caps.spatial.windows_spatial_audio {
                AudioSpatialBackend::WindowsSpatialAudio
            } else if caps.spatial.openal_library_found {
                AudioSpatialBackend::OpenAlDynamic
            } else {
                AudioSpatialBackend::BuiltinHrtf
            }
        }
    }
}

/// Resolves an AudioAccelPlan purely from policy, probed capabilities, and workload hints.
pub fn resolve_accel_plan(
    policy: AudioAccelPolicy,
    caps: &AudioAccelCapabilities,
    workload: &AudioWorkloadHint,
) -> AudioAccelPlan {
    let mut fallback_reason = None;

    let dsp = match policy {
        AudioAccelPolicy::ScalarReference => AudioDspBackend::Scalar,
        AudioAccelPolicy::CpuSimdOnly => best_cpu_dsp(caps),
        AudioAccelPolicy::PreferGpuCompute => {
            if caps.vulkan_compute.is_hardware_compute_ready() {
                AudioDspBackend::VulkanCompute
            } else {
                fallback_reason = Some(AudioFallbackReason::VulkanComputeUnavailable);
                best_cpu_dsp(caps)
            }
        }
        AudioAccelPolicy::PreferHardwareOffload => best_cpu_dsp(caps),
        AudioAccelPolicy::Auto => {
            if workload.benefits_from_gpu_compute()
                && caps.vulkan_compute.is_hardware_compute_ready()
            {
                AudioDspBackend::VulkanCompute
            } else {
                best_cpu_dsp(caps)
            }
        }
    };

    let output = match policy {
        AudioAccelPolicy::ScalarReference | AudioAccelPolicy::CpuSimdOnly => {
            AudioOutputMode::StandardShared
        }
        AudioAccelPolicy::PreferHardwareOffload => {
            if workload.ultra_low_latency && caps.wasapi.exclusive_supported {
                AudioOutputMode::WasapiExclusive
            } else if caps.wasapi.hardware_offload_supported {
                AudioOutputMode::WasapiHardwareOffload
            } else if caps.alsa_compress.available() {
                AudioOutputMode::AlsaCompressOffload
            } else if caps.wasapi.exclusive_supported {
                AudioOutputMode::WasapiExclusive
            } else {
                if fallback_reason.is_none() {
                    fallback_reason = Some(AudioFallbackReason::HardwareOffloadUnavailable);
                }
                AudioOutputMode::StandardShared
            }
        }
        AudioAccelPolicy::Auto | AudioAccelPolicy::PreferGpuCompute => {
            if workload.compressed_passthrough && caps.alsa_compress.available() {
                AudioOutputMode::AlsaCompressOffload
            } else if workload.ultra_low_latency && caps.wasapi.exclusive_supported {
                AudioOutputMode::WasapiExclusive
            } else if workload.compressed_passthrough && caps.wasapi.hardware_offload_supported {
                AudioOutputMode::WasapiHardwareOffload
            } else if workload.ultra_low_latency {
                AudioOutputMode::AlsaMmapDirect
            } else {
                AudioOutputMode::StandardShared
            }
        }
    };

    let spatial = select_spatial(policy, caps, workload);

    AudioAccelPlan {
        requested: policy,
        dsp,
        output,
        spatial,
        fallback_reason,
        max_rms_drift: dsp.max_rms_drift(),
    }
}

/// Result of comparing an accelerated DSP buffer against the scalar reference buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioParityReport {
    pub samples_compared: usize,
    pub rms_error: f64,
    pub max_abs_error: f64,
}

/// Failure modes reported by verify_rms_drift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioParityError {
    LengthMismatch { expected: usize, actual: usize },
    NonFiniteSample { index: usize },
    DriftExceeded { rms_error: f64, max_allowed: f64 },
}

impl fmt::Display for AudioParityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::LengthMismatch { expected, actual } => {
                write!(f, "audio parity length mismatch: expected {expected}, got {actual}")
            }
            Self::NonFiniteSample { index } => {
                write!(f, "audio parity non-finite sample at index {index}")
            }
            Self::DriftExceeded {
                rms_error,
                max_allowed,
            } => write!(
                f,
                "audio parity RMS error {rms_error:.3e} exceeded limit {max_allowed:.3e}"
            ),
        }
    }
}

impl std::error::Error for AudioParityError {}

/// Validates that an accelerated DSP output stays finite and within max_rms_drift of reference.
pub fn verify_rms_drift(
    reference: &[f32],
    candidate: &[f32],
    max_rms_drift: f32,
) -> Result<AudioParityReport, AudioParityError> {
    if reference.len() != candidate.len() {
        return Err(AudioParityError::LengthMismatch {
            expected: reference.len(),
            actual: candidate.len(),
        });
    }
    if reference.is_empty() {
        return Ok(AudioParityReport {
            samples_compared: 0,
            rms_error: 0.0,
            max_abs_error: 0.0,
        });
    }
    let mut sum_sq = 0.0f64;
    let mut max_abs = 0.0f64;
    for (index, (&r, &c)) in reference.iter().zip(candidate.iter()).enumerate() {
        if !r.is_finite() || !c.is_finite() {
            return Err(AudioParityError::NonFiniteSample { index });
        }
        let diff = (f64::from(r) - f64::from(c)).abs();
        sum_sq += diff * diff;
        if diff > max_abs {
            max_abs = diff;
        }
    }
    let rms_error = (sum_sq / reference.len() as f64).sqrt();
    let max_allowed = f64::from(max_rms_drift.max(0.0));
    if rms_error > max_allowed {
        return Err(AudioParityError::DriftExceeded {
            rms_error,
            max_allowed,
        });
    }
    Ok(AudioParityReport {
        samples_compared: reference.len(),
        rms_error,
        max_abs_error: max_abs,
    })
}

/// Lock-free, zero-allocation telemetry counters safe to update on real-time audio threads.
pub struct AudioAccelTelemetry {
    blocks_processed: AtomicU64,
    frames_processed: AtomicU64,
    xruns: AtomicU64,
    fallback_transitions: AtomicU64,
    gpu_deadline_misses: AtomicU64,
    offload_active: AtomicBool,
    latency_cursor: AtomicUsize,
    latency_samples_us: [AtomicU32; ACCEL_LATENCY_WINDOW],
}

impl Default for AudioAccelTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioAccelTelemetry {
    pub fn new() -> Self {
        Self {
            blocks_processed: AtomicU64::new(0),
            frames_processed: AtomicU64::new(0),
            xruns: AtomicU64::new(0),
            fallback_transitions: AtomicU64::new(0),
            gpu_deadline_misses: AtomicU64::new(0),
            offload_active: AtomicBool::new(false),
            latency_cursor: AtomicUsize::new(0),
            latency_samples_us: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    /// Records one completed DSP block on the real-time thread with zero allocations.
    pub fn record_block(&self, frames: u32, dsp_us: u32) {
        self.blocks_processed.fetch_add(1, Ordering::Relaxed);
        self.frames_processed
            .fetch_add(u64::from(frames), Ordering::Relaxed);
        let slot = self.latency_cursor.fetch_add(1, Ordering::Relaxed) % ACCEL_LATENCY_WINDOW;
        self.latency_samples_us[slot].store(dsp_us, Ordering::Relaxed);
    }

    pub fn record_xrun(&self) {
        self.xruns.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_fallback(&self) {
        self.fallback_transitions.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_gpu_deadline_miss(&self) {
        self.gpu_deadline_misses.fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_offload_active(&self, active: bool) {
        self.offload_active.store(active, Ordering::Release);
    }

    /// Computes a consistent diagnostics snapshot on a non-RT control or UI thread.
    pub fn snapshot(&self) -> AudioAccelStats {
        let blocks = self.blocks_processed.load(Ordering::Acquire);
        let count = (blocks as usize).min(ACCEL_LATENCY_WINDOW);
        let mut samples = [0u32; ACCEL_LATENCY_WINDOW];
        for (dst, src) in samples.iter_mut().zip(self.latency_samples_us.iter()).take(count) {
            *dst = src.load(Ordering::Relaxed);
        }
        let slice = &mut samples[..count];
        slice.sort_unstable();
        let (p50_us, p99_us, max_us) = if count == 0 {
            (0, 0, 0)
        } else {
            let p50_idx = (count - 1) / 2;
            let p99_idx = ((count - 1) * 99) / 100;
            (slice[p50_idx], slice[p99_idx], slice[count - 1])
        };
        AudioAccelStats {
            blocks_processed: blocks,
            frames_processed: self.frames_processed.load(Ordering::Relaxed),
            xruns: self.xruns.load(Ordering::Relaxed),
            fallback_transitions: self.fallback_transitions.load(Ordering::Relaxed),
            gpu_deadline_misses: self.gpu_deadline_misses.load(Ordering::Relaxed),
            offload_active: self.offload_active.load(Ordering::Acquire),
            dsp_p50_us: p50_us,
            dsp_p99_us: p99_us,
            dsp_max_us: max_us,
        }
    }
}

/// Immutable telemetry summary safe to display in UI diagnostics panels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AudioAccelStats {
    pub blocks_processed: u64,
    pub frames_processed: u64,
    pub xruns: u64,
    pub fallback_transitions: u64,
    pub gpu_deadline_misses: u64,
    pub offload_active: bool,
    pub dsp_p50_us: u32,
    pub dsp_p99_us: u32,
    pub dsp_max_us: u32,
}

/// Live status published through Observable for reactive HexTk UI binding.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioAccelStatus {
    pub plan: AudioAccelPlan,
    pub stats: AudioAccelStats,
}

struct AccelControllerInner {
    capabilities: AudioAccelCapabilities,
    config: RwLock<AudioAccelConfig>,
    workload: RwLock<AudioWorkloadHint>,
    telemetry: Arc<AudioAccelTelemetry>,
    status: Observable<AudioAccelStatus>,
}

/// Reactive controller managing acceleration config, per-feature toggles, fallback, and UI observability.
#[derive(Clone)]
pub struct AudioAccelController(Arc<AccelControllerInner>);

impl AudioAccelController {
    /// Creates a transparent controller initialized from the current global sound acceleration config.
    pub fn new() -> Self {
        Self::with_config(AudioAccelCapabilities::probe(), sound_acceleration_config())
    }

    /// Creates a controller with explicit capabilities and policy (ideal for deterministic tests).
    pub fn with_capabilities(
        capabilities: AudioAccelCapabilities,
        policy: AudioAccelPolicy,
    ) -> Self {
        Self::with_config(
            capabilities,
            AudioAccelConfig {
                enabled: true,
                policy,
                features: AudioAccelFeatures::all_enabled(),
            },
        )
    }

    /// Creates a controller with explicit capabilities and full AudioAccelConfig.
    pub fn with_config(capabilities: AudioAccelCapabilities, config: AudioAccelConfig) -> Self {
        let workload = AudioWorkloadHint::default();
        let telemetry = Arc::new(AudioAccelTelemetry::new());
        let plan = config.resolve(&capabilities, &workload);
        telemetry.set_offload_active(matches!(
            plan.output,
            AudioOutputMode::AlsaCompressOffload | AudioOutputMode::WasapiHardwareOffload
        ));
        let status = Observable::new(AudioAccelStatus {
            plan,
            stats: telemetry.snapshot(),
        });
        Self(Arc::new(AccelControllerInner {
            capabilities,
            config: RwLock::new(config),
            workload: RwLock::new(workload),
            telemetry,
            status,
        }))
    }

    pub fn capabilities(&self) -> &AudioAccelCapabilities {
        &self.0.capabilities
    }

    pub fn config(&self) -> AudioAccelConfig {
        *self.0.config.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_enabled(&self) -> bool {
        self.config().enabled
    }

    pub fn features(&self) -> AudioAccelFeatures {
        self.config().features
    }

    pub fn policy(&self) -> AudioAccelPolicy {
        self.config().policy
    }

    pub fn workload(&self) -> AudioWorkloadHint {
        *self.0.workload.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn telemetry(&self) -> Arc<AudioAccelTelemetry> {
        Arc::clone(&self.0.telemetry)
    }

    pub fn status(&self) -> AudioAccelStatus {
        self.0.status.get()
    }

    pub fn status_observable(&self) -> Observable<AudioAccelStatus> {
        self.0.status.clone()
    }

    pub fn set_config(&self, config: AudioAccelConfig) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            *guard = config;
        }
        self.recompute(None)
    }

    pub fn set_enabled(&self, enabled: bool) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.enabled = enabled;
        }
        self.recompute(None)
    }

    pub fn toggle_enabled(&self) -> (bool, AudioAccelPlan) {
        let now_enabled = {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.enabled = !guard.enabled;
            guard.enabled
        };
        (now_enabled, self.recompute(None))
    }

    pub fn set_simd_enabled(&self, enabled: bool) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.features.simd = enabled;
        }
        self.recompute(None)
    }

    pub fn set_gpu_compute_enabled(&self, enabled: bool) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.features.gpu_compute = enabled;
        }
        self.recompute(None)
    }

    pub fn set_hardware_offload_enabled(&self, enabled: bool) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.features.hardware_offload = enabled;
        }
        self.recompute(None)
    }

    pub fn set_spatial_hardware_enabled(&self, enabled: bool) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.features.spatial_hardware = enabled;
        }
        self.recompute(None)
    }

    pub fn set_policy(&self, policy: AudioAccelPolicy) -> AudioAccelPlan {
        {
            let mut guard = self.0.config.write().unwrap_or_else(|e| e.into_inner());
            guard.policy = policy;
        }
        self.recompute(None)
    }

    pub fn set_workload(&self, workload: AudioWorkloadHint) -> AudioAccelPlan {
        {
            let mut guard = self.0.workload.write().unwrap_or_else(|e| e.into_inner());
            *guard = workload;
        }
        self.recompute(None)
    }

    /// Records a runtime fallback (for example GPU deadline miss or endpoint disconnect)
    /// and updates the reactive Observable status immediately.
    pub fn record_runtime_fallback(&self, reason: AudioFallbackReason) -> AudioAccelPlan {
        self.0.telemetry.record_fallback();
        if matches!(reason, AudioFallbackReason::GpuDeadlineExceeded) {
            self.0.telemetry.record_gpu_deadline_miss();
        }
        self.recompute(Some(reason))
    }

    /// Publishes fresh telemetry counters into the Observable status without changing policy.
    pub fn refresh_stats(&self) -> AudioAccelStatus {
        let mut current = self.0.status.get();
        current.stats = self.0.telemetry.snapshot();
        self.0.status.set(current.clone());
        current
    }

    fn recompute(&self, runtime_fallback: Option<AudioFallbackReason>) -> AudioAccelPlan {
        let cfg = self.config();
        let workload = self.workload();
        let masked_caps = cfg.apply_to_capabilities(&self.0.capabilities);
        let mut plan = cfg.resolve(&self.0.capabilities, &workload);
        if let Some(reason) = runtime_fallback {
            plan.fallback_reason = Some(reason);
            match reason {
                AudioFallbackReason::GpuDeadlineExceeded | AudioFallbackReason::GpuDeviceLost => {
                    plan.dsp = if cfg.enabled {
                        best_cpu_dsp(&masked_caps)
                    } else {
                        AudioDspBackend::Scalar
                    };
                    plan.max_rms_drift = plan.dsp.max_rms_drift();
                }
                AudioFallbackReason::ExclusiveDeviceBusy
                | AudioFallbackReason::UnsupportedHardwareFormat
                | AudioFallbackReason::EndpointDisconnected => {
                    plan.output = AudioOutputMode::StandardShared;
                }
                AudioFallbackReason::SpatialBackendUnavailable => {
                    plan.spatial = AudioSpatialBackend::BuiltinHrtf;
                }
                AudioFallbackReason::VulkanComputeUnavailable
                | AudioFallbackReason::HardwareOffloadUnavailable => {}
            }
        }
        self.0.telemetry.set_offload_active(matches!(
            plan.output,
            AudioOutputMode::AlsaCompressOffload | AudioOutputMode::WasapiHardwareOffload
        ));
        self.0.status.set(AudioAccelStatus {
            plan,
            stats: self.0.telemetry.snapshot(),
        });
        plan
    }
}

impl Default for AudioAccelController {
    fn default() -> Self {
        Self::new()
    }
}
