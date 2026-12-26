//! Module: hextk_audio::simd::scalar
//! Purpose: Pure safe scalar reference implementations for all SIMD DSP kernels.
//! Created: 2026-12-26
//! Architecture: Zero unsafe code; defines the canonical numeric reference behavior
//! used both as fallback on non-SIMD CPUs and as ground truth in parity tests.

#![deny(unsafe_code)]

const DENORMAL_THRESHOLD: f32 = 1.175_494_4e-38;
const I16_POS_SCALE: f32 = 32_767.0;
const I16_NEG_SCALE: f32 = 32_768.0;
const I16_INV_SCALE: f32 = 1.0 / 32_768.0;

#[inline]
fn flush_denormal(x: f32) -> f32 {
    if x.abs() < DENORMAL_THRESHOLD { 0.0 } else { x }
}

pub(super) fn mix_add_scaled(dst: &mut [f32], src: &[f32], gain: f32) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    for (d, &s) in dst[..n].iter_mut().zip(&src[..n]) {
        *d = s.mul_add(gain, *d);
    }
}

pub(super) fn mix_add_scaled_f64(dst: &mut [f64], src: &[f32], gain: f64) {
    let n = dst.len().min(src.len());
    if gain == 0.0 || n == 0 {
        return;
    }
    for (d, &s) in dst[..n].iter_mut().zip(&src[..n]) {
        *d = f64::from(s).mul_add(gain, *d);
    }
}

pub(super) fn scale_in_place(samples: &mut [f32], gain: f32) {
    if gain == 0.0 {
        samples.fill(0.0);
        return;
    }
    if gain == 1.0 {
        return;
    }
    for s in samples.iter_mut() {
        *s = flush_denormal(*s * gain);
    }
}

pub(super) fn scale_into(dst: &mut [f32], src: &[f32], gain: f32) {
    let n = dst.len().min(src.len());
    if gain == 0.0 {
        dst[..n].fill(0.0);
        return;
    }
    if gain == 1.0 {
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    for (d, &s) in dst[..n].iter_mut().zip(&src[..n]) {
        *d = flush_denormal(s * gain);
    }
}

pub(super) fn ramp_linear_in_place(samples: &mut [f32], start_gain: f32, step_gain: f32) {
    for (idx, s) in samples.iter_mut().enumerate() {
        let g = (idx as f32).mul_add(step_gain, start_gain);
        *s = flush_denormal(*s * g);
    }
}

pub(super) fn ramp_linear_into(dst: &mut [f32], src: &[f32], start_gain: f32, step_gain: f32) {
    let n = dst.len().min(src.len());
    for (idx, (d, &s)) in dst[..n].iter_mut().zip(&src[..n]).enumerate() {
        let g = (idx as f32).mul_add(step_gain, start_gain);
        *d = flush_denormal(s * g);
    }
}

pub(super) fn clamp_and_flush_denormals(samples: &mut [f32], min: f32, max: f32) {
    for s in samples.iter_mut() {
        let clamped = s.clamp(min, max);
        *s = flush_denormal(clamped);
    }
}

pub(super) fn deinterleave_stereo(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    for i in 0..frames {
        left[i] = interleaved[i * 2];
        right[i] = interleaved[i * 2 + 1];
    }
}

pub(super) fn interleave_stereo(left: &[f32], right: &[f32], interleaved: &mut [f32]) {
    let frames = left.len().min(right.len()).min(interleaved.len() / 2);
    for i in 0..frames {
        interleaved[i * 2] = left[i];
        interleaved[i * 2 + 1] = right[i];
    }
}

pub(super) fn encode_f32_to_i16(src: &[f32], dst: &mut [i16]) {
    let n = src.len().min(dst.len());
    for (&s, d) in src[..n].iter().zip(&mut dst[..n]) {
        let c = s.clamp(-1.0, 1.0);
        let scaled = if c < 0.0 {
            c * I16_NEG_SCALE
        } else {
            c * I16_POS_SCALE
        };
        *d = scaled.round() as i16;
    }
}

pub(super) fn decode_i16_to_f32(src: &[i16], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    for (&s, d) in src[..n].iter().zip(&mut dst[..n]) {
        *d = f32::from(s) * I16_INV_SCALE;
    }
}

pub(super) fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut sum = 0.0f64;
    for (&x, &y) in a[..n].iter().zip(&b[..n]) {
        sum = f64::from(x).mul_add(f64::from(y), sum);
    }
    sum as f32
}

pub(super) fn dot_product_64(a: &[f32; 64], b: &[f32; 64]) -> f32 {
    let mut sum = 0.0f64;
    for i in 0..64 {
        sum = f64::from(a[i]).mul_add(f64::from(b[i]), sum);
    }
    sum as f32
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
    for i in 0..8 {
        let x = samples[i];
        let y = x.mul_add(b0[i], z1[i]);
        let next_z1 = (-a1[i]).mul_add(y, x.mul_add(b1[i], z2[i]));
        let next_z2 = (-a2[i]).mul_add(y, x * b2[i]);
        z1[i] = flush_denormal(next_z1);
        z2[i] = flush_denormal(next_z2);
        samples[i] = flush_denormal(y);
    }
}
