//! Module: hextk_audio::simd::aarch64_neon
//! Purpose: Explicit AArch64 NEON audio DSP leaf kernels.
//! Created: 2026-12-26
//! Architecture: Strictly isolated unsafe leaf module using NEON FMA and hardware
//! stereo vld2q/vst2q deinterleave/interleave instructions.

#![allow(unsafe_code, unsafe_op_in_unsafe_fn)]

use super::scalar;
use std::arch::aarch64::*;

const DENORMAL_THRESHOLD: f32 = 1.175_494_4e-38;
const I16_POS_SCALE: f32 = 32_767.0;
const I16_NEG_SCALE: f32 = 32_768.0;
const I16_INV_SCALE: f32 = 1.0 / 32_768.0;

#[inline]
#[target_feature(enable = "neon")]
unsafe fn flush_denormals_f32x4(v: float32x4_t) -> float32x4_t {
    let keep = vcgeq_f32(vabsq_f32(v), vdupq_n_f32(DENORMAL_THRESHOLD));
    vbslq_f32(keep, v, vdupq_n_f32(0.0))
}

#[target_feature(enable = "neon")]
unsafe fn mix_add_scaled_impl(dst: &mut [f32], src: &[f32], gain: f32) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    let g = vdupq_n_f32(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        let s0 = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, g));

        let d1 = vld1q_f32(d_ptr.add(i + 4));
        let s1 = vld1q_f32(s_ptr.add(i + 4));
        vst1q_f32(d_ptr.add(i + 4), vfmaq_f32(d1, s1, g));
        i += 8;
    }
    while i + 4 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        let s0 = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, g));
        i += 4;
    }
    if i < n {
        scalar::mix_add_scaled(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn mix_add_scaled(dst: &mut [f32], src: &[f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { mix_add_scaled_impl(dst, src, gain) }
}

#[target_feature(enable = "neon")]
unsafe fn mix_add_scaled_f64_impl(dst: &mut [f64], src: &[f32], gain: f64) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    let g = vdupq_n_f64(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let s4 = vld1q_f32(s_ptr.add(i));
        let lo = vcvt_f64_f32(vget_low_f32(s4));
        let hi = vcvt_f64_f32(vget_high_f32(s4));
        vst1q_f64(d_ptr.add(i), vfmaq_f64(vld1q_f64(d_ptr.add(i)), lo, g));
        vst1q_f64(d_ptr.add(i + 2), vfmaq_f64(vld1q_f64(d_ptr.add(i + 2)), hi, g));
        i += 4;
    }
    if i < n {
        scalar::mix_add_scaled_f64(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn mix_add_scaled_f64(dst: &mut [f64], src: &[f32], gain: f64) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { mix_add_scaled_f64_impl(dst, src, gain) }
}

#[target_feature(enable = "neon")]
unsafe fn scale_in_place_impl(samples: &mut [f32], gain: f32) {
    if gain == 0.0 {
        samples.fill(0.0);
        return;
    }
    if gain == 1.0 {
        return;
    }
    let n = samples.len();
    let g = vdupq_n_f32(gain);
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = vld1q_f32(ptr.add(i));
        vst1q_f32(ptr.add(i), flush_denormals_f32x4(vmulq_f32(v, g)));
        i += 4;
    }
    if i < n {
        scalar::scale_in_place(&mut samples[i..n], gain);
    }
}

pub(super) fn scale_in_place(samples: &mut [f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { scale_in_place_impl(samples, gain) }
}

#[target_feature(enable = "neon")]
unsafe fn scale_into_impl(dst: &mut [f32], src: &[f32], gain: f32) {
    let n = dst.len().min(src.len());
    if gain == 0.0 {
        dst[..n].fill(0.0);
        return;
    }
    if gain == 1.0 {
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    let g = vdupq_n_f32(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), flush_denormals_f32x4(vmulq_f32(v, g)));
        i += 4;
    }
    if i < n {
        scalar::scale_into(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn scale_into(dst: &mut [f32], src: &[f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { scale_into_impl(dst, src, gain) }
}

#[target_feature(enable = "neon")]
unsafe fn ramp_linear_in_place_impl(samples: &mut [f32], start_gain: f32, step_gain: f32) {
    let n = samples.len();
    let start_v = vdupq_n_f32(start_gain);
    let step_v = vdupq_n_f32(step_gain);
    let four = vdupq_n_f32(4.0);
    let mut idx_v = vld1q_f32([0.0f32, 1.0, 2.0, 3.0].as_ptr());
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let gain_v = vfmaq_f32(start_v, idx_v, step_v);
        let v = vld1q_f32(ptr.add(i));
        vst1q_f32(ptr.add(i), flush_denormals_f32x4(vmulq_f32(v, gain_v)));
        idx_v = vaddq_f32(idx_v, four);
        i += 4;
    }
    if i < n {
        let tail_start = (i as f32).mul_add(step_gain, start_gain);
        scalar::ramp_linear_in_place(&mut samples[i..n], tail_start, step_gain);
    }
}

pub(super) fn ramp_linear_in_place(samples: &mut [f32], start_gain: f32, step_gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { ramp_linear_in_place_impl(samples, start_gain, step_gain) }
}

#[target_feature(enable = "neon")]
unsafe fn ramp_linear_into_impl(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
    let n = dst.len().min(src.len());
    let start_v = vdupq_n_f32(start_gain);
    let step_v = vdupq_n_f32(step_gain);
    let four = vdupq_n_f32(4.0);
    let mut idx_v = vld1q_f32([0.0f32, 1.0, 2.0, 3.0].as_ptr());
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let gain_v = vfmaq_f32(start_v, idx_v, step_v);
        let v = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), flush_denormals_f32x4(vmulq_f32(v, gain_v)));
        idx_v = vaddq_f32(idx_v, four);
        i += 4;
    }
    if i < n {
        let tail_start = (i as f32).mul_add(step_gain, start_gain);
        scalar::ramp_linear_into(&mut dst[i..n], &src[i..n], tail_start, step_gain);
    }
}

pub(super) fn ramp_linear_into(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { ramp_linear_into_impl(dst, src, start_gain, step_gain) }
}

#[target_feature(enable = "neon")]
unsafe fn clamp_and_flush_denormals_impl(samples: &mut [f32], min: f32, max: f32) {
    let n = samples.len();
    let vmin = vdupq_n_f32(min);
    let vmax = vdupq_n_f32(max);
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = vminq_f32(vmaxq_f32(vld1q_f32(ptr.add(i)), vmin), vmax);
        vst1q_f32(ptr.add(i), flush_denormals_f32x4(v));
        i += 4;
    }
    if i < n {
        scalar::clamp_and_flush_denormals(&mut samples[i..n], min, max);
    }
}

pub(super) fn clamp_and_flush_denormals(samples: &mut [f32], min: f32, max: f32) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { clamp_and_flush_denormals_impl(samples, min, max) }
}

#[target_feature(enable = "neon")]
unsafe fn deinterleave_stereo_impl(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    let src = interleaved.as_ptr();
    let l_ptr = left.as_mut_ptr();
    let r_ptr = right.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= frames {
        let pair = vld2q_f32(src.add(i * 2));
        vst1q_f32(l_ptr.add(i), pair.0);
        vst1q_f32(r_ptr.add(i), pair.1);
        i += 4;
    }
    if i < frames {
        scalar::deinterleave_stereo(&interleaved[i * 2..], &mut left[i..frames], &mut right[i..frames]);
    }
}

pub(super) fn deinterleave_stereo(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { deinterleave_stereo_impl(interleaved, left, right) }
}

#[target_feature(enable = "neon")]
unsafe fn interleave_stereo_impl(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
    let frames = left.len().min(right.len()).min(interleaved.len() / 2);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let dst = interleaved.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= frames {
        let pair = float32x4x2_t(vld1q_f32(l_ptr.add(i)), vld1q_f32(r_ptr.add(i)));
        vst2q_f32(dst.add(i * 2), pair);
        i += 4;
    }
    if i < frames {
        scalar::interleave_stereo(&left[i..frames], &right[i..frames], &mut interleaved[i * 2..]);
    }
}

pub(super) fn interleave_stereo(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { interleave_stereo_impl(left, right, interleaved) }
}

#[target_feature(enable = "neon")]
unsafe fn encode_f32_to_i16_impl(src: &[f32], dst: &mut [i16]) {
    let n = src.len().min(dst.len());
    let vmin = vdupq_n_f32(-1.0);
    let vmax = vdupq_n_f32(1.0);
    let zero = vdupq_n_f32(0.0);
    let pos_s = vdupq_n_f32(I16_POS_SCALE);
    let neg_s = vdupq_n_f32(I16_NEG_SCALE);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = vminq_f32(vmaxq_f32(vld1q_f32(s_ptr.add(i)), vmin), vmax);
        let scale = vbslq_f32(vcltq_f32(v, zero), neg_s, pos_s);
        let ints = vcvtnq_s32_f32(vmulq_f32(v, scale));
        vst1_s16(d_ptr.add(i), vqmovn_s32(ints));
        i += 4;
    }
    if i < n {
        scalar::encode_f32_to_i16(&src[i..n], &mut dst[i..n]);
    }
}

pub(super) fn encode_f32_to_i16(src: &[f32], dst: &mut [i16]) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { encode_f32_to_i16_impl(src, dst) }
}

#[target_feature(enable = "neon")]
unsafe fn decode_i16_to_f32_impl(src: &[i16], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let inv = vdupq_n_f32(I16_INV_SCALE);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let ext = vmovl_s16(vld1_s16(s_ptr.add(i)));
        vst1q_f32(d_ptr.add(i), vmulq_f32(vcvtq_f32_s32(ext), inv));
        i += 4;
    }
    if i < n {
        scalar::decode_i16_to_f32(&src[i..n], &mut dst[i..n]);
    }
}

pub(super) fn decode_i16_to_f32(src: &[i16], dst: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { decode_i16_to_f32_impl(src, dst) }
}

#[target_feature(enable = "neon")]
unsafe fn dot_product_f32_impl(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut acc0 = vdupq_n_f32(0.0);
    let mut acc1 = vdupq_n_f32(0.0);
    let a_ptr = a.as_ptr();
    let b_ptr = b.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        acc0 = vfmaq_f32(acc0, vld1q_f32(a_ptr.add(i)), vld1q_f32(b_ptr.add(i)));
        acc1 = vfmaq_f32(acc1, vld1q_f32(a_ptr.add(i + 4)), vld1q_f32(b_ptr.add(i + 4)));
        i += 8;
    }
    while i + 4 <= n {
        acc0 = vfmaq_f32(acc0, vld1q_f32(a_ptr.add(i)), vld1q_f32(b_ptr.add(i)));
        i += 4;
    }
    let total = vaddvq_f32(vaddq_f32(acc0, acc1));
    if i < n {
        total + scalar::dot_product_f32(&a[i..n], &b[i..n])
    } else {
        total
    }
}

pub(super) fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { dot_product_f32_impl(a, b) }
}

#[target_feature(enable = "neon")]
unsafe fn dot_product_64_impl(a: &[f32; 64], b: &[f32; 64]) -> f32 {
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc0 = vdupq_n_f32(0.0);
    let mut acc1 = vdupq_n_f32(0.0);
    let mut acc2 = vdupq_n_f32(0.0);
    let mut acc3 = vdupq_n_f32(0.0);
    let mut i = 0usize;
    while i < 64 {
        acc0 = vfmaq_f32(acc0, vld1q_f32(ap.add(i)), vld1q_f32(bp.add(i)));
        acc1 = vfmaq_f32(acc1, vld1q_f32(ap.add(i + 4)), vld1q_f32(bp.add(i + 4)));
        acc2 = vfmaq_f32(acc2, vld1q_f32(ap.add(i + 8)), vld1q_f32(bp.add(i + 8)));
        acc3 = vfmaq_f32(acc3, vld1q_f32(ap.add(i + 12)), vld1q_f32(bp.add(i + 12)));
        i += 16;
    }
    vaddvq_f32(vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3)))
}

pub(super) fn dot_product_64(a: &[f32; 64], b: &[f32; 64]) -> f32 {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { dot_product_64_impl(a, b) }
}

#[target_feature(enable = "neon")]
unsafe fn biquad_step_8_impl(
    samples: &mut [f32; 8],
    b0: &[f32; 8],
    b1: &[f32; 8],
    b2: &[f32; 8],
    a1: &[f32; 8],
    a2: &[f32; 8],
    z1: &mut [f32; 8],
    z2: &mut [f32; 8],
) {
    for off in [0usize, 4usize] {
        let x = vld1q_f32(samples.as_ptr().add(off));
        let vb0 = vld1q_f32(b0.as_ptr().add(off));
        let vb1 = vld1q_f32(b1.as_ptr().add(off));
        let vb2 = vld1q_f32(b2.as_ptr().add(off));
        let va1 = vld1q_f32(a1.as_ptr().add(off));
        let va2 = vld1q_f32(a2.as_ptr().add(off));
        let vz1 = vld1q_f32(z1.as_ptr().add(off));
        let vz2 = vld1q_f32(z2.as_ptr().add(off));

        let y = vfmaq_f32(vz1, x, vb0);
        let next_z1 = vfmsq_f32(vfmaq_f32(vz2, x, vb1), va1, y);
        let next_z2 = vfmsq_f32(vmulq_f32(x, vb2), va2, y);

        vst1q_f32(z1.as_mut_ptr().add(off), flush_denormals_f32x4(next_z1));
        vst1q_f32(z2.as_mut_ptr().add(off), flush_denormals_f32x4(next_z2));
        vst1q_f32(samples.as_mut_ptr().add(off), flush_denormals_f32x4(y));
    }
}

pub(super) fn biquad_step_8(
    samples: &mut [f32; 8],
    b0: &[f32; 8],
    b1: &[f32; 8],
    b2: &[f32; 8],
    a1: &[f32; 8],
    a2: &[f32; 8],
    z1: &mut [f32; 8],
    z2: &mut [f32; 8],
) {
    // SAFETY: Caller only invokes this vtable after runtime NEON detection.
    unsafe { biquad_step_8_impl(samples, b0, b1, b2, a1, a2, z1, z2) }
}
