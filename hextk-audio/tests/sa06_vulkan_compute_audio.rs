//! Module: hextk_audio.tests.sa06_vulkan_compute_audio
//! Purpose: Integration tests for SA06 Vulkan Compute Audio Engine covering
//! SPIR-V validation, 512-voice mixing, 2s stereo FFT convolution reverb,
//! 128-source HRTF spatialization, 60% deadline / device-loss cosine crossfade
//! fallback, and transparent SA01 acceleration toggles.
//! Created: 2026-12-26
//! Architecture: Strictly safe tests verifying hex_toolkit::gpu::audio_compute
//! and hextk_audio::gpu_dsp deterministically offline without requiring a GPU.

#![deny(unsafe_code)]

use hex_toolkit::gpu::{
    AudioComputeShaderKind, ComputeQueueFamilyInfo, FFT_CONVOLVE_SPV, GpuFftConvolvePushConstants,
    GpuHrtfPushConstants, GpuHrtfSourceParamAbi, GpuMixPushConstants, GpuVoiceParamAbi,
    HRTF_SPATIAL_SPV, MIX_VOICES_SPV, SPIRV_MAGIC, SpirvValidationError, VK_QUEUE_COMPUTE_BIT,
    VK_QUEUE_GRAPHICS_BIT, VK_QUEUE_TRANSFER_BIT, probe_vulkan_audio_compute_caps,
    select_compute_queue_family, validate_spirv_compute_module,
};
use hextk_audio::{
    AudioAccelPolicy, AudioDspBackend, AudioFallbackReason, DEFAULT_CONVOLVE_PARTITION_SIZE,
    DEFAULT_GPU_MAX_RMS_DRIFT, GPU_DEADLINE_BUDGET_RATIO, GPU_FALLBACK_CROSSFADE_FRAMES,
    GpuAudioBackend, GpuAudioEngine, GpuHrtfSourceInput, GpuMixVoiceInput, MAX_GPU_MIX_BUSES,
    MockGpuAudioBackend, SimulatedVulkanGpuBackend, UniformPartitionedConvolver,
    VulkanGpuAudioBackend, apply_cosine_crossfade_interleaved, compute_gpu_block_budget_us,
    direct_time_domain_convolve, hrtf_convolve_batch_cpu_simd, hrtf_convolve_batch_scalar,
    mix_voices_cpu_simd, mix_voices_scalar_reference, reset_sound_acceleration,
    set_gpu_audio_acceleration, set_sound_acceleration, verify_rms_drift,
};
use std::f32::consts::PI;
use std::mem::size_of;
use std::sync::Mutex;

static GLOBAL_TOGGLE_LOCK: Mutex<()> = Mutex::new(());

fn deterministic_sample(seed: usize, idx: usize) -> f32 {
    let phase = (seed as f32 * 0.173 + idx as f32 * 0.041) % (2.0 * PI);
    let harmonic = (seed as f32 * 0.037 + idx as f32 * 0.119).cos();
    0.55 * phase.sin() + 0.25 * harmonic
}

#[test]
fn spirv_compute_shaders_pass_structural_validation_and_reject_corrupt_input() {
    let mix = validate_spirv_compute_module(MIX_VOICES_SPV).expect("mix_voices SPIR-V valid");
    assert_eq!(MIX_VOICES_SPV[0], SPIRV_MAGIC);
    assert_eq!(mix.version_major, 1);
    assert!(mix.bound > 0);
    assert_eq!(mix.entry_point, "main");
    assert_eq!(mix.local_size, [64, 1, 1]);
    assert_eq!(mix.ssbo_bindings, vec![0, 1, 2]);

    let fft = validate_spirv_compute_module(FFT_CONVOLVE_SPV).expect("fft_convolve SPIR-V valid");
    assert_eq!(FFT_CONVOLVE_SPV[0], SPIRV_MAGIC);
    assert_eq!(fft.version_major, 1);
    assert!(fft.bound > 0);
    assert_eq!(fft.entry_point, "main");
    assert_eq!(fft.local_size, [256, 1, 1]);
    assert_eq!(fft.ssbo_bindings, vec![0, 1, 2]);

    let hrtf = validate_spirv_compute_module(HRTF_SPATIAL_SPV).expect("hrtf_spatial SPIR-V valid");
    assert_eq!(HRTF_SPATIAL_SPV[0], SPIRV_MAGIC);
    assert_eq!(hrtf.version_major, 1);
    assert!(hrtf.bound > 0);
    assert_eq!(hrtf.entry_point, "main");
    assert_eq!(hrtf.local_size, [64, 1, 1]);
    assert_eq!(hrtf.ssbo_bindings, vec![0, 1, 2, 3]);

    assert_eq!(
        AudioComputeShaderKind::MixVoices.spirv_words(),
        MIX_VOICES_SPV
    );
    assert_eq!(
        AudioComputeShaderKind::FftConvolve.spirv_words(),
        FFT_CONVOLVE_SPV
    );
    assert_eq!(
        AudioComputeShaderKind::HrtfSpatial.spirv_words(),
        HRTF_SPATIAL_SPV
    );

    assert_eq!(
        validate_spirv_compute_module(&[0xdead_beef, 0x0001_0000, 0, 10, 0]),
        Err(SpirvValidationError::InvalidMagic(0xdead_beef))
    );
    assert_eq!(
        validate_spirv_compute_module(&[SPIRV_MAGIC, 0x0001_0000, 0, 0, 0]),
        Err(SpirvValidationError::ZeroBound)
    );
    assert_eq!(
        validate_spirv_compute_module(&[SPIRV_MAGIC, 0x0001_0000, 0, 16, 0, (4 << 16) | 17]),
        Err(SpirvValidationError::TruncatedInstruction { word_index: 5 })
    );
    assert_eq!(
        validate_spirv_compute_module(&[SPIRV_MAGIC, 0x0001_0000, 0, 16, 0]),
        Err(SpirvValidationError::MissingShaderCapability)
    );
}

#[test]
fn compute_queue_selection_abi_layouts_and_headless_probe_are_safe() {
    assert_eq!(size_of::<GpuVoiceParamAbi>(), 32);
    assert_eq!(size_of::<GpuMixPushConstants>(), 16);
    assert_eq!(size_of::<GpuFftConvolvePushConstants>(), 24);
    assert_eq!(size_of::<GpuHrtfSourceParamAbi>(), 16);
    assert_eq!(size_of::<GpuHrtfPushConstants>(), 16);

    let with_dedicated = [
        ComputeQueueFamilyInfo {
            family_index: 0,
            queue_flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
            queue_count: 16,
        },
        ComputeQueueFamilyInfo {
            family_index: 2,
            queue_flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
            queue_count: 4,
        },
    ];
    let selected = select_compute_queue_family(&with_dedicated).expect("compute queue");
    assert_eq!(selected.family_index, 2);
    assert!(selected.dedicated);
    assert_eq!(selected.queue_count, 4);

    let shared_only = [ComputeQueueFamilyInfo {
        family_index: 0,
        queue_flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
        queue_count: 1,
    }];
    let shared = select_compute_queue_family(&shared_only).expect("shared compute queue");
    assert_eq!(shared.family_index, 0);
    assert!(!shared.dedicated);

    assert_eq!(select_compute_queue_family(&[]), None);

    // Safe runtime probe must never panic even on headless / no-GPU CI machines.
    let probe = probe_vulkan_audio_compute_caps();
    if probe.available {
        assert!(probe.device_name.is_some());
        assert!(probe.compute_queue_family.is_some());
    }
    let host_backend = VulkanGpuAudioBackend::try_open();
    if host_backend.is_available() {
        assert!(host_backend.capabilities().available);
    }
}

#[test]
fn mix_512_voices_gpu_and_simd_match_scalar_within_1e_5_rms() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let voice_count = 512usize;
    let frame_count = 512usize;
    let bus_count = MAX_GPU_MIX_BUSES;

    let sample_banks: Vec<Vec<f32>> = (0..voice_count)
        .map(|v| {
            (0..frame_count)
                .map(|n| deterministic_sample(v + 1, n) * (1.0 / 64.0))
                .collect()
        })
        .collect();

    let voices: Vec<GpuMixVoiceInput<'_>> = sample_banks
        .iter()
        .enumerate()
        .map(|(v, samples)| {
            let pan = ((v % 21) as f32 / 10.0) - 1.0;
            let gain = 0.25 + ((v % 9) as f32) * 0.08;
            let ramp_slope = (((v % 7) as f32) - 3.0) * 0.0002;
            GpuMixVoiceInput {
                samples: samples.as_slice(),
                gain,
                ramp_slope,
                pan,
                bus_sends: [
                    1.0,
                    if v % 2 == 0 { 0.35 } else { 0.0 },
                    if v % 3 == 0 { 0.25 } else { 0.05 },
                    if v % 5 == 0 { 0.40 } else { 0.0 },
                ],
            }
        })
        .collect();

    let out_len = bus_count * frame_count * 2;
    let mut scalar_out = vec![0.0f32; out_len];
    let mut simd_out = vec![0.0f32; out_len];
    let mut gpu_out = vec![0.0f32; out_len];

    mix_voices_scalar_reference(&voices, frame_count, bus_count, &mut scalar_out)
        .expect("scalar mix");
    mix_voices_cpu_simd(&voices, frame_count, bus_count, &mut simd_out).expect("simd mix");

    let backend = SimulatedVulkanGpuBackend::new().expect("simulated backend");
    let mut engine = GpuAudioEngine::with_policy(
        backend,
        48_000,
        frame_count,
        AudioAccelPolicy::PreferGpuCompute,
    );
    let report = engine
        .mix_voices_batch(&voices, frame_count, bus_count, &mut gpu_out)
        .expect("gpu mix");
    assert_eq!(report.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(report.fallback_triggered, None);
    assert!(!report.crossfade_applied);

    let gpu_parity = verify_rms_drift(&scalar_out, &gpu_out, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("GPU 512-voice parity <= 1e-5 RMS");
    assert!(gpu_parity.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));

    let simd_parity = verify_rms_drift(&scalar_out, &simd_out, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("SIMD 512-voice parity <= 1e-5 RMS");
    assert!(simd_parity.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));
}

#[test]
fn partitioned_fft_convolve_2s_stereo_ir_matches_direct_time_domain_within_1e_5_rms() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let sample_rate = 48_000u32;
    let partition_size = DEFAULT_CONVOLVE_PARTITION_SIZE;
    let ir_len = (sample_rate as usize) * 2; // 2.0 seconds @ 48 kHz = 96,000 taps per channel

    // Exponentially decaying stereo room reverb IR with dense reflections across full 2 s.
    let mut ir_l = vec![0.0f32; ir_len];
    let mut ir_r = vec![0.0f32; ir_len];
    for i in 0..ir_len {
        let t = i as f32 / sample_rate as f32;
        let env = (-3.5 * t).exp() * 0.08;
        ir_l[i] = env * (i as f32 * 0.071).sin() + if i == 0 { 0.6 } else { 0.0 };
        ir_r[i] = env * (i as f32 * 0.083 + 0.7).cos() + if i == 3 { 0.55 } else { 0.0 };
    }

    let mut convolver = UniformPartitionedConvolver::new(&ir_l, &ir_r, partition_size, sample_rate)
        .expect("2s stereo convolver");
    assert_eq!(convolver.fft_size(), 1024);
    assert_eq!(convolver.partition_count(), ir_len.div_ceil(partition_size));
    assert_eq!(convolver.ir_length(), ir_len);

    // Also verify 4 s @ 48 kHz upper bound is accepted and > 4 s is rejected.
    let four_sec = vec![0.0f32; (sample_rate as usize) * 4];
    let conv_4s = UniformPartitionedConvolver::new(&four_sec, &four_sec, partition_size, sample_rate)
        .expect("4s stereo convolver supported");
    assert_eq!(conv_4s.ir_length(), 192_000);
    let over_4s = vec![0.0f32; (sample_rate as usize) * 4 + 1];
    assert!(UniformPartitionedConvolver::new(&over_4s, &over_4s, partition_size, sample_rate).is_err());

    // Stream 4 blocks (2,048 frames) through GpuAudioEngine and compare with direct convolution.
    let num_blocks = 4usize;
    let total_frames = num_blocks * partition_size;
    let in_l: Vec<f32> = (0..total_frames)
        .map(|n| deterministic_sample(3, n))
        .collect();
    let in_r: Vec<f32> = (0..total_frames)
        .map(|n| deterministic_sample(9, n))
        .collect();

    let ref_l = direct_time_domain_convolve(&in_l, &ir_l);
    let ref_r = direct_time_domain_convolve(&in_r, &ir_r);

    let backend = SimulatedVulkanGpuBackend::new().expect("simulated backend");
    let mut engine = GpuAudioEngine::with_policy(
        backend,
        sample_rate,
        partition_size,
        AudioAccelPolicy::PreferGpuCompute,
    );

    let mut gpu_l = vec![0.0f32; total_frames];
    let mut gpu_r = vec![0.0f32; total_frames];
    for b in 0..num_blocks {
        let start = b * partition_size;
        let end = start + partition_size;
        let report = engine
            .process_fft_convolve_block(
                &mut convolver,
                &in_l[start..end],
                &in_r[start..end],
                &mut gpu_l[start..end],
                &mut gpu_r[start..end],
            )
            .expect("fft convolve block");
        assert_eq!(report.backend_used, AudioDspBackend::VulkanCompute);
    }

    let parity_l = verify_rms_drift(&ref_l, &gpu_l, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("left channel 2s FFT convolution parity <= 1e-5 RMS");
    let parity_r = verify_rms_drift(&ref_r, &gpu_r, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("right channel 2s FFT convolution parity <= 1e-5 RMS");
    assert!(parity_l.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));
    assert!(parity_r.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));
}

#[test]
fn hrtf_128_source_batched_convolution_matches_scalar_within_1e_5_rms() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let source_count = 128usize;
    let frame_count = 256usize;
    let hrir_len = 64usize;
    let history_len = hrir_len - 1 + frame_count + 16;

    let histories: Vec<Vec<f32>> = (0..source_count)
        .map(|s| {
            (0..history_len)
                .map(|i| deterministic_sample(s + 17, i) * (1.0 / 32.0))
                .collect()
        })
        .collect();

    let hrirs_l: Vec<Vec<f32>> = (0..source_count)
        .map(|s| {
            (0..hrir_len)
                .map(|k| {
                    let decay = (-(k as f32) * 0.09).exp();
                    decay * ((k as f32 * 0.23 + s as f32 * 0.11).sin()) * 0.15
                })
                .collect()
        })
        .collect();

    let hrirs_r: Vec<Vec<f32>> = (0..source_count)
        .map(|s| {
            (0..hrir_len)
                .map(|k| {
                    let decay = (-(k as f32) * 0.085).exp();
                    decay * ((k as f32 * 0.27 + s as f32 * 0.19).cos()) * 0.15
                })
                .collect()
        })
        .collect();

    let sources: Vec<GpuHrtfSourceInput<'_>> = (0..source_count)
        .map(|s| {
            let az = ((s as f32 / source_count as f32) * 2.0 - 1.0) * 6.5;
            GpuHrtfSourceInput {
                history: histories[s].as_slice(),
                hrir_left: hrirs_l[s].as_slice(),
                hrir_right: hrirs_r[s].as_slice(),
                gain: 0.4 + (s % 5) as f32 * 0.1,
                itd_delay_l: if az > 0.0 { az } else { 0.0 },
                itd_delay_r: if az < 0.0 { -az } else { 0.0 },
                enabled: s % 19 != 0,
            }
        })
        .collect();

    let mut scalar_out = vec![0.0f32; frame_count * 2];
    let mut simd_out = vec![0.0f32; frame_count * 2];
    let mut gpu_out = vec![0.0f32; frame_count * 2];

    hrtf_convolve_batch_scalar(&sources, frame_count, &mut scalar_out).expect("scalar hrtf");
    hrtf_convolve_batch_cpu_simd(&sources, frame_count, &mut simd_out).expect("simd hrtf");

    let backend = SimulatedVulkanGpuBackend::new().expect("simulated backend");
    let mut engine = GpuAudioEngine::with_policy(
        backend,
        48_000,
        frame_count,
        AudioAccelPolicy::PreferGpuCompute,
    );
    let report = engine
        .hrtf_convolve_batch(&sources, frame_count, &mut gpu_out)
        .expect("gpu hrtf");
    assert_eq!(report.backend_used, AudioDspBackend::VulkanCompute);

    let gpu_parity = verify_rms_drift(&scalar_out, &gpu_out, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("GPU 128-source HRTF parity <= 1e-5 RMS");
    assert!(gpu_parity.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));

    let simd_parity = verify_rms_drift(&scalar_out, &simd_out, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("SIMD 128-source HRTF parity <= 1e-5 RMS");
    assert!(simd_parity.rms_error <= f64::from(DEFAULT_GPU_MAX_RMS_DRIFT));
}

#[test]
fn deadline_guard_and_device_loss_trigger_cosine_crossfade_fallback_and_telemetry() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let sample_rate = 48_000u32;
    let block_frames = 512usize;
    let expected_budget =
        ((block_frames as f64 / sample_rate as f64) * 1_000_000.0 * GPU_DEADLINE_BUDGET_RATIO)
            .round() as u32;
    assert_eq!(
        compute_gpu_block_budget_us(block_frames as u32, sample_rate),
        expected_budget
    );
    assert_eq!(expected_budget, 6_400);

    // Verify exact cosine crossfade curve endpoints and midpoint.
    let prev = vec![1.0f32; GPU_FALLBACK_CROSSFADE_FRAMES * 2];
    let mut curr = vec![-1.0f32; block_frames * 2];
    apply_cosine_crossfade_interleaved(&prev, &mut curr, 2, GPU_FALLBACK_CROSSFADE_FRAMES);
    assert!((curr[0] - 1.0).abs() < 1e-6);
    assert!(curr[32 * 2].abs() < 1e-6);
    assert!((curr[64 * 2] - (-1.0)).abs() < 1e-6);

    // Scenario A: 60% block deadline exceeded on block 1 -> 64-sample cosine crossfade on block 2.
    let tone_a: Vec<f32> = (0..block_frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / sample_rate as f32).sin() * 0.5)
        .collect();
    let tone_b: Vec<f32> = (0..block_frames)
        .map(|i| (2.0 * PI * 440.0 * (i + block_frames) as f32 / sample_rate as f32).sin() * 0.5)
        .collect();
    let voices_a = [GpuMixVoiceInput {
        samples: &tone_a,
        gain: 1.0,
        ramp_slope: 0.0,
        pan: 0.0,
        bus_sends: [1.0, 0.0, 0.0, 0.0],
    }];
    let voices_b = [GpuMixVoiceInput {
        samples: &tone_b,
        gain: 1.0,
        ramp_slope: 0.0,
        pan: 0.0,
        bus_sends: [1.0, 0.0, 0.0, 0.0],
    }];

    let mut mock = MockGpuAudioBackend::new().expect("mock gpu");
    mock.set_simulated_latency_us(expected_budget + 1_500); // Exceeds 60% deadline!
    let mut engine = GpuAudioEngine::with_policy(
        mock,
        sample_rate,
        block_frames,
        AudioAccelPolicy::PreferGpuCompute,
    );

    let mut block1 = vec![0.0f32; block_frames * 2];
    let rep1 = engine
        .mix_voices_batch(&voices_a, block_frames, 1, &mut block1)
        .expect("block 1 completes with deadline overrun flag");
    assert_eq!(rep1.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(
        rep1.fallback_triggered,
        Some(AudioFallbackReason::GpuDeadlineExceeded)
    );
    assert!(engine.is_gpu_faulted());

    let stats_after_miss = engine.telemetry().snapshot();
    assert_eq!(stats_after_miss.gpu_deadline_misses, 1);
    assert_eq!(stats_after_miss.fallback_transitions, 1);
    assert_eq!(
        engine.controller().status().plan.fallback_reason,
        Some(AudioFallbackReason::GpuDeadlineExceeded)
    );

    let mut block2 = vec![0.0f32; block_frames * 2];
    let rep2 = engine
        .mix_voices_batch(&voices_b, block_frames, 1, &mut block2)
        .expect("block 2 falls back to CPU SIMD with 64-sample cosine crossfade");
    assert_ne!(rep2.backend_used, AudioDspBackend::VulkanCompute);
    assert!(rep2.crossfade_applied);
    assert!(block2.iter().all(|s| s.is_finite()));
    // Continuity at boundary: first frame of block 2 equals final frame of block 1 (w(0) = 1.0).
    let last_l = block1[(block_frames - 1) * 2];
    let last_r = block1[(block_frames - 1) * 2 + 1];
    assert!((block2[0] - last_l).abs() < 1e-6);
    assert!((block2[1] - last_r).abs() < 1e-6);

    // Scenario B: Simulated VK_ERROR_DEVICE_LOST triggers immediate CPU SIMD cosine crossfade.
    engine.reset_gpu_fault();
    engine.backend_mut().set_simulated_latency_us(150);
    let mut healthy_block = vec![0.0f32; block_frames * 2];
    let rep_ok = engine
        .mix_voices_batch(&voices_a, block_frames, 1, &mut healthy_block)
        .expect("healthy GPU block");
    assert_eq!(rep_ok.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(rep_ok.fallback_triggered, None);

    engine.backend_mut().inject_device_lost_next();
    let mut lost_block = vec![0.0f32; block_frames * 2];
    let rep_lost = engine
        .mix_voices_batch(&voices_b, block_frames, 1, &mut lost_block)
        .expect("device-lost block falls back cleanly");
    assert_ne!(rep_lost.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(
        rep_lost.fallback_triggered,
        Some(AudioFallbackReason::GpuDeviceLost)
    );
    assert!(rep_lost.crossfade_applied);
    assert!(lost_block.iter().all(|s| s.is_finite()));
    assert!((lost_block[0] - healthy_block[(block_frames - 1) * 2]).abs() < 1e-6);
    assert_eq!(
        engine.controller().status().plan.fallback_reason,
        Some(AudioFallbackReason::GpuDeviceLost)
    );
    let final_stats = engine.telemetry().snapshot();
    assert_eq!(final_stats.fallback_transitions, 2);
    assert_eq!(final_stats.blocks_processed, 4);
    assert_eq!(final_stats.frames_processed, (block_frames * 4) as u64);
}

#[test]
fn global_sound_and_gpu_toggles_transparently_bypass_gpu_compute() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let frames = 256usize;
    let samples: Vec<f32> = (0..frames).map(|i| deterministic_sample(5, i)).collect();
    let voices = [GpuMixVoiceInput {
        samples: &samples,
        gain: 0.75,
        ramp_slope: 0.0005,
        pan: 0.2,
        bus_sends: [1.0, 0.0, 0.0, 0.0],
    }];

    let backend = SimulatedVulkanGpuBackend::new().expect("simulated backend");
    let mut engine = GpuAudioEngine::with_policy(
        backend,
        48_000,
        frames,
        AudioAccelPolicy::PreferGpuCompute,
    );

    let mut out = vec![0.0f32; frames * 2];
    let r_on = engine
        .mix_voices_batch(&voices, frames, 1, &mut out)
        .expect("gpu enabled");
    assert_eq!(r_on.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(engine.backend().dispatch_count(), 1);

    // Disable only GPU audio acceleration -> transparently runs CPU SIMD without touching GPU.
    set_gpu_audio_acceleration(false);
    let mut out_no_gpu = vec![0.0f32; frames * 2];
    let r_no_gpu = engine
        .mix_voices_batch(&voices, frames, 1, &mut out_no_gpu)
        .expect("gpu disabled");
    assert_ne!(r_no_gpu.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(engine.backend().dispatch_count(), 1);
    verify_rms_drift(&out, &out_no_gpu, DEFAULT_GPU_MAX_RMS_DRIFT).expect("parity across toggle");

    // Disable master sound acceleration -> transparently runs pure Scalar reference.
    set_sound_acceleration(false);
    let mut out_scalar = vec![0.0f32; frames * 2];
    let r_scalar = engine
        .mix_voices_batch(&voices, frames, 1, &mut out_scalar)
        .expect("sound accel disabled");
    assert_eq!(r_scalar.backend_used, AudioDspBackend::Scalar);
    assert_eq!(engine.backend().dispatch_count(), 1);
    verify_rms_drift(&out, &out_scalar, DEFAULT_GPU_MAX_RMS_DRIFT).expect("scalar toggle parity");

    // Re-enable both -> transparently resumes Vulkan Compute on next block.
    reset_sound_acceleration();
    let mut out_resumed = vec![0.0f32; frames * 2];
    let r_resumed = engine
        .mix_voices_batch(&voices, frames, 1, &mut out_resumed)
        .expect("gpu resumed");
    assert_eq!(r_resumed.backend_used, AudioDspBackend::VulkanCompute);
    assert_eq!(engine.backend().dispatch_count(), 2);
}
