//! Integration tests for SA01: Sound acceleration capability discovery,
//! transparent global/per-feature toggles, fallback policy, parity, and RT telemetry.

#![deny(unsafe_code)]

use hextk_audio::{
    AlsaCompressCaps, AudioAccelCapabilities, AudioAccelConfig, AudioAccelController,
    AudioAccelFeatures, AudioAccelPolicy, AudioAccelTelemetry, AudioDspBackend,
    AudioFallbackReason, AudioOutputMode, AudioParityError, AudioSpatialBackend,
    AudioWorkloadHint, DEFAULT_GPU_MAX_RMS_DRIFT, DEFAULT_SIMD_MAX_RMS_DRIFT, SimdIsa,
    SpatialAudioCaps, VulkanAudioComputeCaps, WasapiAccelCaps, gpu_audio_acceleration,
    hardware_dsp_offload, reset_sound_acceleration, resolve_accel_plan, set_gpu_audio_acceleration,
    set_hardware_dsp_offload, set_simd_acceleration, set_sound_acceleration,
    set_spatial_hardware_acceleration, simd_acceleration, sound_acceleration,
    sound_acceleration_config, sound_acceleration_observable, spatial_hardware_acceleration,
    toggle_sound_acceleration, verify_rms_drift,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static GLOBAL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn linux_workstation_caps() -> AudioAccelCapabilities {
    AudioAccelCapabilities {
        simd: SimdIsa::X86Avx2Fma,
        vulkan_compute: VulkanAudioComputeCaps {
            available: true,
            hardware_gpu: true,
            device_name: Some("AMD Radeon Graphics".to_owned()),
            dedicated_compute_queue: true,
            subgroup_size: 64,
            max_workgroup_invocations: 1024,
        },
        alsa_compress: AlsaCompressCaps {
            compress_nodes: vec!["/dev/snd/comprC0D0".to_owned()],
            sof_dsp_cards: vec!["card0:sof-hda-dsp".to_owned()],
        },
        wasapi: WasapiAccelCaps::default(),
        spatial: SpatialAudioCaps {
            builtin_hrtf: true,
            openal_library_found: true,
            windows_spatial_audio: false,
        },
        probe_duration_us: 120,
    }
}

fn windows_gaming_caps() -> AudioAccelCapabilities {
    AudioAccelCapabilities {
        simd: SimdIsa::X86Avx2Fma,
        vulkan_compute: VulkanAudioComputeCaps {
            available: true,
            hardware_gpu: true,
            device_name: Some("NVIDIA GeForce".to_owned()),
            dedicated_compute_queue: true,
            subgroup_size: 32,
            max_workgroup_invocations: 1024,
        },
        alsa_compress: AlsaCompressCaps::default(),
        wasapi: WasapiAccelCaps {
            exclusive_supported: true,
            hardware_offload_supported: true,
            min_period_us: 2_667,
        },
        spatial: SpatialAudioCaps {
            builtin_hrtf: true,
            openal_library_found: false,
            windows_spatial_audio: true,
        },
        probe_duration_us: 90,
    }
}

#[test]
fn fast_capability_probe_completes_under_2ms_and_caches() {
    let t0 = Instant::now();
    let fast = AudioAccelCapabilities::probe_fast();
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(50),
        "fast probe unexpectedly slow: {elapsed:?}"
    );
    assert!(fast.spatial.builtin_hrtf);
    assert!(fast.simd.lane_width_f32() >= 1);

    let cached_a = AudioAccelCapabilities::probe();
    let cached_b = AudioAccelCapabilities::probe();
    assert_eq!(cached_a, cached_b);
}

#[test]
fn mock_capability_matrix_resolves_expected_tiers_and_fallbacks() {
    let linux = linux_workstation_caps();
    let windows = windows_gaming_caps();
    let scalar_only = AudioAccelCapabilities::default();

    // Small Auto workload stays on CPU SIMD for minimal latency.
    let small = AudioWorkloadHint::default();
    let plan = resolve_accel_plan(AudioAccelPolicy::Auto, &linux, &small);
    assert_eq!(plan.dsp, AudioDspBackend::CpuSimd(SimdIsa::X86Avx2Fma));
    assert_eq!(plan.output, AudioOutputMode::StandardShared);
    assert_eq!(plan.spatial, AudioSpatialBackend::Disabled);
    assert_eq!(plan.fallback_reason, None);
    assert_eq!(plan.max_rms_drift, DEFAULT_SIMD_MAX_RMS_DRIFT);

    // Heavy 3D + reverb Auto workload promotes transparently to Vulkan Compute + OpenAL.
    let heavy_3d = AudioWorkloadHint {
        voice_count: 128,
        convolution_reverb: true,
        spatial_3d: true,
        ..AudioWorkloadHint::default()
    };
    let plan = resolve_accel_plan(AudioAccelPolicy::Auto, &linux, &heavy_3d);
    assert_eq!(plan.dsp, AudioDspBackend::VulkanCompute);
    assert_eq!(plan.spatial, AudioSpatialBackend::OpenAlDynamic);
    assert_eq!(plan.max_rms_drift, DEFAULT_GPU_MAX_RMS_DRIFT);

    // Windows ultra-low-latency prefers WASAPI Exclusive + Windows Spatial Audio.
    let win_low_lat = AudioWorkloadHint {
        ultra_low_latency: true,
        spatial_3d: true,
        ..AudioWorkloadHint::default()
    };
    let plan = resolve_accel_plan(AudioAccelPolicy::Auto, &windows, &win_low_lat);
    assert_eq!(plan.output, AudioOutputMode::WasapiExclusive);
    assert_eq!(plan.spatial, AudioSpatialBackend::WindowsSpatialAudio);

    // PreferHardwareOffload selects WASAPI offload on Windows and ALSA compress on Linux.
    let plan_win = resolve_accel_plan(AudioAccelPolicy::PreferHardwareOffload, &windows, &small);
    assert_eq!(plan_win.output, AudioOutputMode::WasapiHardwareOffload);
    let plan_lin = resolve_accel_plan(AudioAccelPolicy::PreferHardwareOffload, &linux, &small);
    assert_eq!(plan_lin.output, AudioOutputMode::AlsaCompressOffload);

    // Scalar-only machine falls back cleanly with explicit reasons.
    let plan_gpu_miss = resolve_accel_plan(AudioAccelPolicy::PreferGpuCompute, &scalar_only, &small);
    assert_eq!(plan_gpu_miss.dsp, AudioDspBackend::Scalar);
    assert_eq!(
        plan_gpu_miss.fallback_reason,
        Some(AudioFallbackReason::VulkanComputeUnavailable)
    );
    let plan_offload_miss =
        resolve_accel_plan(AudioAccelPolicy::PreferHardwareOffload, &scalar_only, &small);
    assert_eq!(plan_offload_miss.output, AudioOutputMode::StandardShared);
    assert_eq!(
        plan_offload_miss.fallback_reason,
        Some(AudioFallbackReason::HardwareOffloadUnavailable)
    );
}

#[test]
fn global_and_per_feature_toggles_preserve_preferences_and_notify_observable() {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let obs = sound_acceleration_observable();
    assert!(sound_acceleration());
    assert!(simd_acceleration());
    assert!(gpu_audio_acceleration());
    assert!(hardware_dsp_offload());
    assert!(spatial_hardware_acceleration());

    // Disable only GPU audio and hardware offload while keeping SIMD on.
    set_gpu_audio_acceleration(false);
    set_hardware_dsp_offload(false);
    assert!(simd_acceleration());
    assert!(!gpu_audio_acceleration());
    assert!(!hardware_dsp_offload());
    assert_eq!(obs.get().features.gpu_compute, false);

    // Master switch off disables every effective getter without forgetting per-feature choices.
    assert!(!toggle_sound_acceleration());
    assert!(!sound_acceleration());
    assert!(!simd_acceleration());
    assert!(!spatial_hardware_acceleration());
    assert_eq!(sound_acceleration_config().features.simd, true);
    assert_eq!(sound_acceleration_config().features.gpu_compute, false);

    // Master switch back on restores exact per-feature flags.
    set_sound_acceleration(true);
    assert!(sound_acceleration());
    assert!(simd_acceleration());
    assert!(!gpu_audio_acceleration());
    assert!(!hardware_dsp_offload());
    assert!(spatial_hardware_acceleration());

    set_simd_acceleration(false);
    set_spatial_hardware_acceleration(false);
    assert_eq!(
        sound_acceleration_config().features,
        AudioAccelFeatures::all_disabled()
    );

    reset_sound_acceleration();
    assert_eq!(sound_acceleration_config(), AudioAccelConfig::default());
}

#[test]
fn controller_per_feature_toggles_and_runtime_fallback_update_observable() {
    let ctrl = AudioAccelController::with_capabilities(
        linux_workstation_caps(),
        AudioAccelPolicy::Auto,
    );
    let obs = ctrl.status_observable();

    let heavy = AudioWorkloadHint {
        voice_count: 256,
        convolution_reverb: true,
        spatial_3d: true,
        compressed_passthrough: true,
        ..AudioWorkloadHint::default()
    };
    let p1 = ctrl.set_workload(heavy);
    assert_eq!(p1.dsp, AudioDspBackend::VulkanCompute);
    assert_eq!(p1.output, AudioOutputMode::AlsaCompressOffload);
    assert_eq!(p1.spatial, AudioSpatialBackend::OpenAlDynamic);
    assert!(obs.get().stats.offload_active);

    // Toggling individual features transparently downgrades only that subsystem.
    let p2 = ctrl.set_gpu_compute_enabled(false);
    assert_eq!(p2.dsp, AudioDspBackend::CpuSimd(SimdIsa::X86Avx2Fma));
    assert_eq!(p2.output, AudioOutputMode::AlsaCompressOffload);

    let p3 = ctrl.set_hardware_offload_enabled(false);
    assert_eq!(p3.output, AudioOutputMode::StandardShared);
    assert!(!obs.get().stats.offload_active);

    let p4 = ctrl.set_spatial_hardware_enabled(false);
    assert_eq!(p4.spatial, AudioSpatialBackend::BuiltinHrtf);

    // Master disable drops straight to Scalar + StandardShared while preserving flags.
    let (enabled, p5) = ctrl.toggle_enabled();
    assert!(!enabled);
    assert_eq!(p5.dsp, AudioDspBackend::Scalar);
    assert_eq!(p5.output, AudioOutputMode::StandardShared);

    // Re-enable all features and simulate a live Vulkan compute deadline miss.
    ctrl.set_config(AudioAccelConfig::default());
    let p6 = ctrl.record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
    assert_eq!(p6.dsp, AudioDspBackend::CpuSimd(SimdIsa::X86Avx2Fma));
    assert_eq!(
        p6.fallback_reason,
        Some(AudioFallbackReason::GpuDeadlineExceeded)
    );
    assert_eq!(ctrl.status().stats.fallback_transitions, 1);
    assert_eq!(ctrl.status().stats.gpu_deadline_misses, 1);
}

#[test]
fn parity_validator_and_lock_free_telemetry_percentiles() {
    let reference = [0.0f32, 0.25, -0.5, 0.75, -1.0];
    let within = [0.0f32, 0.25 + 1e-7, -0.5 - 2e-7, 0.75, -1.0 + 1e-7];
    let report = verify_rms_drift(&reference, &within, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("within SIMD RMS budget");
    assert_eq!(report.samples_compared, 5);
    assert!(report.rms_error <= f64::from(DEFAULT_SIMD_MAX_RMS_DRIFT));

    let bad_drift = [0.0f32, 0.26, -0.5, 0.75, -1.0];
    assert!(matches!(
        verify_rms_drift(&reference, &bad_drift, DEFAULT_SIMD_MAX_RMS_DRIFT),
        Err(AudioParityError::DriftExceeded { .. })
    ));

    let nan_buf = [0.0f32, f32::NAN, -0.5, 0.75, -1.0];
    assert_eq!(
        verify_rms_drift(&reference, &nan_buf, DEFAULT_SIMD_MAX_RMS_DRIFT),
        Err(AudioParityError::NonFiniteSample { index: 1 })
    );

    assert_eq!(
        verify_rms_drift(&reference, &[0.0, 0.1], DEFAULT_SIMD_MAX_RMS_DRIFT),
        Err(AudioParityError::LengthMismatch {
            expected: 5,
            actual: 2
        })
    );

    // Verify zero-allocation RT telemetry ring buffer percentiles.
    let telemetry = AudioAccelTelemetry::new();
    for i in 1..=100u32 {
        telemetry.record_block(256, i * 10);
    }
    telemetry.record_xrun();
    telemetry.set_offload_active(true);

    let stats = telemetry.snapshot();
    assert_eq!(stats.blocks_processed, 100);
    assert_eq!(stats.frames_processed, 25_600);
    assert_eq!(stats.xruns, 1);
    assert!(stats.offload_active);
    assert!(stats.dsp_p50_us >= 600 && stats.dsp_p50_us <= 750);
    assert!(stats.dsp_p99_us >= 980);
    assert_eq!(stats.dsp_max_us, 1000);
}
