//! Integration tests for SA03: SIMD 64-tap windowed-sinc resampler and
//! multi-channel SIMD BiquadBank / BiquadCascade filter bank.

#![deny(unsafe_code)]

use hex_toolkit::audio::SoundMode;
use hextk_audio::{
    BiquadBank, BiquadCascade, BiquadFilterType, DEFAULT_SIMD_MAX_RMS_DRIFT, PcmResampleConfig,
    PcmResampleOutput, PcmResampleState, PcmResampler, SimdDsp, reset_sound_acceleration,
    set_simd_acceleration, verify_rms_drift,
};
use std::f32::consts::TAU;
use std::sync::Mutex;

static GLOBAL_SIMD_LOCK: Mutex<()> = Mutex::new(());

fn sine_wave(frames: usize, channels: usize, freq_hz: f32, sample_rate: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * channels);
    for n in 0..frames {
        let base = (TAU * freq_hz * n as f32 / sample_rate).sin() * 0.7;
        for ch in 0..channels {
            let phase_shift = if ch % 2 == 0 { base } else { (TAU * freq_hz * n as f32 / sample_rate + 0.4).sin() * 0.6 };
            out.push(phase_shift);
        }
    }
    out
}

fn rms_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

fn run_resampler(src_rate: u32, dst_rate: u32, input: &[f32]) -> Vec<f32> {
    let stereo = SoundMode::Stereo.channels();
    let cfg = PcmResampleConfig {
        source_rate: src_rate,
        destination_rate: dst_rate,
        output: PcmResampleOutput::ClampNormalized,
    };
    let mut resampler = PcmResampler::new(cfg, stereo).expect("create resampler");
    let mut out = Vec::new();
    let mut chunk_out = vec![0.0f32; 512 * 2];
    let mut offset = 0usize;
    while offset < input.len() {
        let progress = resampler
            .process(&input[offset..], &mut chunk_out)
            .expect("process");
        out.extend_from_slice(&chunk_out[..progress.output_produced * 2]);
        offset += progress.input_consumed * 2;
        if progress.input_consumed == 0 && progress.output_produced == 0 {
            break;
        }
    }
    while resampler.state() != PcmResampleState::Finished {
        let progress = resampler.finish(&mut chunk_out).expect("finish");
        out.extend_from_slice(&chunk_out[..progress.output_produced * 2]);
    }
    out
}

#[test]
fn dot_product_64_matches_scalar_across_all_supported_isas() {
    let scalar = SimdDsp::scalar();
    let mut a = [0.0f32; 64];
    let mut b = [0.0f32; 64];
    for i in 0..64 {
        a[i] = ((i as f32) * 0.23).sin() * 0.8;
        b[i] = ((i as f32) * 0.17 + 0.5).cos() * 0.05;
    }
    let ref_val = (scalar.dot_product_64)(&a, &b);
    for isa in SimdDsp::supported_isas() {
        let vt = SimdDsp::for_isa(isa).unwrap();
        let val = (vt.dot_product_64)(&a, &b);
        assert!(
            (ref_val - val).abs() <= 1e-6,
            "dot_product_64 drift on {isa}: ref={ref_val} got={val}"
        );
    }
}

#[test]
fn simd_resampler_matches_scalar_reference_within_1e6_rms() {
    let _guard = GLOBAL_SIMD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();
    let pairs = [(44_100u32, 48_000u32), (48_000, 192_000), (96_000, 44_100)];
    for (src_rate, dst_rate) in pairs {
        let input = sine_wave(1024, 2, 1_000.0, src_rate as f32);

        set_simd_acceleration(true);
        let simd_out = run_resampler(src_rate, dst_rate, &input);

        set_simd_acceleration(false);
        let scalar_out = run_resampler(src_rate, dst_rate, &input);

        assert_eq!(simd_out.len(), scalar_out.len());
        verify_rms_drift(&scalar_out, &simd_out, DEFAULT_SIMD_MAX_RMS_DRIFT)
            .unwrap_or_else(|e| panic!("resampler {src_rate}->{dst_rate}: {e}"));
    }
    reset_sound_acceleration();
}

#[test]
fn simd_resampler_preserves_stopband_rejection_on_downsampling() {
    let _guard = GLOBAL_SIMD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();
    // 18 kHz tone at 48 kHz is well above the 11.025 kHz Nyquist when downsampling to 22.05 kHz.
    let high_tone = sine_wave(2048, 2, 18_000.0, 48_000.0);

    set_simd_acceleration(true);
    let downsampled_simd = run_resampler(48_000, 22_050, &high_tone);
    set_simd_acceleration(false);
    let downsampled_scalar = run_resampler(48_000, 22_050, &high_tone);
    reset_sound_acceleration();

    let in_rms = rms_level(&high_tone);
    let simd_db = 20.0 * (rms_level(&downsampled_simd[200..downsampled_simd.len() - 200]) / in_rms).max(1e-12).log10();
    let scalar_db = 20.0 * (rms_level(&downsampled_scalar[200..downsampled_scalar.len() - 200]) / in_rms).max(1e-12).log10();
    assert!(
        simd_db <= -80.0,
        "expected strong Blackman-sinc stopband rejection, got {simd_db:.1} dB"
    );
    assert!(
        (simd_db - scalar_db).abs() <= 0.1,
        "SIMD stopband ({simd_db:.2} dB) diverged from scalar ({scalar_db:.2} dB)"
    );
}

#[test]
fn biquad_bank_frequency_response_and_simd_vs_scalar_parity() {
    let _guard = GLOBAL_SIMD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();
    let sr = 48_000.0f32;

    // 1. LowPass at 1 kHz: passes 100 Hz, strongly attenuates 16 kHz.
    let low_sig = sine_wave(2048, 2, 100.0, sr);
    let high_sig = sine_wave(2048, 2, 16_000.0, sr);
    let mut lpf_simd = BiquadBank::new(2);
    lpf_simd.set_all_filter(BiquadFilterType::LowPass { cutoff_hz: 1_000.0, q: 0.7071 }, sr);
    let mut lpf_scalar = lpf_simd.clone();

    set_simd_acceleration(true);
    let mut low_out = low_sig.clone();
    lpf_simd.process_interleaved_in_place(&mut low_out);
    assert!(rms_level(&low_out[512..]) > 0.9 * rms_level(&low_sig[512..]));

    lpf_simd.reset_state();
    let mut high_out_simd = high_sig.clone();
    lpf_simd.process_interleaved_in_place(&mut high_out_simd);
    let lpf_atten_db = 20.0 * (rms_level(&high_out_simd[512..]) / rms_level(&high_sig[512..])).max(1e-12).log10();
    assert!(lpf_atten_db < -35.0, "LPF attenuation only {lpf_atten_db:.1} dB");

    set_simd_acceleration(false);
    let mut high_out_scalar = high_sig.clone();
    lpf_scalar.process_interleaved_in_place(&mut high_out_scalar);
    verify_rms_drift(&high_out_scalar, &high_out_simd, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("BiquadBank SIMD vs scalar parity");

    // 2. Notch at 2 kHz attenuates 2 kHz tone by > 40 dB.
    set_simd_acceleration(true);
    let tone_2k = sine_wave(4096, 8, 2_000.0, sr);
    let mut notch = BiquadBank::new(8);
    notch.set_all_filter(BiquadFilterType::Notch { center_hz: 2_000.0, q: 4.0 }, sr);
    let mut notched = tone_2k.clone();
    notch.process_interleaved_in_place(&mut notched);
    let notch_db = 20.0 * (rms_level(&notched[8192..]) / rms_level(&tone_2k[8192..])).max(1e-12).log10();
    assert!(notch_db < -40.0, "Notch attenuation only {notch_db:.1} dB");

    // 3. AirAbsorption attenuates 10 kHz significantly at 100 m vs 0.2 m.
    let tone_10k = sine_wave(2048, 2, 10_000.0, sr);
    let mut near = BiquadBank::new(2);
    near.set_all_filter(BiquadFilterType::AirAbsorption { distance_meters: 0.2 }, sr);
    let mut far = BiquadBank::new(2);
    far.set_all_filter(BiquadFilterType::AirAbsorption { distance_meters: 100.0 }, sr);
    let mut out_near = tone_10k.clone();
    let mut out_far = tone_10k.clone();
    near.process_interleaved_in_place(&mut out_near);
    far.process_interleaved_in_place(&mut out_far);
    assert!(rms_level(&out_far[512..]) < 0.25 * rms_level(&out_near[512..]));

    // 4. Multi-band BiquadCascade (HPF + PeakingEQ + HighShelf) matches SIMD vs Scalar.
    let mut eq_simd = BiquadCascade::new(
        2,
        &[
            BiquadFilterType::HighPass { cutoff_hz: 80.0, q: 0.7071 },
            BiquadFilterType::PeakingEq { center_hz: 1_000.0, gain_db: 4.5, q: 1.2 },
            BiquadFilterType::HighShelf { shelf_hz: 6_000.0, gain_db: -3.0, slope: 0.9 },
        ],
        sr,
    );
    let mut eq_scalar = eq_simd.clone();
    let mix_sig = sine_wave(1024, 2, 1_000.0, sr);
    let mut eq_out_simd = mix_sig.clone();
    let mut eq_out_scalar = mix_sig.clone();

    set_simd_acceleration(true);
    eq_simd.process_interleaved_in_place(&mut eq_out_simd);
    set_simd_acceleration(false);
    eq_scalar.process_interleaved_in_place(&mut eq_out_scalar);
    verify_rms_drift(&eq_out_scalar, &eq_out_simd, DEFAULT_SIMD_MAX_RMS_DRIFT)
        .expect("BiquadCascade SIMD vs scalar parity");

    reset_sound_acceleration();
}
