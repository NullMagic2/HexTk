//! Integration tests for SA02: Explicit multi-arch SIMD DSP kernels,
//! cross-ISA parity vs scalar reference, transparent audio_process integration,
//! and real-time block latency verification.

#![deny(unsafe_code)]

use hex_toolkit::audio::{ChannelControl, SoundMode, Volume};
use hextk_audio::{
    DEFAULT_SIMD_MAX_RMS_DRIFT, PcmMixInput, PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer,
    PcmMixingPlan, PcmProcessingPlan, PcmRoutingMatrix, SimdDsp, SimdIsa, reset_sound_acceleration,
    set_simd_acceleration, set_sound_acceleration, verify_rms_drift,
};
use std::time::Instant;

fn make_signal(len: usize, seed: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let phase = (i as f32 * 0.137) + (seed as f32 * 0.71);
        out.push((phase.sin() * 0.65) + ((phase * 2.3).cos() * 0.25));
    }
    out
}

#[test]
fn all_supported_simd_isas_match_scalar_reference_within_1e6_rms() {
    let scalar = SimdDsp::scalar();
    let isas = SimdDsp::supported_isas();
    assert!(isas.contains(&SimdIsa::Scalar));

    let lengths = [0usize, 1, 3, 4, 7, 8, 15, 16, 17, 63, 64, 65, 255, 256, 257, 1031];
    for isa in isas {
        let vt = SimdDsp::for_isa(isa).expect("listed ISA must resolve");
        assert_eq!(vt.isa, isa);

        for &len in &lengths {
            let src = make_signal(len, 1);
            let base = make_signal(len, 2);

            // 1. mix_add_scaled (f32)
            let mut ref_mix = base.clone();
            let mut simd_mix = base.clone();
            (scalar.mix_add_scaled)(&mut ref_mix, &src, 0.37);
            (vt.mix_add_scaled)(&mut simd_mix, &src, 0.37);
            verify_rms_drift(&ref_mix, &simd_mix, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("mix_add_scaled {isa} len={len}: {e}"));

            // 2. mix_add_scaled_f64
            let mut ref_mix64: Vec<f64> = base.iter().map(|&v| f64::from(v)).collect();
            let mut simd_mix64 = ref_mix64.clone();
            (scalar.mix_add_scaled_f64)(&mut ref_mix64, &src, 0.425);
            (vt.mix_add_scaled_f64)(&mut simd_mix64, &src, 0.425);
            let ref_f32: Vec<f32> = ref_mix64.iter().map(|&v| v as f32).collect();
            let simd_f32: Vec<f32> = simd_mix64.iter().map(|&v| v as f32).collect();
            verify_rms_drift(&ref_f32, &simd_f32, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("mix_add_scaled_f64 {isa} len={len}: {e}"));

            // 3. scale_in_place & scale_into
            let mut ref_sc = src.clone();
            let mut simd_sc = src.clone();
            (scalar.scale_in_place)(&mut ref_sc, 0.73);
            (vt.scale_in_place)(&mut simd_sc, 0.73);
            verify_rms_drift(&ref_sc, &simd_sc, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("scale_in_place {isa} len={len}: {e}"));

            let mut ref_out = vec![0.0f32; len];
            let mut simd_out = vec![0.0f32; len];
            (scalar.scale_into)(&mut ref_out, &src, 0.73);
            (vt.scale_into)(&mut simd_out, &src, 0.73);
            verify_rms_drift(&ref_out, &simd_out, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("scale_into {isa} len={len}: {e}"));

            // 4. ramp_linear_in_place & ramp_linear_into
            let mut ref_rp = src.clone();
            let mut simd_rp = src.clone();
            (scalar.ramp_linear_in_place)(&mut ref_rp, 0.1, 0.0008);
            (vt.ramp_linear_in_place)(&mut simd_rp, 0.1, 0.0008);
            verify_rms_drift(&ref_rp, &simd_rp, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("ramp_linear_in_place {isa} len={len}: {e}"));

            let mut ref_rp_out = vec![0.0f32; len];
            let mut simd_rp_out = vec![0.0f32; len];
            (scalar.ramp_linear_into)(&mut ref_rp_out, &src, 0.9, -0.0005);
            (vt.ramp_linear_into)(&mut simd_rp_out, &src, 0.9, -0.0005);
            verify_rms_drift(&ref_rp_out, &simd_rp_out, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("ramp_linear_into {isa} len={len}: {e}"));

            // 5. clamp_and_flush_denormals
            let mut ref_cl: Vec<f32> = src.iter().map(|&v| v * 1.8).collect();
            if len > 0 {
                ref_cl[0] = 1.0e-41;
            }
            let mut simd_cl = ref_cl.clone();
            (scalar.clamp_and_flush_denormals)(&mut ref_cl, -1.0, 1.0);
            (vt.clamp_and_flush_denormals)(&mut simd_cl, -1.0, 1.0);
            assert_eq!(ref_cl, simd_cl, "clamp_and_flush_denormals {isa} len={len}");
            if len > 0 {
                assert_eq!(simd_cl[0], 0.0, "denormal must flush to zero");
            }

            // 6. encode_f32_to_i16 & decode_i16_to_f32
            let mut ref_i16 = vec![0i16; len];
            let mut simd_i16 = vec![0i16; len];
            (scalar.encode_f32_to_i16)(&src, &mut ref_i16);
            (vt.encode_f32_to_i16)(&src, &mut simd_i16);
            for (idx, (&r, &s)) in ref_i16.iter().zip(&simd_i16).enumerate() {
                assert!(
                    (i32::from(r) - i32::from(s)).abs() <= 1,
                    "encode_f32_to_i16 {isa} len={len} idx={idx}: scalar={r} simd={s}"
                );
            }

            let mut ref_dec = vec![0.0f32; len];
            let mut simd_dec = vec![0.0f32; len];
            (scalar.decode_i16_to_f32)(&ref_i16, &mut ref_dec);
            (vt.decode_i16_to_f32)(&ref_i16, &mut simd_dec);
            verify_rms_drift(&ref_dec, &simd_dec, DEFAULT_SIMD_MAX_RMS_DRIFT)
                .unwrap_or_else(|e| panic!("decode_i16_to_f32 {isa} len={len}: {e}"));

            // 7. dot_product_f32
            let ref_dot = (scalar.dot_product_f32)(&src, &base);
            let simd_dot = (vt.dot_product_f32)(&src, &base);
            let tol = 1e-4f32.max(ref_dot.abs() * 1e-5);
            assert!(
                (ref_dot - simd_dot).abs() <= tol,
                "dot_product_f32 {isa} len={len}: scalar={ref_dot} simd={simd_dot}"
            );
        }

        // 8. Stereo deinterleave / interleave roundtrip
        for frames in [0usize, 1, 3, 4, 7, 8, 15, 16, 257] {
            let interleaved = make_signal(frames * 2, 7);
            let mut ref_l = vec![0.0f32; frames];
            let mut ref_r = vec![0.0f32; frames];
            let mut simd_l = vec![0.0f32; frames];
            let mut simd_r = vec![0.0f32; frames];
            (scalar.deinterleave_stereo)(&interleaved, &mut ref_l, &mut ref_r);
            (vt.deinterleave_stereo)(&interleaved, &mut simd_l, &mut simd_r);
            assert_eq!(ref_l, simd_l, "deinterleave left {isa} frames={frames}");
            assert_eq!(ref_r, simd_r, "deinterleave right {isa} frames={frames}");

            let mut rebuilt = vec![0.0f32; frames * 2];
            (vt.interleave_stereo)(&simd_l, &simd_r, &mut rebuilt);
            assert_eq!(interleaved, rebuilt, "interleave roundtrip {isa} frames={frames}");
        }
    }
}

#[test]
fn pcm_mixer_and_processing_plan_transparently_honor_simd_toggle() {
    reset_sound_acceleration();
    let stereo = SoundMode::Stereo.channels();
    let identity = PcmRoutingMatrix::new(stereo, stereo, &[1.0, 0.0, 0.0, 1.0]).unwrap();
    assert!(identity.is_identity());

    let sources: Vec<PcmMixSourcePlan> = (0..8)
        .map(|i| PcmMixSourcePlan {
            routing: identity.clone(),
            gain: Volume::new(0.08 + (i as f32 * 0.005)).unwrap(),
        })
        .collect();
    let plan = PcmMixingPlan::new(
        stereo,
        &sources,
        Volume::new(0.85).unwrap(),
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap();
    let mut mixer = PcmMixer::new(plan, 256).unwrap();
    let bufs: Vec<Vec<f32>> = (0..8).map(|i| make_signal(512, 10 + i)).collect();
    let inputs: Vec<PcmMixInput<'_>> = bufs
        .iter()
        .map(|b| PcmMixInput {
            channels: stereo,
            samples: b.as_slice(),
        })
        .collect();

    set_simd_acceleration(true);
    let mut out_simd = vec![0.0f32; 512];
    mixer.process_into(&inputs, 256, &mut out_simd).unwrap();

    set_simd_acceleration(false);
    assert_eq!(SimdDsp::active().isa, SimdIsa::Scalar);
    let mut out_scalar = vec![0.0f32; 512];
    mixer.process_into(&inputs, 256, &mut out_scalar).unwrap();

    verify_rms_drift(&out_scalar, &out_simd, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("PcmMixer SIMD vs scalar parity");

    // Verify PcmProcessingPlan uniform gain matches across master toggle off/on.
    let controls = [
        ChannelControl {
            position: stereo[0],
            volume: Volume::new(0.6).unwrap(),
            muted: false,
        },
        ChannelControl {
            position: stereo[1],
            volume: Volume::new(0.6).unwrap(),
            muted: false,
        },
    ];
    let proc_plan = PcmProcessingPlan::new(Volume::new(0.75).unwrap(), &controls).unwrap();
    let mut p_simd = make_signal(512, 99);
    let mut p_scalar = p_simd.clone();

    set_sound_acceleration(true);
    set_simd_acceleration(true);
    proc_plan.process_in_place(&mut p_simd).unwrap();

    set_sound_acceleration(false);
    assert_eq!(SimdDsp::active().isa, SimdIsa::Scalar);
    proc_plan.process_in_place(&mut p_scalar).unwrap();

    verify_rms_drift(&p_scalar, &p_simd, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("PcmProcessingPlan SIMD vs scalar parity");

    reset_sound_acceleration();
}

#[test]
fn simd_64_voice_8ch_mix_block_meets_realtime_budget() {
    reset_sound_acceleration();
    let samples_per_block = 256 * 8; // 256 frames x 8 channels
    let voices: Vec<Vec<f32>> = (0..64).map(|i| make_signal(samples_per_block, i)).collect();
    let mut dst = vec![0.0f32; samples_per_block];

    let vt = SimdDsp::active();
    // Warmup
    for v in &voices {
        (vt.mix_add_scaled)(&mut dst, v, 0.015);
    }

    let iters = 20u32;
    let t0 = Instant::now();
    for _ in 0..iters {
        dst.fill(0.0);
        for v in &voices {
            (vt.mix_add_scaled)(&mut dst, v, 0.015);
        }
    }
    let avg_us = t0.elapsed().as_micros() / u128::from(iters);
    let max_budget_us = if cfg!(debug_assertions) { 10_000 } else { 150 };
    assert!(
        avg_us <= max_budget_us,
        "64-voice 8ch mix took {avg_us} us/block on {} (budget <= {max_budget_us} us)",
        vt.isa
    );
}
