//! SA07 verification tests: Embedded KEMAR HRTF, 3D AudioScene acoustics (Doppler, cones,
//! rolloff, air absorption), dynamic OpenAL & Windows Spatial Audio bridges, seamless live
//! backend switching, and 128-source SIMD vs GPU parity.

#![deny(unsafe_code)]

use hex_toolkit::{
    AUDIO_OBJECT_TYPE_7_1_4_BED, AUDIO_OBJECT_TYPE_DYNAMIC, IID_ISPATIAL_AUDIO_CLIENT,
    IID_ISPATIAL_AUDIO_OBJECT, IID_ISPATIAL_AUDIO_OBJECT_RENDER_STREAM,
    SpatialAudioClientCapabilities, clamp_dynamic_object_budget, probe_windows_spatial_audio_caps,
};
use hextk_audio::{
    AudioAccelCapabilities, AudioAccelController, AudioAccelPolicy, AudioFallbackReason,
    AudioListener, AudioScene, AudioSource3D, DistanceModel, GpuAudioEngine, HRTF_AZIMUTH_COUNT,
    HRTF_ELEVATION_COUNT, HRTF_TAP_COUNT, HrtfDataset, HrtfSample, MockGpuAudioBackend,
    MockOpenAlBridge, MockWindowsSpatialBackend, SoundCone, SpatialBackendMode, Vec3,
    evaluate_source_3d, probe_openal_caps, reset_sound_acceleration, set_sound_acceleration,
    set_spatial_hardware_acceleration, verify_rms_drift, woodworth_itd_samples,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Mutex;

static GLOBAL_ACCEL_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn sa07_embedded_kemar_hrtf_itd_ild_and_custom_table() {
    let dataset = HrtfDataset::embedded_kemar(48_000);
    assert_eq!(dataset.sample_rate(), 48_000);
    assert_eq!(
        dataset.entry_count(),
        HRTF_ELEVATION_COUNT * HRTF_AZIMUTH_COUNT
    );
    assert!(dataset.table_bytes() > 64_000);

    // Source directly to the listener's right (+PI/2): left ear is delayed and quieter.
    let (itd_l, itd_r) = woodworth_itd_samples(FRAC_PI_2, 0.0, 48_000);
    assert!(itd_l > 25.0 && itd_l < 40.0, "expected ~31.5 samples ITD, got {itd_l}");
    assert_eq!(itd_r, 0.0);

    let right_sample = dataset.sample_direction(FRAC_PI_2, 0.0);
    let left_energy: f32 = right_sample.hrir_left.iter().map(|v| v * v).sum();
    let right_energy: f32 = right_sample.hrir_right.iter().map(|v| v * v).sum();
    assert!(
        right_energy > left_energy * 2.5,
        "ipsilateral right ear should have stronger energy than shadowed left ear"
    );
    assert!(right_sample.itd_delay_l > 25.0);
    assert!(right_sample.itd_delay_r < 0.1);

    // Source directly in front (0 rad): symmetric left/right ITD and energy.
    let front = dataset.sample_direction(0.0, 0.0);
    let front_l: f32 = front.hrir_left.iter().map(|v| v * v).sum();
    let front_r: f32 = front.hrir_right.iter().map(|v| v * v).sum();
    assert!((front_l - front_r).abs() < 1e-4);
    assert!((front.itd_delay_l - front.itd_delay_r).abs() < 1e-4);

    // Verify custom SOFA/table injection works cleanly.
    let custom = HrtfDataset::from_custom_table(48_000, vec![0.0], 2, vec![HrtfSample::default(); 2])
        .expect("valid custom table");
    assert_eq!(custom.entry_count(), 2);
    assert!(HrtfDataset::from_custom_table(48_000, vec![0.0], 2, vec![]).is_none());
}

#[test]
fn sa07_distance_models_cones_doppler_and_air_absorption() {
    let listener = AudioListener::default();

    // Distance rolloff models.
    let inv_near = DistanceModel::InverseClamped.attenuation(1.0, 1.0, 50.0, 1.0);
    let inv_far = DistanceModel::InverseClamped.attenuation(10.0, 1.0, 50.0, 1.0);
    assert!((inv_near - 1.0).abs() < 1e-5);
    assert!(inv_far < 0.12 && inv_far > 0.08);

    let lin_mid = DistanceModel::LinearClamped.attenuation(25.5, 1.0, 50.0, 1.0);
    assert!((lin_mid - 0.5).abs() < 0.02);

    let exp_far = DistanceModel::ExponentialClamped.attenuation(4.0, 1.0, 50.0, 2.0);
    assert!((exp_far - 0.0625).abs() < 1e-4);

    // Directional cone attenuation.
    let cone = SoundCone::from_degrees(60.0, 120.0, 0.25);
    let mut src = AudioSource3D::new(1, Vec3::new(0.0, 0.0, -5.0));
    src.cone = cone;
    // Pointing straight at listener (+Z from -5 to 0).
    src.direction = Vec3::new(0.0, 0.0, 1.0);
    let eval_on_axis = evaluate_source_3d(&listener, &src, DistanceModel::InverseClamped);
    assert!((eval_on_axis.cone_gain - 1.0).abs() < 1e-4);

    // Pointing away from listener (-Z).
    src.direction = Vec3::new(0.0, 0.0, -1.0);
    let eval_off_axis = evaluate_source_3d(&listener, &src, DistanceModel::InverseClamped);
    assert!((eval_off_axis.cone_gain - 0.25).abs() < 1e-4);

    // Doppler pitch shift: approaching source -> pitch > 1.0; receding -> pitch < 1.0.
    src.velocity = Vec3::new(0.0, 0.0, 34.33); // moving +Z toward listener at origin
    let eval_approach = evaluate_source_3d(&listener, &src, DistanceModel::InverseClamped);
    assert!(eval_approach.doppler_pitch_ratio > 1.08);

    src.velocity = Vec3::new(0.0, 0.0, -34.33); // moving -Z away from listener
    let eval_recede = evaluate_source_3d(&listener, &src, DistanceModel::InverseClamped);
    assert!(eval_recede.doppler_pitch_ratio < 0.92);

    // Air absorption attenuates high-frequency (10 kHz) tone strongly at 60 m vs 1 m.
    let frames = 256;
    let tone_10k: Vec<f32> = (0..frames)
        .map(|i| (TAU * 10_000.0 * i as f32 / 48_000.0).sin())
        .collect();

    let mut near_scene = AudioScene::new(48_000, frames);
    near_scene.set_distance_model(DistanceModel::None);
    near_scene.add_source(AudioSource3D::new(1, Vec3::new(0.0, 0.0, -0.5)));
    let mut near_out = vec![0.0f32; frames * 2];
    for _ in 0..3 {
        near_scene.render_block(&[&tone_10k], &mut near_out, None);
    }

    let mut far_scene = AudioScene::new(48_000, frames);
    far_scene.set_distance_model(DistanceModel::None);
    far_scene.add_source(AudioSource3D::new(1, Vec3::new(0.0, 0.0, -60.0)));
    let mut far_out = vec![0.0f32; frames * 2];
    for _ in 0..3 {
        far_scene.render_block(&[&tone_10k], &mut far_out, None);
    }

    let near_rms = (near_out.iter().map(|v| v * v).sum::<f32>() / near_out.len() as f32).sqrt();
    let far_rms = (far_out.iter().map(|v| v * v).sum::<f32>() / far_out.len() as f32).sqrt();
    assert!(
        far_rms < near_rms * 0.45,
        "air absorption should strongly damp 10 kHz at 60 m (near={near_rms}, far={far_rms})"
    );
}

#[test]
fn sa07_seamless_backend_switching_openal_windows_and_toggles() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    // Verify Windows Spatial Audio COM GUIDs, object budgeting, and safe host probes.
    assert_eq!(IID_ISPATIAL_AUDIO_CLIENT.data1, 0xBBF8_E066);
    assert_eq!(IID_ISPATIAL_AUDIO_OBJECT_RENDER_STREAM.data1, 0xBAB5_F473);
    assert_eq!(IID_ISPATIAL_AUDIO_OBJECT.data1, 0xDDE2_8967);
    assert_eq!(clamp_dynamic_object_budget(140, 128), (128, 12));
    assert_eq!(clamp_dynamic_object_budget(64, 128), (64, 0));
    let _win_probe = probe_windows_spatial_audio_caps();
    let _oal_probe = probe_openal_caps();

    let atmos = SpatialAudioClientCapabilities::dolby_atmos_profile();
    assert!(atmos.dolby_atmos_available);
    assert_eq!(atmos.supported_static_object_mask, AUDIO_OBJECT_TYPE_7_1_4_BED);
    assert_eq!(AUDIO_OBJECT_TYPE_DYNAMIC, 1);

    let frames = 256;
    let controller = AudioAccelController::with_capabilities(
        AudioAccelCapabilities::default(),
        AudioAccelPolicy::Auto,
    );
    let mut scene = AudioScene::new(48_000, frames).with_controller(controller.clone());
    scene.attach_openal_bridge(Box::new(MockOpenAlBridge::new_with_hrtf_and_efx()));
    scene.attach_windows_spatial_bridge(Box::new(MockWindowsSpatialBackend::dolby_atmos()));

    let mut inputs = Vec::new();
    for idx in 0..136u32 {
        let angle = (idx as f32 / 136.0) * TAU;
        let mut src = AudioSource3D::new(idx + 1, Vec3::new(angle.sin() * 4.0, 0.2, -angle.cos() * 4.0));
        src.reverb_send = 0.25;
        scene.add_source(src);
        let buf: Vec<f32> = (0..frames)
            .map(|n| ((n as f32 * 0.05) + idx as f32 * 0.1).sin() * 0.02)
            .collect();
        inputs.push(buf);
    }
    let input_refs: Vec<&[f32]> = inputs.iter().map(Vec::as_slice).collect();
    let mut out_stereo = vec![0.0f32; frames * 2];
    let mut out_reverb = vec![0.0f32; frames * 2];

    // 1. Built-in SIMD HRTF.
    let rep_simd = scene.render_block(&input_refs, &mut out_stereo, Some(&mut out_reverb));
    assert_eq!(rep_simd.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
    assert_eq!(rep_simd.sources_rendered, 136);
    assert!(out_stereo.iter().all(|v| v.is_finite()));
    assert!(out_reverb.iter().any(|v| v.abs() > 1e-5));

    // 2. Seamless live switch to Dynamic OpenAL bridge.
    assert_eq!(
        scene.switch_backend(SpatialBackendMode::OpenAlDynamic),
        SpatialBackendMode::OpenAlDynamic
    );
    let rep_oal = scene.render_block(&input_refs, &mut out_stereo, None);
    assert_eq!(rep_oal.backend_used, SpatialBackendMode::OpenAlDynamic);
    assert_eq!(rep_oal.fallback_triggered, None);

    // 3. Seamless live switch to Windows Spatial Audio (136 sources -> 128 dynamic + 8 overflow).
    assert_eq!(
        scene.switch_backend(SpatialBackendMode::WindowsSpatialAudio),
        SpatialBackendMode::WindowsSpatialAudio
    );
    let rep_win = scene.render_block(&input_refs, &mut out_stereo, None);
    assert_eq!(rep_win.backend_used, SpatialBackendMode::WindowsSpatialAudio);
    let pass = rep_win.windows_pass.expect("windows pass report");
    assert_eq!(pass.dynamic_objects_active, 128);
    assert_eq!(pass.overflow_objects_folded, 8);
    assert_eq!(pass.frames_submitted, frames as u32);

    // 4. Disabling spatial hardware toggle transparently falls back to BuiltinHrtfSimd.
    set_spatial_hardware_acceleration(false);
    let rep_toggle_off = scene.render_block(&input_refs, &mut out_stereo, None);
    assert_eq!(rep_toggle_off.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
    set_spatial_hardware_acceleration(true);

    // 5. Disabling master sound acceleration also bypasses spatial hardware cleanly.
    set_sound_acceleration(false);
    let rep_master_off = scene.render_block(&input_refs, &mut out_stereo, None);
    assert_eq!(rep_master_off.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
    reset_sound_acceleration();

    // 6. Disconnect fault on OpenAL bridge falls back cleanly and notifies AudioAccelController.
    let mut broken_oal = MockOpenAlBridge::new_with_hrtf_and_efx();
    broken_oal.disconnected = true;
    scene.attach_openal_bridge(Box::new(broken_oal));
    scene.switch_backend(SpatialBackendMode::OpenAlDynamic);
    let rep_fallback = scene.render_block(&input_refs, &mut out_stereo, None);
    assert_eq!(rep_fallback.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
    assert_eq!(
        rep_fallback.fallback_triggered,
        Some(AudioFallbackReason::SpatialBackendUnavailable)
    );
    assert!(controller.telemetry().snapshot().fallback_transitions >= 1);
}

#[test]
fn sa07_128_moving_sources_simd_vs_gpu_parity() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let frames = 256;
    let source_count = 128usize;

    let mut scene_simd = AudioScene::new(48_000, frames);
    let mut scene_gpu = AudioScene::new(48_000, frames);
    scene_gpu.switch_backend(SpatialBackendMode::BuiltinHrtfGpu);

    let mut inputs = Vec::with_capacity(source_count);
    for i in 0..source_count {
        let theta = (i as f32 / source_count as f32) * TAU;
        let elev = ((i % 7) as f32 - 3.0) * 0.4;
        let mut src = AudioSource3D::new(
            (i + 1) as u32,
            Vec3::new(theta.sin() * 6.0, elev, -theta.cos() * 6.0),
        );
        src.velocity = Vec3::new(-theta.cos() * 5.0, 0.0, -theta.sin() * 5.0);
        src.gain = 0.08;
        scene_simd.add_source(src);
        scene_gpu.add_source(src);

        let freq = 220.0 + (i as f32) * 11.0;
        let samples: Vec<f32> = (0..frames)
            .map(|n| (TAU * freq * n as f32 / 48_000.0).sin())
            .collect();
        inputs.push(samples);
    }
    let input_refs: Vec<&[f32]> = inputs.iter().map(Vec::as_slice).collect();

    let mut gpu_engine = GpuAudioEngine::with_policy(
        MockGpuAudioBackend::new().expect("simulated vulkan backend"),
        48_000,
        frames,
        AudioAccelPolicy::PreferGpuCompute,
    );
    let mut out_simd = vec![0.0f32; frames * 2];
    let mut out_gpu = vec![0.0f32; frames * 2];

    // Render 2 consecutive blocks while moving all 128 sources along their orbits.
    for step in 0..2 {
        for i in 0..source_count {
            let theta = (i as f32 / source_count as f32) * TAU + (step as f32) * 0.05;
            let pos = Vec3::new(theta.sin() * 6.0, 0.0, -theta.cos() * 6.0);
            scene_simd.source_mut(i).expect("src").position = pos;
            scene_gpu.source_mut(i).expect("src").position = pos;
        }
        let r_simd = scene_simd.render_block(&input_refs, &mut out_simd, None);
        let r_gpu = scene_gpu.render_block_with_gpu(&input_refs, &mut out_gpu, None, &mut gpu_engine);

        assert_eq!(r_simd.backend_used, SpatialBackendMode::BuiltinHrtfSimd);
        assert_eq!(r_gpu.backend_used, SpatialBackendMode::BuiltinHrtfGpu);
        assert_eq!(r_simd.sources_rendered, source_count);
        assert_eq!(r_gpu.sources_rendered, source_count);
    }

    assert_eq!(HRTF_TAP_COUNT, 64);
    let parity = verify_rms_drift(&out_simd, &out_gpu, 1e-4)
        .expect("128-source SIMD and GPU HRTF outputs should match within 1e-4 RMS");
    assert!(parity.rms_error <= 1e-4, "rms_error={}", parity.rms_error);
}
