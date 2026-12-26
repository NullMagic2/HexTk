//! Module: hextk_audio::simd::x86_sse42
//! Purpose: Explicit x86/x86_64 SSE4.2 audio DSP leaf kernels.
//! Created: 2026-12-26
//! Architecture: Strictly isolated unsafe leaf module used when SSE4.2 is available
//! without AVX2/FMA. Tail elements fall back cleanly to scalar.

#![allow(unsafe_code, unsafe_op_in_unsafe_fn)]

use super::scalar;
#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

const DENORMAL_THRESHOLD: f32 = 1.175_494_4e-38;
const I16_POS_SCALE: f32 = 32_767.0;
const I16_NEG_SCALE: f32 = 32_768.0;
const I16_INV_SCALE: f32 = 1.0 / 32_768.0;

#[inline]
#[target_feature(enable = "sse4.2")]
unsafe fn flush_denormals_m128(v: __m128) -> __m128 {
    let abs_mask = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFF));
    let thresh = _mm_set1_ps(DENORMAL_THRESHOLD);
    let abs_v = _mm_and_ps(v, abs_mask);
    let keep = _mm_cmpge_ps(abs_v, thresh);
    _mm_and_ps(v, keep)
}

#[target_feature(enable = "sse4.2")]
unsafe fn mix_add_scaled_impl(dst: &mut [f32], src: &[f32], gain: f32) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    let g = _mm_set1_ps(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let s = _mm_loadu_ps(s_ptr.add(i));
        let d = _mm_loadu_ps(d_ptr.add(i));
        _mm_storeu_ps(d_ptr.add(i), _mm_add_ps(d, _mm_mul_ps(s, g)));
        i += 4;
    }
    if i < n {
        scalar::mix_add_scaled(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn mix_add_scaled(dst: &mut [f32], src: &[f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { mix_add_scaled_impl(dst, src, gain) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn mix_add_scaled_f64_impl(dst: &mut [f64], src: &[f32], gain: f64) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    let g = _mm_set1_pd(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let sv = _mm_loadu_ps(s_ptr.add(i));
        let lo = _mm_cvtps_pd(sv);
        let hi = _mm_cvtps_pd(_mm_movehl_ps(sv, sv));
        let d0 = _mm_loadu_pd(d_ptr.add(i));
        let d1 = _mm_loadu_pd(d_ptr.add(i + 2));
        _mm_storeu_pd(d_ptr.add(i), _mm_add_pd(d0, _mm_mul_pd(lo, g)));
        _mm_storeu_pd(d_ptr.add(i + 2), _mm_add_pd(d1, _mm_mul_pd(hi, g)));
        i += 4;
    }
    if i < n {
        scalar::mix_add_scaled_f64(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn mix_add_scaled_f64(dst: &mut [f64], src: &[f32], gain: f64) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { mix_add_scaled_f64_impl(dst, src, gain) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn scale_in_place_impl(samples: &mut [f32], gain: f32) {
    if gain == 0.0 {
        samples.fill(0.0);
        return;
    }
    if gain == 1.0 {
        return;
    }
    let n = samples.len();
    let g = _mm_set1_ps(gain);
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = _mm_loadu_ps(ptr.add(i));
        _mm_storeu_ps(ptr.add(i), flush_denormals_m128(_mm_mul_ps(v, g)));
        i += 4;
    }
    if i < n {
        scalar::scale_in_place(&mut samples[i..n], gain);
    }
}

pub(super) fn scale_in_place(samples: &mut [f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { scale_in_place_impl(samples, gain) }
}

#[target_feature(enable = "sse4.2")]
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
    let g = _mm_set1_ps(gain);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = _mm_loadu_ps(s_ptr.add(i));
        _mm_storeu_ps(d_ptr.add(i), flush_denormals_m128(_mm_mul_ps(v, g)));
        i += 4;
    }
    if i < n {
        scalar::scale_into(&mut dst[i..n], &src[i..n], gain);
    }
}

pub(super) fn scale_into(dst: &mut [f32], src: &[f32], gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { scale_into_impl(dst, src, gain) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn ramp_linear_in_place_impl(samples: &mut [f32], start_gain: f32, step_gain: f32) {
    let n = samples.len();
    let start_v = _mm_set1_ps(start_gain);
    let step_v = _mm_set1_ps(step_gain);
    let four = _mm_set1_ps(4.0);
    let mut idx_v = _mm_setr_ps(0.0, 1.0, 2.0, 3.0);
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let gain_v = _mm_add_ps(start_v, _mm_mul_ps(idx_v, step_v));
        let v = _mm_loadu_ps(ptr.add(i));
        _mm_storeu_ps(ptr.add(i), flush_denormals_m128(_mm_mul_ps(v, gain_v)));
        idx_v = _mm_add_ps(idx_v, four);
        i += 4;
    }
    if i < n {
        let tail_start = (i as f32).mul_add(step_gain, start_gain);
        scalar::ramp_linear_in_place(&mut samples[i..n], tail_start, step_gain);
    }
}

pub(super) fn ramp_linear_in_place(samples: &mut [f32], start_gain: f32, step_gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { ramp_linear_in_place_impl(samples, start_gain, step_gain) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn ramp_linear_into_impl(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
    let n = dst.len().min(src.len());
    let start_v = _mm_set1_ps(start_gain);
    let step_v = _mm_set1_ps(step_gain);
    let four = _mm_set1_ps(4.0);
    let mut idx_v = _mm_setr_ps(0.0, 1.0, 2.0, 3.0);
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let gain_v = _mm_add_ps(start_v, _mm_mul_ps(idx_v, step_v));
        let v = _mm_loadu_ps(s_ptr.add(i));
        _mm_storeu_ps(d_ptr.add(i), flush_denormals_m128(_mm_mul_ps(v, gain_v)));
        idx_v = _mm_add_ps(idx_v, four);
        i += 4;
    }
    if i < n {
        let tail_start = (i as f32).mul_add(step_gain, start_gain);
        scalar::ramp_linear_into(&mut dst[i..n], &src[i..n], tail_start, step_gain);
    }
}

pub(super) fn ramp_linear_into(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { ramp_linear_into_impl(dst, src, start_gain, step_gain) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn clamp_and_flush_denormals_impl(samples: &mut [f32], min: f32, max: f32) {
    let n = samples.len();
    let vmin = _mm_set1_ps(min);
    let vmax = _mm_set1_ps(max);
    let ptr = samples.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let v = _mm_loadu_ps(ptr.add(i));
        let clamped = _mm_min_ps(_mm_max_ps(v, vmin), vmax);
        _mm_storeu_ps(ptr.add(i), flush_denormals_m128(clamped));
        i += 4;
    }
    if i < n {
        scalar::clamp_and_flush_denormals(&mut samples[i..n], min, max);
    }
}

pub(super) fn clamp_and_flush_denormals(samples: &mut [f32], min: f32, max: f32) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { clamp_and_flush_denormals_impl(samples, min, max) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn deinterleave_stereo_impl(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    let src = interleaved.as_ptr();
    let l_ptr = left.as_mut_ptr();
    let r_ptr = right.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= frames {
        let a = _mm_loadu_ps(src.add(i * 2));
        let b = _mm_loadu_ps(src.add(i * 2 + 4));
        _mm_storeu_ps(l_ptr.add(i), _mm_shuffle_ps::<0x88>(a, b));
        _mm_storeu_ps(r_ptr.add(i), _mm_shuffle_ps::<0xDD>(a, b));
        i += 4;
    }
    if i < frames {
        scalar::deinterleave_stereo(&interleaved[i * 2..], &mut left[i..frames], &mut right[i..frames]);
    }
}

pub(super) fn deinterleave_stereo(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { deinterleave_stereo_impl(interleaved, left, right) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn interleave_stereo_impl(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
    let frames = left.len().min(right.len()).min(interleaved.len() / 2);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let dst = interleaved.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= frames {
        let lv = _mm_loadu_ps(l_ptr.add(i));
        let rv = _mm_loadu_ps(r_ptr.add(i));
        _mm_storeu_ps(dst.add(i * 2), _mm_unpacklo_ps(lv, rv));
        _mm_storeu_ps(dst.add(i * 2 + 4), _mm_unpackhi_ps(lv, rv));
        i += 4;
    }
    if i < frames {
        scalar::interleave_stereo(&left[i..frames], &right[i..frames], &mut interleaved[i * 2..]);
    }
}

pub(super) fn interleave_stereo(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { interleave_stereo_impl(left, right, interleaved) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn encode_f32_to_i16_impl(src: &[f32], dst: &mut [i16]) {
    let n = src.len().min(dst.len());
    let vmin = _mm_set1_ps(-1.0);
    let vmax = _mm_set1_ps(1.0);
    let zero = _mm_setzero_ps();
    let pos_s = _mm_set1_ps(I16_POS_SCALE);
    let neg_s = _mm_set1_ps(I16_NEG_SCALE);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        let v0 = _mm_min_ps(_mm_max_ps(_mm_loadu_ps(s_ptr.add(i)), vmin), vmax);
        let s0 = _mm_blendv_ps(pos_s, neg_s, _mm_cmplt_ps(v0, zero));
        let i0 = _mm_cvtps_epi32(_mm_mul_ps(v0, s0));

        let v1 = _mm_min_ps(_mm_max_ps(_mm_loadu_ps(s_ptr.add(i + 4)), vmin), vmax);
        let s1 = _mm_blendv_ps(pos_s, neg_s, _mm_cmplt_ps(v1, zero));
        let i1 = _mm_cvtps_epi32(_mm_mul_ps(v1, s1));

        _mm_storeu_si128(d_ptr.add(i).cast::<__m128i>(), _mm_packs_epi32(i0, i1));
        i += 8;
    }
    if i < n {
        scalar::encode_f32_to_i16(&src[i..n], &mut dst[i..n]);
    }
}

pub(super) fn encode_f32_to_i16(src: &[f32], dst: &mut [i16]) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { encode_f32_to_i16_impl(src, dst) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn decode_i16_to_f32_impl(src: &[i16], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let inv = _mm_set1_ps(I16_INV_SCALE);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 4 <= n {
        let raw = _mm_loadl_epi64(s_ptr.add(i).cast::<__m128i>());
        let ext = _mm_cvtepi16_epi32(raw);
        _mm_storeu_ps(d_ptr.add(i), _mm_mul_ps(_mm_cvtepi32_ps(ext), inv));
        i += 4;
    }
    if i < n {
        scalar::decode_i16_to_f32(&src[i..n], &mut dst[i..n]);
    }
}

pub(super) fn decode_i16_to_f32(src: &[i16], dst: &mut [f32]) {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { decode_i16_to_f32_impl(src, dst) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn dot_product_f32_impl(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut acc0 = _mm_setzero_ps();
    let mut acc1 = _mm_setzero_ps();
    let a_ptr = a.as_ptr();
    let b_ptr = b.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        acc0 = _mm_add_ps(acc0, _mm_mul_ps(_mm_loadu_ps(a_ptr.add(i)), _mm_loadu_ps(b_ptr.add(i))));
        acc1 = _mm_add_ps(
            acc1,
            _mm_mul_ps(_mm_loadu_ps(a_ptr.add(i + 4)), _mm_loadu_ps(b_ptr.add(i + 4))),
        );
        i += 8;
    }
    while i + 4 <= n {
        acc0 = _mm_add_ps(acc0, _mm_mul_ps(_mm_loadu_ps(a_ptr.add(i)), _mm_loadu_ps(b_ptr.add(i))));
        i += 4;
    }
    let sum = _mm_add_ps(acc0, acc1);
    let shuf = _mm_movehdup_ps(sum);
    let sums = _mm_add_ps(sum, shuf);
    let shuf2 = _mm_movehl_ps(shuf, sums);
    let total = _mm_cvtss_f32(_mm_add_ss(sums, shuf2));
    if i < n {
        total + scalar::dot_product_f32(&a[i..n], &b[i..n])
    } else {
        total
    }
}

pub(super) fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { dot_product_f32_impl(a, b) }
}

#[target_feature(enable = "sse4.2")]
unsafe fn dot_product_64_impl(a: &[f32; 64], b: &[f32; 64]) -> f32 {
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc0 = _mm_setzero_ps();
    let mut acc1 = _mm_setzero_ps();
    let mut acc2 = _mm_setzero_ps();
    let mut acc3 = _mm_setzero_ps();
    let mut i = 0usize;
    while i < 64 {
        acc0 = _mm_add_ps(acc0, _mm_mul_ps(_mm_loadu_ps(ap.add(i)), _mm_loadu_ps(bp.add(i))));
        acc1 = _mm_add_ps(acc1, _mm_mul_ps(_mm_loadu_ps(ap.add(i + 4)), _mm_loadu_ps(bp.add(i + 4))));
        acc2 = _mm_add_ps(acc2, _mm_mul_ps(_mm_loadu_ps(ap.add(i + 8)), _mm_loadu_ps(bp.add(i + 8))));
        acc3 = _mm_add_ps(acc3, _mm_mul_ps(_mm_loadu_ps(ap.add(i + 12)), _mm_loadu_ps(bp.add(i + 12))));
        i += 16;
    }
    let sum = _mm_add_ps(_mm_add_ps(acc0, acc1), _mm_add_ps(acc2, acc3));
    let shuf = _mm_movehdup_ps(sum);
    let sums = _mm_add_ps(sum, shuf);
    let shuf2 = _mm_movehl_ps(shuf, sums);
    _mm_cvtss_f32(_mm_add_ss(sums, shuf2))
}

pub(super) fn dot_product_64(a: &[f32; 64], b: &[f32; 64]) -> f32 {
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { dot_product_64_impl(a, b) }
}

#[target_feature(enable = "sse4.2")]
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
        let x = _mm_loadu_ps(samples.as_ptr().add(off));
        let vb0 = _mm_loadu_ps(b0.as_ptr().add(off));
        let vb1 = _mm_loadu_ps(b1.as_ptr().add(off));
        let vb2 = _mm_loadu_ps(b2.as_ptr().add(off));
        let va1 = _mm_loadu_ps(a1.as_ptr().add(off));
        let va2 = _mm_loadu_ps(a2.as_ptr().add(off));
        let vz1 = _mm_loadu_ps(z1.as_ptr().add(off));
        let vz2 = _mm_loadu_ps(z2.as_ptr().add(off));

        let y = _mm_add_ps(_mm_mul_ps(x, vb0), vz1);
        let next_z1 = _mm_sub_ps(_mm_add_ps(_mm_mul_ps(x, vb1), vz2), _mm_mul_ps(va1, y));
        let next_z2 = _mm_sub_ps(_mm_mul_ps(x, vb2), _mm_mul_ps(va2, y));

        _mm_storeu_ps(z1.as_mut_ptr().add(off), flush_denormals_m128(next_z1));
        _mm_storeu_ps(z2.as_mut_ptr().add(off), flush_denormals_m128(next_z2));
        _mm_storeu_ps(samples.as_mut_ptr().add(off), flush_denormals_m128(y));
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
    // SAFETY: Caller only invokes this vtable after runtime SSE4.2 detection.
    unsafe { biquad_step_8_impl(samples, b0, b1, b2, a1, a2, z1, z2) }
}
