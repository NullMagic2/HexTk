//! Module: hextk_audio::simd
//! Purpose: Safe multi-architecture SIMD audio DSP dispatch and convenience API.
//! Created: 2026-12-26
//! Architecture: Resolves the best host ISA vtable once at startup (AVX2+FMA, SSE4.2,
//! AArch64 NEON, or Scalar) and transparently honors SA01 sound/SIMD acceleration
//! toggles with zero heap allocations on real-time audio threads.

#![deny(unsafe_code)]

mod scalar;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod x86_avx2;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod x86_sse42;
#[cfg(target_arch = "aarch64")]
mod aarch64_neon;

use crate::accel::{SimdIsa, simd_acceleration};
use std::sync::OnceLock;

/// Static dispatch table for allocation-free audio DSP primitives.
#[derive(Clone, Copy)]
pub struct SimdDspVtable {
    pub isa: SimdIsa,
    pub mix_add_scaled: fn(&mut [f32], &[f32], f32),
    pub mix_add_scaled_f64: fn(&mut [f64], &[f32], f64),
    pub scale_in_place: fn(&mut [f32], f32),
    pub scale_into: fn(&mut [f32], &[f32], f32),
    pub ramp_linear_in_place: fn(&mut [f32], f32, f32),
    pub ramp_linear_into: fn(&mut [f32], &[f32], f32, f32),
    pub clamp_and_flush_denormals: fn(&mut [f32], f32, f32),
    pub deinterleave_stereo: fn(&[f32], &mut [f32], &mut [f32]),
    pub interleave_stereo: fn(&[f32], &[f32], &mut [f32]),
    pub encode_f32_to_i16: fn(&[f32], &mut [i16]),
    pub decode_i16_to_f32: fn(&[i16], &mut [f32]),
    pub dot_product_f32: fn(&[f32], &[f32]) -> f32,
    pub dot_product_64: fn(&[f32; 64], &[f32; 64]) -> f32,
    pub biquad_step_8: fn(
        &mut [f32; 8],
        &[f32; 8],
        &[f32; 8],
        &[f32; 8],
        &[f32; 8],
        &[f32; 8],
        &mut [f32; 8],
        &mut [f32; 8],
    ),
}

static SCALAR_VTABLE: SimdDspVtable = SimdDspVtable {
    isa: SimdIsa::Scalar,
    mix_add_scaled: scalar::mix_add_scaled,
    mix_add_scaled_f64: scalar::mix_add_scaled_f64,
    scale_in_place: scalar::scale_in_place,
    scale_into: scalar::scale_into,
    ramp_linear_in_place: scalar::ramp_linear_in_place,
    ramp_linear_into: scalar::ramp_linear_into,
    clamp_and_flush_denormals: scalar::clamp_and_flush_denormals,
    deinterleave_stereo: scalar::deinterleave_stereo,
    interleave_stereo: scalar::interleave_stereo,
    encode_f32_to_i16: scalar::encode_f32_to_i16,
    decode_i16_to_f32: scalar::decode_i16_to_f32,
    dot_product_f32: scalar::dot_product_f32,
    dot_product_64: scalar::dot_product_64,
    biquad_step_8: scalar::biquad_step_8,
};

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
static X86_AVX2_VTABLE: SimdDspVtable = SimdDspVtable {
    isa: SimdIsa::X86Avx2Fma,
    mix_add_scaled: x86_avx2::mix_add_scaled,
    mix_add_scaled_f64: x86_avx2::mix_add_scaled_f64,
    scale_in_place: x86_avx2::scale_in_place,
    scale_into: x86_avx2::scale_into,
    ramp_linear_in_place: x86_avx2::ramp_linear_in_place,
    ramp_linear_into: x86_avx2::ramp_linear_into,
    clamp_and_flush_denormals: x86_avx2::clamp_and_flush_denormals,
    deinterleave_stereo: x86_avx2::deinterleave_stereo,
    interleave_stereo: x86_avx2::interleave_stereo,
    encode_f32_to_i16: x86_avx2::encode_f32_to_i16,
    decode_i16_to_f32: x86_avx2::decode_i16_to_f32,
    dot_product_f32: x86_avx2::dot_product_f32,
    dot_product_64: x86_avx2::dot_product_64,
    biquad_step_8: x86_avx2::biquad_step_8,
};

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
static X86_SSE42_VTABLE: SimdDspVtable = SimdDspVtable {
    isa: SimdIsa::X86Sse42,
    mix_add_scaled: x86_sse42::mix_add_scaled,
    mix_add_scaled_f64: x86_sse42::mix_add_scaled_f64,
    scale_in_place: x86_sse42::scale_in_place,
    scale_into: x86_sse42::scale_into,
    ramp_linear_in_place: x86_sse42::ramp_linear_in_place,
    ramp_linear_into: x86_sse42::ramp_linear_into,
    clamp_and_flush_denormals: x86_sse42::clamp_and_flush_denormals,
    deinterleave_stereo: x86_sse42::deinterleave_stereo,
    interleave_stereo: x86_sse42::interleave_stereo,
    encode_f32_to_i16: x86_sse42::encode_f32_to_i16,
    decode_i16_to_f32: x86_sse42::decode_i16_to_f32,
    dot_product_f32: x86_sse42::dot_product_f32,
    dot_product_64: x86_sse42::dot_product_64,
    biquad_step_8: x86_sse42::biquad_step_8,
};

#[cfg(target_arch = "aarch64")]
static AARCH64_NEON_VTABLE: SimdDspVtable = SimdDspVtable {
    isa: SimdIsa::Aarch64Neon,
    mix_add_scaled: aarch64_neon::mix_add_scaled,
    mix_add_scaled_f64: aarch64_neon::mix_add_scaled_f64,
    scale_in_place: aarch64_neon::scale_in_place,
    scale_into: aarch64_neon::scale_into,
    ramp_linear_in_place: aarch64_neon::ramp_linear_in_place,
    ramp_linear_into: aarch64_neon::ramp_linear_into,
    clamp_and_flush_denormals: aarch64_neon::clamp_and_flush_denormals,
    deinterleave_stereo: aarch64_neon::deinterleave_stereo,
    interleave_stereo: aarch64_neon::interleave_stereo,
    encode_f32_to_i16: aarch64_neon::encode_f32_to_i16,
    decode_i16_to_f32: aarch64_neon::decode_i16_to_f32,
    dot_product_f32: aarch64_neon::dot_product_f32,
    dot_product_64: aarch64_neon::dot_product_64,
    biquad_step_8: aarch64_neon::biquad_step_8,
};

static HOST_BEST_VTABLE: OnceLock<&'static SimdDspVtable> = OnceLock::new();

fn resolve_host_best() -> &'static SimdDspVtable {
    *HOST_BEST_VTABLE.get_or_init(|| {
        SimdDsp::for_isa(SimdIsa::detect_host()).unwrap_or(&SCALAR_VTABLE)
    })
}

/// Safe front-end to HexTk's multi-arch SIMD DSP kernels.
pub struct SimdDsp;

impl SimdDsp {
    /// Returns the active vtable, honoring global sound_acceleration and simd_acceleration toggles.
    #[inline]
    pub fn active() -> &'static SimdDspVtable {
        if simd_acceleration() {
            resolve_host_best()
        } else {
            &SCALAR_VTABLE
        }
    }

    /// Always returns the pure safe scalar reference vtable.
    #[inline]
    pub const fn scalar() -> &'static SimdDspVtable {
        &SCALAR_VTABLE
    }

    /// Returns the vtable for an explicit ISA if supported by the current host CPU.
    pub fn for_isa(isa: SimdIsa) -> Option<&'static SimdDspVtable> {
        match isa {
            SimdIsa::Scalar => Some(&SCALAR_VTABLE),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            SimdIsa::X86Avx2Fma => {
                (std::arch::is_x86_feature_detected!("avx2")
                    && std::arch::is_x86_feature_detected!("fma"))
                .then_some(&X86_AVX2_VTABLE)
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            SimdIsa::X86Sse42 => {
                std::arch::is_x86_feature_detected!("sse4.2").then_some(&X86_SSE42_VTABLE)
            }
            #[cfg(target_arch = "aarch64")]
            SimdIsa::Aarch64Neon => {
                std::arch::is_aarch64_feature_detected!("neon").then_some(&AARCH64_NEON_VTABLE)
            }
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// Lists every SimdIsa vtable executable on the current host CPU.
    pub fn supported_isas() -> Vec<SimdIsa> {
        [
            SimdIsa::Scalar,
            SimdIsa::X86Sse42,
            SimdIsa::X86Avx2Fma,
            SimdIsa::Aarch64Neon,
        ]
        .into_iter()
        .filter(|&isa| Self::for_isa(isa).is_some())
        .collect()
    }

    #[inline]
    pub fn mix_add_scaled(dst: &mut [f32], src: &[f32], gain: f32) {
        (Self::active().mix_add_scaled)(dst, src, gain);
    }

    #[inline]
    pub fn mix_add_scaled_f64(dst: &mut [f64], src: &[f32], gain: f64) {
        (Self::active().mix_add_scaled_f64)(dst, src, gain);
    }

    #[inline]
    pub fn scale_in_place(samples: &mut [f32], gain: f32) {
        (Self::active().scale_in_place)(samples, gain);
    }

    #[inline]
    pub fn scale_into(dst: &mut [f32], src: &[f32], gain: f32) {
        (Self::active().scale_into)(dst, src, gain);
    }

    #[inline]
    pub fn ramp_linear_in_place(samples: &mut [f32], start_gain: f32, step_gain: f32) {
        (Self::active().ramp_linear_in_place)(samples, start_gain, step_gain);
    }

    #[inline]
    pub fn ramp_linear_into(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
        (Self::active().ramp_linear_into)(dst, src, start_gain, step_gain);
    }

    /// Sample-accurate exponential gain ramp with denormal protection.
    pub fn ramp_exponential_in_place(samples: &mut [f32], start_gain: f32, end_gain: f32) {
        if samples.is_empty() {
            return;
        }
        if start_gain <= 0.0 || end_gain <= 0.0 {
            let step = (end_gain - start_gain) / samples.len() as f32;
            Self::ramp_linear_in_place(samples, start_gain, step);
            return;
        }
        let ratio = (f64::from(end_gain) / f64::from(start_gain)).powf(1.0 / samples.len() as f64);
        let mut g = f64::from(start_gain);
        for s in samples.iter_mut() {
            let v = (*s as f64 * g) as f32;
            *s = if v.abs() < 1.175_494_4e-38 { 0.0 } else { v };
            g *= ratio;
        }
    }

    #[inline]
    pub fn clamp_and_flush_denormals(samples: &mut [f32], min: f32, max: f32) {
        (Self::active().clamp_and_flush_denormals)(samples, min, max);
    }

    #[inline]
    pub fn deinterleave_stereo(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
        (Self::active().deinterleave_stereo)(interleaved, left, right);
    }

    #[inline]
    pub fn interleave_stereo(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
        (Self::active().interleave_stereo)(left, right, interleaved);
    }

    #[inline]
    pub fn encode_f32_to_i16(src: &[f32], dst: &mut [i16]) {
        (Self::active().encode_f32_to_i16)(src, dst);
    }

    #[inline]
    pub fn decode_i16_to_f32(src: &[i16], dst: &mut [f32]) {
        (Self::active().decode_i16_to_f32)(src, dst);
    }

    #[inline]
    pub fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
        (Self::active().dot_product_f32)(a, b)
    }

    #[inline]
    pub fn dot_product_64(a: &[f32; 64], b: &[f32; 64]) -> f32 {
        (Self::active().dot_product_64)(a, b)
    }

    #[inline]
    pub fn biquad_step_8(
        samples: &mut [f32; 8],
        b0: &[f32; 8],
        b1: &[f32; 8],
        b2: &[f32; 8],
        a1: &[f32; 8],
        a2: &[f32; 8],
        z1: &mut [f32; 8],
        z2: &mut [f32; 8],
    ) {
        (Self::active().biquad_step_8)(samples, b0, b1, b2, a1, a2, z1, z2);
    }
}
