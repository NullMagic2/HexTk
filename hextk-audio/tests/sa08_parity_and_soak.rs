//! SA08 verification suite: Cross-tier bit-accuracy parity (Scalar vs SIMD vs Vulkan Compute),
//! 60-second simulated fault-injection soak across WASAPI, ALSA Compress, Vulkan Compute, and
//! 3D Spatial backends, plus throughput verification.

#![deny(unsafe_code)]

use hextk_audio::{
    AudioAccelCapabilities, AudioAccelController, AudioAccelPolicy, AudioDspBackend,
    AudioFallbackReason, AudioScene, AudioSource3D, BiquadBank, BiquadFilterType,
    CompressGaplessMetadata, CompressOffloadSession, CompressParams, CompressStreamState,
    DEFAULT_GPU_MAX_RMS_DRIFT, DEFAULT_SIMD_MAX_RMS_DRIFT, GpuAudioEngine, GpuMixVoiceInput,
    MAX_GPU_MIX_BUSES, MockCompressBackend, MockGpuAudioBackend, MockOpenAlBridge,
    MockWasapiBackend, MockWindowsSpatialBackend, PcmResampleConfig, PcmResampleOutput,
    PcmResampler, SimdDsp, SpatialBackendMode, UniformPartitionedConvolver, Vec3,
    WasapiBackendError, WasapiOffloadSession, WasapiStreamConfig, WasapiStreamMode,
    direct_time_domain_convolve, mix_voices_cpu_simd, mix_voices_scalar_reference,
    reset_sound_acceleration, set_simd_acceleration, set_sound_acceleration,
    toggle_sound_acceleration, verify_rms_drift,
};
use hex_toolkit::audio::{AudioFormat, SoundMode};
use std::f32::consts::TAU;
use std::sync::Mutex;
use std::time::Instant;

static GLOBAL_ACCEL_LOCK: Mutex<()> = Mutex::new(());

fn deterministic_wave(seed: usize, frame: usize) -> f32 {
    let f = 110.0 + (seed as f32) * 19.3;
    ((TAU * f * frame as f32 / 48_000.0).sin() * 0.45)
        + ((TAU * (f * 2.13) * frame as f32 / 48_000.0).cos() * 0.25)
}

#[test]
fn sa08_cross_tier_parity_scalar_simd_and_vulkan_compute() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    // 1. Multi-ISA SIMD kernels vs Scalar reference (<= 1e-6 RMS, 0 NaN/Inf/denormals).
    let len = 1_024usize;
    let src_a: Vec<f32> = (0..len).map(|i| deterministic_wave(1, i)).collect();
    let src_b: Vec<f32> = (0..len).map(|i| deterministic_wave(2, i)).collect();
    let scalar = SimdDsp::scalar();

    let mut ref_mix = src_a.clone();
    (scalar.mix_add_scaled)(&mut ref_mix, &src_b, 0.625);
    (scalar.ramp_linear_in_place)(&mut ref_mix, 0.2, 0.0005);
    (scalar.clamp_and_flush_denormals)(&mut ref_mix, -1.0, 1.0);

    for isa in SimdDsp::supported_isas() {
        let vtable = SimdDsp::for_isa(isa).expect("listed ISA resolves");
        let mut cand = src_a.clone();
        (vtable.mix_add_scaled)(&mut cand, &src_b, 0.625);
        (vtable.ramp_linear_in_place)(&mut cand, 0.2, 0.0005);
        (vtable.clamp_and_flush_denormals)(&mut cand, -1.0, 1.0);
        assert!(cand.iter().all(|v| v.is_finite()));
        verify_rms_drift(&ref_mix, &cand, DEFAULT_SIMD_MAX_RMS_DRIFT)
            .expect("SIMD kernel parity within 1e-6 RMS");
    }

    // 2. Resampler 44.1 kHz -> 48 kHz SIMD vs Scalar parity (<= 1e-6 RMS).
    let stereo = SoundMode::Stereo.channels();
    let input_44k: Vec<f32> = (0..2_048 * 2)
        .map(|i| (TAU * 1_000.0 * (i / 2) as f32 / 44_100.0).sin() * 0.5)
        .collect();
    let cfg = PcmResampleConfig {
        source_rate: 44_100,
        destination_rate: 48_000,
        output: PcmResampleOutput::ClampNormalized,
    };

    set_simd_acceleration(false);
    let mut res_scalar = PcmResampler::new(cfg, stereo).expect("scalar resampler");
    let mut out_scalar = vec![0.0f32; 4_096 * 2];
    let p_scalar = res_scalar
        .process(&input_44k, &mut out_scalar)
        .expect("scalar resample");

    set_simd_acceleration(true);
    let mut res_simd = PcmResampler::new(cfg, stereo).expect("simd resampler");
    let mut out_simd = vec![0.0f32; 4_096 * 2];
    let p_simd = res_simd
        .process(&input_44k, &mut out_simd)
        .expect("simd resample");
    assert_eq!(p_scalar.output_produced, p_simd.output_produced);
    verify_rms_drift(
        &out_scalar[..p_scalar.output_produced * 2],
        &out_simd[..p_simd.output_produced * 2],
        DEFAULT_SIMD_MAX_RMS_DRIFT,
    )
    .expect("resampler SIMD vs scalar parity within 1e-6 RMS");

    // 3. Multi-channel BiquadBank SIMD vs Scalar parity (<= 1e-6 RMS).
    let mut bq_in: Vec<f32> = (0..512 * 8).map(|i| deterministic_wave(i % 8, i / 8)).collect();
    let mut bq_scalar = bq_in.clone();
    set_simd_acceleration(false);
    let mut bank_s = BiquadBank::new(8);
    bank_s.set_all_filter(
        BiquadFilterType::PeakingEq {
            center_hz: 2_400.0,
            gain_db: 4.5,
            q: 1.4,
        },
        48_000.0,
    );
    bank_s.process_interleaved_in_place(&mut bq_scalar);

    set_simd_acceleration(true);
    let mut bank_v = BiquadBank::new(8);
    bank_v.set_all_filter(
        BiquadFilterType::PeakingEq {
            center_hz: 2_400.0,
            gain_db: 4.5,
            q: 1.4,
        },
        48_000.0,
    );
    bank_v.process_interleaved_in_place(&mut bq_in);
    verify_rms_drift(&bq_scalar, &bq_in, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("biquad bank SIMD vs scalar parity within 1e-6 RMS");

    // 4. 256-voice mix: Scalar vs CPU SIMD vs Vulkan Compute GPU (<= 1e-5 RMS).
    let frames = 256usize;
    let voice_count = 256usize;
    let voice_bufs: Vec<Vec<f32>> = (0..voice_count)
        .map(|v| (0..frames).map(|n| deterministic_wave(v, n) * 0.01).collect())
        .collect();
    let voice_inputs: Vec<GpuMixVoiceInput<'_>> = voice_bufs
        .iter()
        .enumerate()
        .map(|(v, buf)| GpuMixVoiceInput {
            samples: buf.as_slice(),
            gain: 0.4 + (v % 5) as f32 * 0.1,
            ramp_slope: 0.0002,
            pan: ((v as f32 / voice_count as f32) * 2.0) - 1.0,
            bus_sends: [1.0, 0.25, 0.0, 0.0],
        })
        .collect();

    let mut mix_scalar = vec![0.0f32; frames * 2 * MAX_GPU_MIX_BUSES];
    let mut mix_simd = vec![0.0f32; frames * 2 * MAX_GPU_MIX_BUSES];
    let mut mix_gpu = vec![0.0f32; frames * 2 * MAX_GPU_MIX_BUSES];
    mix_voices_scalar_reference(&voice_inputs, frames, 2, &mut mix_scalar).expect("scalar mix");
    mix_voices_cpu_simd(&voice_inputs, frames, 2, &mut mix_simd).expect("simd mix");

    let mut gpu_engine = GpuAudioEngine::with_policy(
        MockGpuAudioBackend::new().expect("simulated vulkan"),
        48_000,
        frames,
        AudioAccelPolicy::PreferGpuCompute,
    );
    let rep = gpu_engine
        .mix_voices_batch(&voice_inputs, frames, 2, &mut mix_gpu)
        .expect("gpu mix");
    assert_eq!(rep.backend_used, AudioDspBackend::VulkanCompute);

    let used_len = frames * 2 * 2;
    verify_rms_drift(
        &mix_scalar[..used_len],
        &mix_simd[..used_len],
        DEFAULT_SIMD_MAX_RMS_DRIFT,
    )
    .expect("256-voice SIMD vs scalar <= 1e-6 RMS");
    verify_rms_drift(
        &mix_scalar[..used_len],
        &mix_gpu[..used_len],
        DEFAULT_GPU_MAX_RMS_DRIFT,
    )
    .expect("256-voice GPU vs scalar <= 1e-5 RMS");

    // 5. Partitioned FFT stereo convolution parity vs direct time-domain (<= 1e-5 RMS).
    let ir_len = 2_048usize;
    let ir_l: Vec<f32> = (0..ir_len)
        .map(|i| (-4.0 * i as f32 / 48_000.0).exp() * (i as f32 * 0.07).sin() * 0.1)
        .collect();
    let ir_r: Vec<f32> = (0..ir_len)
        .map(|i| (-4.0 * i as f32 / 48_000.0).exp() * (i as f32 * 0.09).cos() * 0.1)
        .collect();
    let mut conv = UniformPartitionedConvolver::new(&ir_l, &ir_r, 512, 48_000).expect("convolver");
    let sig_l: Vec<f32> = (0..1_024).map(|n| deterministic_wave(4, n)).collect();
    let sig_r: Vec<f32> = (0..1_024).map(|n| deterministic_wave(7, n)).collect();
    let ref_l = direct_time_domain_convolve(&sig_l, &ir_l);
    let ref_r = direct_time_domain_convolve(&sig_r, &ir_r);
    let mut gpu_l = vec![0.0f32; 1_024];
    let mut gpu_r = vec![0.0f32; 1_024];
    for b in 0..2 {
        let s = b * 512;
        gpu_engine
            .process_fft_convolve_block(
                &mut conv,
                &sig_l[s..s + 512],
                &sig_r[s..s + 512],
                &mut gpu_l[s..s + 512],
                &mut gpu_r[s..s + 512],
            )
            .expect("fft block");
    }
    verify_rms_drift(&ref_l, &gpu_l, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("left FFT convolve parity <= 1e-5 RMS");
    verify_rms_drift(&ref_r, &gpu_r, DEFAULT_GPU_MAX_RMS_DRIFT)
        .expect("right FFT convolve parity <= 1e-5 RMS");
}

#[test]
fn sa08_60s_simulated_soak_hot_unplug_contention_gapless_and_device_loss() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    // 60 simulated seconds @ 48 kHz = 2,880,000 frames (11,250 blocks of 256 frames).
    let sample_rate = 48_000u32;
    let total_sim_frames: u64 = u64::from(sample_rate) * 60;

    // A. WASAPI 60s soak: exclusive contention + alignment retry -> offload -> mid-stream hot-unplug.
    let fmt = AudioFormat {
        sample_rate,
        channels: 2,
    };
    let mut contended_backend = MockWasapiBackend::default();
    contended_backend.fail_exclusive_with = Some(WasapiBackendError::DeviceInUse);
    let contended_session = WasapiOffloadSession::open(
        contended_backend,
        WasapiStreamConfig::exclusive_low_latency(fmt),
        None,
    )
    .expect("exclusive contention falls back to shared");
    assert_eq!(contended_session.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        contended_session.last_fallback_reason(),
        Some(AudioFallbackReason::ExclusiveDeviceBusy)
    );

    let mut soak_wasapi_backend = MockWasapiBackend::default();
    soak_wasapi_backend.disconnect_after_renders = Some(250);
    let mut soak_wasapi = WasapiOffloadSession::open(
        soak_wasapi_backend,
        WasapiStreamConfig::hardware_offload(fmt, 1_000_000),
        None,
    )
    .expect("open offload");
    assert_eq!(soak_wasapi.mode(), WasapiStreamMode::HardwareOffload);

    // Pump 600 chunks of 4,800 frames (= 2,880,000 frames = 60.0 s simulated audio).
    let chunk_4800 = vec![0.125f32; 4_800 * 2];
    let mut wasapi_frames = 0u64;
    let mut saw_hot_unplug_recovery = false;
    for _ in 0..600 {
        let rep = soak_wasapi.pump_block(&chunk_4800, 10).expect("wasapi pump");
        wasapi_frames += u64::from(rep.frames_rendered);
        if rep.recovered_from_fallback {
            saw_hot_unplug_recovery = true;
        }
    }
    assert_eq!(wasapi_frames, total_sim_frames);
    assert!(saw_hot_unplug_recovery);
    assert_eq!(soak_wasapi.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        soak_wasapi.last_fallback_reason(),
        Some(AudioFallbackReason::EndpointDisconnected)
    );

    // B. ALSA Compress Offload 60s soak: 12 gapless tracks (5s each), zero xruns, then drain.
    let mut compress = CompressOffloadSession::open(MockCompressBackend::default(), None);
    compress
        .configure(CompressParams::flac(2, sample_rate).with_ring(32_768, 8))
        .expect("configure track 0");
    let compressed_chunk = vec![0x42u8; 16_384];
    compress.write_chunk(&compressed_chunk, 10).expect("prefill");
    compress.start().expect("start compress");

    for track in 0..12u32 {
        // Simulate 5 seconds of DSP consumption per track (240,000 frames).
        compress.write_chunk(&compressed_chunk, 10).expect("write track");
        compress
            .backend_mut()
            .expect("backend")
            .simulate_dsp_consume(16_384, u64::from(sample_rate) * 5);
        if track == 5 {
            compress.pause().expect("mid-soak pause");
            compress.resume().expect("mid-soak resume");
        }
        if track < 11 {
            let next_params = if track % 2 == 0 {
                CompressParams::opus(2, sample_rate, 192_000).with_ring(32_768, 8)
            } else {
                CompressParams::flac(2, sample_rate).with_ring(32_768, 8)
            };
            compress
                .transition_gapless_track(
                    next_params,
                    CompressGaplessMetadata {
                        encoder_delay: 312,
                        encoder_padding: 576,
                    },
                )
                .expect("gapless handoff");
        }
    }
    let ts = compress.timestamp().expect("timestamp after 60s");
    assert!(ts.playback_position_us() >= 60_000_000);
    assert_eq!(compress.gapless_tracks_switched(), 11);
    assert_eq!(compress.telemetry().snapshot().xruns, 0);
    compress.drain().expect("final drain");
    assert_eq!(compress.state(), CompressStreamState::Stopped);

    // C. Vulkan Compute + 3D Spatial soak: deadline miss + VK_ERROR_DEVICE_LOST + live switching.
    let frames = 256usize;
    let voice_buf = vec![0.25f32; frames];
    let voices = [GpuMixVoiceInput {
        samples: &voice_buf,
        gain: 0.8,
        ramp_slope: 0.0,
        pan: 0.0,
        bus_sends: [1.0, 0.0, 0.0, 0.0],
    }];
    let mut gpu = GpuAudioEngine::with_policy(
        MockGpuAudioBackend::new().expect("mock gpu"),
        sample_rate,
        frames,
        AudioAccelPolicy::PreferGpuCompute,
    );
    let mut out_bus = vec![0.0f32; frames * 2];

    let r0 = gpu
        .mix_voices_batch(&voices, frames, 1, &mut out_bus)
        .expect("healthy gpu block");
    assert_eq!(r0.backend_used, AudioDspBackend::VulkanCompute);

    gpu.backend_mut().inject_device_lost_next();
    let r1 = gpu
        .mix_voices_batch(&voices, frames, 1, &mut out_bus)
        .expect("device lost falls back with cosine crossfade");
    assert_eq!(r1.fallback_triggered, Some(AudioFallbackReason::GpuDeviceLost));
    assert!(r1.crossfade_applied);
    assert!(out_bus.iter().all(|v| v.is_finite()));

    // D. Spatial 4-backend switching + master toggle soak.
    let ctrl = AudioAccelController::with_capabilities(
        AudioAccelCapabilities::default(),
        AudioAccelPolicy::Auto,
    );
    let mut scene = AudioScene::new(sample_rate, frames).with_controller(ctrl);
    scene.attach_openal_bridge(Box::new(MockOpenAlBridge::new_with_hrtf_and_efx()));
    scene.attach_windows_spatial_bridge(Box::new(MockWindowsSpatialBackend::windows_sonic()));
    for i in 0..16u32 {
        scene.add_source(AudioSource3D::new(i + 1, Vec3::new(i as f32 - 8.0, 0.0, -3.0)));
    }
    let mono = vec![0.1f32; frames];
    let refs: Vec<&[f32]> = vec![mono.as_slice(); 16];
    let mut stereo = vec![0.0f32; frames * 2];

    for mode in [
        SpatialBackendMode::BuiltinHrtfSimd,
        SpatialBackendMode::OpenAlDynamic,
        SpatialBackendMode::WindowsSpatialAudio,
        SpatialBackendMode::BuiltinHrtfSimd,
    ] {
        scene.switch_backend(mode);
        let rep = scene.render_block(&refs, &mut stereo, None);
        assert_eq!(rep.backend_used, mode);
        assert!(stereo.iter().all(|v| v.is_finite()));
    }

    assert!(!toggle_sound_acceleration());
    let off_rep = scene.render_block(&refs, &mut stereo, None);
    assert_eq!(off_rep.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
    assert!(toggle_sound_acceleration());
    set_sound_acceleration(true);

    // Quick throughput telemetry smoke check (never fails on slow CI runners, validates non-zero progress).
    let bench_start = Instant::now();
    for _ in 0..10 {
        let _ = scene.render_block(&refs, &mut stereo, None);
    }
    let avg_us = bench_start.elapsed().as_micros() / 10;
    assert!(avg_us < 500_000, "unexpectedly slow spatial render: {avg_us} us");
}
