//! Module: hextk_audio::gpu_dsp
//! Purpose: Safe high-level Vulkan Compute audio DSP engine for multi-voice
//! mixing, uniform partitioned FFT convolution reverb, and batched binaural
//! HRTF spatialization with real-time deadline guards and cosine crossfade.
//! Created: 2026-12-26
//! Architecture: Strictly safe Rust orchestrating hex_toolkit Vulkan Compute
//! backends, deterministic simulation backends, SA01 accel toggles/telemetry,
//! and SA02/SA03 CPU SIMD fallback paths with zero-click transitions.

#![deny(unsafe_code)]

use crate::accel::{
    AudioAccelCapabilities, AudioAccelController, AudioAccelPolicy, AudioAccelTelemetry,
    AudioDspBackend, AudioFallbackReason, SimdIsa, VulkanAudioComputeCaps, gpu_audio_acceleration,
    simd_acceleration, sound_acceleration,
};
use crate::simd::SimdDsp;
use hex_toolkit::gpu::audio_compute::{
    AudioComputeShaderKind, FFT_CONVOLVE_SPV, GpuFftConvolvePushConstants, GpuHrtfSourceParamAbi,
    GpuVoiceParamAbi, HRTF_SPATIAL_SPV, MIX_VOICES_SPV, SpirvComputeModuleInfo,
    VulkanAudioComputeDevice, VulkanAudioComputeError, VulkanAudioComputeProbe,
    validate_spirv_compute_module,
};
use std::f32::consts::PI;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

/// Fraction of one real-time audio block duration allotted to GPU compute waits.
pub const GPU_DEADLINE_BUDGET_RATIO: f64 = 0.60;

/// Number of frames blended by the cosine crossfade when falling back from GPU to CPU SIMD.
pub const GPU_FALLBACK_CROSSFADE_FRAMES: usize = 64;

/// Maximum number of stereo mix buses supported by mix_voices.comp.
pub const MAX_GPU_MIX_BUSES: usize = 4;

/// Maximum impulse response duration supported by the partitioned convolver (4 s @ 48 kHz).
pub const MAX_GPU_CONVOLVE_IR_SECONDS: u32 = 4;

/// Default uniform partition block size (FFT size is 2 * partition_size = 1024).
pub const DEFAULT_CONVOLVE_PARTITION_SIZE: usize = 512;

/// Maximum radix-2 FFT size supported by fft_convolve.comp shared memory.
pub const MAX_GPU_CONVOLVE_FFT_SIZE: usize = 1024;

const DENORMAL_THRESHOLD: f32 = 1.175_494_4e-38;
const TWO_PI_F32: f32 = 2.0 * PI;

/// Computes the strict 60% real-time GPU compute deadline in microseconds for one block.
pub fn compute_gpu_block_budget_us(block_frames: u32, sample_rate: u32) -> u32 {
    if block_frames == 0 || sample_rate == 0 {
        return 0;
    }
    let block_us = (f64::from(block_frames) / f64::from(sample_rate)) * 1_000_000.0;
    (block_us * GPU_DEADLINE_BUDGET_RATIO)
        .round()
        .clamp(1.0, f64::from(u32::MAX)) as u32
}

/// Applies a 64-sample cosine crossfade from prev_tail into current for interleaved channels.
/// Weight w(i) = 0.5 * (1 + cos(pi * i / fade_frames)) blends smoothly from prev_tail to current.
pub fn apply_cosine_crossfade_interleaved(
    prev_tail: &[f32],
    current: &mut [f32],
    channels: usize,
    fade_frames: usize,
) {
    if channels == 0 || fade_frames == 0 {
        return;
    }
    let available_frames = (current.len() / channels)
        .min(prev_tail.len() / channels)
        .min(fade_frames);
    if available_frames == 0 {
        return;
    }
    let denom = fade_frames as f32;
    for frame in 0..available_frames {
        let w = 0.5 * (1.0 + (PI * frame as f32 / denom).cos());
        let inv_w = 1.0 - w;
        let base = frame * channels;
        for ch in 0..channels {
            let blended = w * prev_tail[base + ch] + inv_w * current[base + ch];
            current[base + ch] = flush_denormal(blended);
        }
    }
}

/// Applies a cosine crossfade from prev_tail into current for a single planar channel.
pub fn apply_cosine_crossfade_planar(prev_tail: &[f32], current: &mut [f32], fade_frames: usize) {
    apply_cosine_crossfade_interleaved(prev_tail, current, 1, fade_frames);
}

#[inline]
fn flush_denormal(x: f32) -> f32 {
    if x.abs() < DENORMAL_THRESHOLD { 0.0 } else { x }
}

/// Input descriptor for one voice in a parallel multi-voice GPU/SIMD mix batch.
#[derive(Clone, Copy, Debug)]
pub struct GpuMixVoiceInput<'a> {
    pub samples: &'a [f32],
    pub gain: f32,
    pub ramp_slope: f32,
    pub pan: f32,
    pub bus_sends: [f32; MAX_GPU_MIX_BUSES],
}

/// Input descriptor for one 3D binaural source in a batched HRTF spatialization dispatch.
#[derive(Clone, Copy, Debug)]
pub struct GpuHrtfSourceInput<'a> {
    pub history: &'a [f32],
    pub hrir_left: &'a [f32],
    pub hrir_right: &'a [f32],
    pub gain: f32,
    pub itd_delay_l: f32,
    pub itd_delay_r: f32,
    pub enabled: bool,
}

/// Errors reported by a GpuAudioBackend implementation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GpuAudioBackendError {
    Unavailable(String),
    DeviceLost,
    DeadlineTimeout { elapsed_us: u32, budget_us: u32 },
    InvalidInput(String),
    ExecutionFailed(String),
}

impl fmt::Display for GpuAudioBackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "GPU audio backend unavailable: {msg}"),
            Self::DeviceLost => f.write_str("GPU audio backend lost device (VK_ERROR_DEVICE_LOST)"),
            Self::DeadlineTimeout {
                elapsed_us,
                budget_us,
            } => write!(
                f,
                "GPU audio compute exceeded deadline ({elapsed_us} us > {budget_us} us)"
            ),
            Self::InvalidInput(msg) => write!(f, "invalid GPU audio input: {msg}"),
            Self::ExecutionFailed(msg) => write!(f, "GPU audio execution failed: {msg}"),
        }
    }
}

impl std::error::Error for GpuAudioBackendError {}

/// Diagnostics returned by each GpuAudioEngine DSP dispatch call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuDispatchReport {
    pub backend_used: AudioDspBackend,
    pub gpu_elapsed_us: u32,
    pub total_elapsed_us: u32,
    pub budget_us: u32,
    pub fallback_triggered: Option<AudioFallbackReason>,
    pub crossfade_applied: bool,
}

#[inline]
fn cmul(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

fn bit_reverse(mut x: usize, bits: u32) -> usize {
    let mut r = 0usize;
    for _ in 0..bits {
        r = (r << 1) | (x & 1);
        x >>= 1;
    }
    r
}

/// In-place radix-2 Cooley-Tukey FFT over complex [re, im] pairs matching fft_convolve.comp.
pub fn radix2_fft_in_place(buf: &mut [[f32; 2]], inverse: bool) {
    let n = buf.len();
    if n <= 1 || !n.is_power_of_two() {
        return;
    }
    let log2_n = n.trailing_zeros();
    for i in 0..n {
        let rev = bit_reverse(i, log2_n);
        if i < rev {
            buf.swap(i, rev);
        }
    }

    let sign = if inverse { 1.0f32 } else { -1.0f32 };
    let mut step = 1usize;
    while step < n {
        let group = step << 1;
        let angle_step = sign * TWO_PI_F32 / group as f32;
        for base in (0..n).step_by(group) {
            for k in 0..step {
                let angle = angle_step * k as f32;
                let w = [angle.cos(), angle.sin()];
                let u = buf[base + k];
                let v = cmul(buf[base + k + step], w);
                buf[base + k] = [u[0] + v[0], u[1] + v[1]];
                buf[base + k + step] = [u[0] - v[0], u[1] - v[1]];
            }
        }
        step = group;
    }

    if inverse {
        let inv_n = 1.0f32 / n as f32;
        for c in buf.iter_mut() {
            c[0] *= inv_n;
            c[1] *= inv_n;
        }
    }
}

/// Direct time-domain linear convolution reference for parity verification.
pub fn direct_time_domain_convolve(signal: &[f32], ir: &[f32]) -> Vec<f32> {
    if signal.is_empty() || ir.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0.0f32; signal.len()];
    for (n, dst) in out.iter_mut().enumerate() {
        let max_k = n.min(ir.len() - 1);
        let mut acc = 0.0f64;
        for k in 0..=max_k {
            acc += f64::from(signal[n - k]) * f64::from(ir[k]);
        }
        *dst = flush_denormal(acc as f32);
    }
    out
}

/// Uniform partitioned overlap-add stereo FFT convolver supporting IRs up to 4 s @ 48 kHz.
/// Holds precomputed IR partition spectra, FDL ring buffers, and overlap tails for
/// zero-allocation per-block execution on both Vulkan Compute and CPU SIMD paths.
#[derive(Clone, Debug)]
pub struct UniformPartitionedConvolver {
    partition_size: usize,
    fft_size: usize,
    log2_fft_size: u32,
    partition_count: usize,
    sample_rate: u32,
    ir_length: usize,
    ir_spectra: Vec<[f32; 2]>,
    fdl: Vec<[f32; 2]>,
    fdl_slot: usize,
    overlap_l: Vec<f32>,
    overlap_r: Vec<f32>,
    scratch_time: Vec<[f32; 2]>,
    scratch_freq: Vec<[f32; 2]>,
}

impl UniformPartitionedConvolver {
    /// Builds a stereo partitioned convolver from left and right impulse responses.
    pub fn new(
        ir_left: &[f32],
        ir_right: &[f32],
        partition_size: usize,
        sample_rate: u32,
    ) -> Result<Self, GpuAudioBackendError> {
        if sample_rate == 0 {
            return Err(GpuAudioBackendError::InvalidInput(
                "convolver sample_rate must be non-zero".into(),
            ));
        }
        if partition_size == 0
            || !partition_size.is_power_of_two()
            || partition_size * 2 > MAX_GPU_CONVOLVE_FFT_SIZE
        {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "partition_size must be a power of two in 1..={}",
                MAX_GPU_CONVOLVE_FFT_SIZE / 2
            )));
        }
        let ir_length = ir_left.len().max(ir_right.len());
        if ir_length == 0 {
            return Err(GpuAudioBackendError::InvalidInput(
                "impulse response must be non-empty".into(),
            ));
        }
        let max_ir_samples = (sample_rate as usize)
            .saturating_mul(MAX_GPU_CONVOLVE_IR_SECONDS as usize);
        if ir_length > max_ir_samples {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "impulse response length {ir_length} exceeds {} s limit ({max_ir_samples} samples)",
                MAX_GPU_CONVOLVE_IR_SECONDS
            )));
        }

        let fft_size = partition_size * 2;
        let log2_fft_size = fft_size.trailing_zeros();
        let partition_count = ir_length.div_ceil(partition_size);
        let total_bins = 2 * partition_count * fft_size;
        let mut ir_spectra = vec![[0.0f32; 2]; total_bins];
        let mut buf = vec![[0.0f32; 2]; fft_size];

        for (ch, ir) in [ir_left, ir_right].iter().enumerate() {
            let ch_offset = ch * partition_count * fft_size;
            for p in 0..partition_count {
                buf.fill([0.0, 0.0]);
                let start = p * partition_size;
                let end = (start + partition_size).min(ir.len());
                for (dst, &sample) in buf.iter_mut().zip(ir.get(start..end).unwrap_or(&[])) {
                    dst[0] = sample;
                }
                radix2_fft_in_place(&mut buf, false);
                let dst_start = ch_offset + p * fft_size;
                ir_spectra[dst_start..dst_start + fft_size].copy_from_slice(&buf);
            }
        }

        Ok(Self {
            partition_size,
            fft_size,
            log2_fft_size,
            partition_count,
            sample_rate,
            ir_length,
            ir_spectra,
            fdl: vec![[0.0f32; 2]; total_bins],
            fdl_slot: 0,
            overlap_l: vec![0.0f32; partition_size],
            overlap_r: vec![0.0f32; partition_size],
            scratch_time: vec![[0.0f32; 2]; 2 * fft_size],
            scratch_freq: vec![[0.0f32; 2]; 2 * fft_size],
        })
    }

    pub fn partition_size(&self) -> usize {
        self.partition_size
    }

    pub fn fft_size(&self) -> usize {
        self.fft_size
    }

    pub fn partition_count(&self) -> usize {
        self.partition_count
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn ir_length(&self) -> usize {
        self.ir_length
    }

    /// Clears the frequency-domain delay line and overlap-add tail buffers.
    pub fn reset(&mut self) {
        self.fdl.fill([0.0, 0.0]);
        self.fdl_slot = 0;
        self.overlap_l.fill(0.0);
        self.overlap_r.fill(0.0);
    }

    /// Executes one stereo partition block purely on the CPU with zero heap allocations.
    pub fn process_block_cpu(
        &mut self,
        input_l: &[f32],
        input_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<(), GpuAudioBackendError> {
        self.validate_block_slices(input_l, input_r, out_l, out_r)?;
        let n = self.fft_size;
        let p_size = self.partition_size;
        let p_count = self.partition_count;

        for (ch, input) in [input_l, input_r].iter().enumerate() {
            let slot_offset = (ch * p_count + self.fdl_slot) * n;
            let dst = &mut self.fdl[slot_offset..slot_offset + n];
            for i in 0..p_size {
                dst[i] = [input[i], 0.0];
            }
            for bin in &mut dst[p_size..n] {
                *bin = [0.0, 0.0];
            }
            radix2_fft_in_place(dst, false);

            let freq_out = &mut self.scratch_freq[ch * n..(ch + 1) * n];
            freq_out.fill([0.0, 0.0]);
            let ch_offset = ch * p_count * n;
            for p in 0..p_count {
                let slot = (self.fdl_slot + p_count - p) % p_count;
                let x_slice = &self.fdl[ch_offset + slot * n..ch_offset + (slot + 1) * n];
                let h_slice = &self.ir_spectra[ch_offset + p * n..ch_offset + (p + 1) * n];
                for k in 0..n {
                    let prod = cmul(x_slice[k], h_slice[k]);
                    freq_out[k][0] += prod[0];
                    freq_out[k][1] += prod[1];
                }
            }
            radix2_fft_in_place(freq_out, true);
        }

        self.apply_overlap_add(out_l, out_r);
        self.fdl_slot = (self.fdl_slot + 1) % p_count;
        Ok(())
    }

    fn validate_block_slices(
        &self,
        input_l: &[f32],
        input_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<(), GpuAudioBackendError> {
        let p = self.partition_size;
        if input_l.len() < p || input_r.len() < p || out_l.len() < p || out_r.len() < p {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "convolver block slices must hold at least {p} samples"
            )));
        }
        Ok(())
    }

    fn apply_overlap_add(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let p = self.partition_size;
        let n = self.fft_size;
        let simd = SimdDsp::active();
        for i in 0..p {
            out_l[i] = flush_denormal(self.scratch_freq[i][0] + self.overlap_l[i]);
            self.overlap_l[i] = flush_denormal(self.scratch_freq[p + i][0]);

            out_r[i] = flush_denormal(self.scratch_freq[n + i][0] + self.overlap_r[i]);
            self.overlap_r[i] = flush_denormal(self.scratch_freq[n + p + i][0]);
        }
        (simd.clamp_and_flush_denormals)(&mut out_l[..p], -f32::MAX, f32::MAX);
        (simd.clamp_and_flush_denormals)(&mut out_r[..p], -f32::MAX, f32::MAX);
    }
}

/// Scalar reference implementation of mix_voices.comp for parity verification.
pub fn mix_voices_scalar_reference(
    voices: &[GpuMixVoiceInput<'_>],
    frame_count: usize,
    bus_count: usize,
    bus_outputs: &mut [f32],
) -> Result<(), GpuAudioBackendError> {
    let expected = bus_count
        .checked_mul(frame_count)
        .and_then(|v| v.checked_mul(2))
        .ok_or_else(|| GpuAudioBackendError::InvalidInput("mix_voices size overflow".into()))?;
    if frame_count == 0
        || bus_count == 0
        || bus_count > MAX_GPU_MIX_BUSES
        || bus_outputs.len() < expected
    {
        return Err(GpuAudioBackendError::InvalidInput(
            "invalid mix_voices dimensions or output length".into(),
        ));
    }
    for (idx, voice) in voices.iter().enumerate() {
        if voice.samples.len() < frame_count {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "voice {idx} has {} samples, expected at least {frame_count}",
                voice.samples.len()
            )));
        }
    }

    bus_outputs[..expected].fill(0.0);
    for frame in 0..frame_count {
        let mut acc = [[0.0f32; 2]; MAX_GPU_MIX_BUSES];
        let f_idx = frame as f32;
        for voice in voices {
            let s = voice.samples[frame];
            let g = voice.gain + voice.ramp_slope * f_idx;
            let p = voice.pan.clamp(-1.0, 1.0);
            let gain_l = (0.5 * (1.0 - p)).sqrt() * g;
            let gain_r = (0.5 * (1.0 + p)).sqrt() * g;
            let sl = s * gain_l;
            let sr = s * gain_r;
            for b in 0..bus_count {
                let send = voice.bus_sends[b];
                acc[b][0] += sl * send;
                acc[b][1] += sr * send;
            }
        }
        for b in 0..bus_count {
            let out_idx = (b * frame_count + frame) * 2;
            bus_outputs[out_idx] = flush_denormal(acc[b][0]);
            bus_outputs[out_idx + 1] = flush_denormal(acc[b][1]);
        }
    }
    Ok(())
}

/// CPU SIMD fallback implementation of multi-voice mixing backed by SA02 SimdDsp kernels.
pub fn mix_voices_cpu_simd(
    voices: &[GpuMixVoiceInput<'_>],
    frame_count: usize,
    bus_count: usize,
    bus_outputs: &mut [f32],
) -> Result<(), GpuAudioBackendError> {
    let expected = bus_count
        .checked_mul(frame_count)
        .and_then(|v| v.checked_mul(2))
        .ok_or_else(|| GpuAudioBackendError::InvalidInput("mix_voices size overflow".into()))?;
    if frame_count == 0
        || bus_count == 0
        || bus_count > MAX_GPU_MIX_BUSES
        || bus_outputs.len() < expected
    {
        return Err(GpuAudioBackendError::InvalidInput(
            "invalid mix_voices dimensions or output length".into(),
        ));
    }
    for (idx, voice) in voices.iter().enumerate() {
        if voice.samples.len() < frame_count {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "voice {idx} has {} samples, expected at least {frame_count}",
                voice.samples.len()
            )));
        }
    }

    let simd = SimdDsp::active();
    let mut ramped = vec![0.0f32; frame_count];
    let mut bus_l = vec![0.0f32; bus_count * frame_count];
    let mut bus_r = vec![0.0f32; bus_count * frame_count];

    for voice in voices {
        let src = &voice.samples[..frame_count];
        (simd.ramp_linear_into)(&mut ramped, src, voice.gain, voice.ramp_slope);
        let p = voice.pan.clamp(-1.0, 1.0);
        let pan_l = (0.5 * (1.0 - p)).sqrt();
        let pan_r = (0.5 * (1.0 + p)).sqrt();
        for b in 0..bus_count {
            let send = voice.bus_sends[b];
            if send == 0.0 {
                continue;
            }
            let slice_start = b * frame_count;
            let slice_end = slice_start + frame_count;
            (simd.mix_add_scaled)(&mut bus_l[slice_start..slice_end], &ramped, pan_l * send);
            (simd.mix_add_scaled)(&mut bus_r[slice_start..slice_end], &ramped, pan_r * send);
        }
    }

    for b in 0..bus_count {
        let p_start = b * frame_count;
        let p_end = p_start + frame_count;
        let out_start = b * frame_count * 2;
        let out_end = out_start + frame_count * 2;
        (simd.interleave_stereo)(
            &bus_l[p_start..p_end],
            &bus_r[p_start..p_end],
            &mut bus_outputs[out_start..out_end],
        );
        (simd.clamp_and_flush_denormals)(
            &mut bus_outputs[out_start..out_end],
            -f32::MAX,
            f32::MAX,
        );
    }
    Ok(())
}

#[inline]
fn sample_delayed_linear(history: &[f32], pos: f32) -> f32 {
    let max_idx = (history.len() - 1) as f32;
    let clamped = pos.clamp(0.0, max_idx);
    let i0 = clamped.floor() as usize;
    let i1 = (i0 + 1).min(history.len() - 1);
    let frac = clamped - i0 as f32;
    history[i0] + (history[i1] - history[i0]) * frac
}

fn validate_hrtf_batch(
    sources: &[GpuHrtfSourceInput<'_>],
    frame_count: usize,
    out_interleaved_lr: &[f32],
) -> Result<usize, GpuAudioBackendError> {
    if frame_count == 0 || out_interleaved_lr.len() < frame_count * 2 {
        return Err(GpuAudioBackendError::InvalidInput(
            "invalid HRTF frame_count or output buffer length".into(),
        ));
    }
    let Some(first) = sources.first() else {
        return Ok(0);
    };
    let hrir_len = first.hrir_left.len();
    if hrir_len == 0 {
        return Err(GpuAudioBackendError::InvalidInput(
            "HRIR filter length must be non-zero".into(),
        ));
    }
    let min_hist = hrir_len - 1 + frame_count;
    for (idx, src) in sources.iter().enumerate() {
        if src.hrir_left.len() != hrir_len || src.hrir_right.len() != hrir_len {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "source {idx} HRIR length mismatch (expected {hrir_len})"
            )));
        }
        if src.history.len() < min_hist {
            return Err(GpuAudioBackendError::InvalidInput(format!(
                "source {idx} history too short ({} < {min_hist})",
                src.history.len()
            )));
        }
    }
    Ok(hrir_len)
}

/// Scalar reference implementation of batched binaural HRIR convolution (hrtf_spatial.comp).
pub fn hrtf_convolve_batch_scalar(
    sources: &[GpuHrtfSourceInput<'_>],
    frame_count: usize,
    out_interleaved_lr: &mut [f32],
) -> Result<(), GpuAudioBackendError> {
    let hrir_len = validate_hrtf_batch(sources, frame_count, out_interleaved_lr)?;
    out_interleaved_lr[..frame_count * 2].fill(0.0);
    if hrir_len == 0 {
        return Ok(());
    }
    let pad = hrir_len - 1;
    for frame in 0..frame_count {
        let mut acc_l = 0.0f32;
        let mut acc_r = 0.0f32;
        for src in sources {
            if !src.enabled || src.gain == 0.0 {
                continue;
            }
            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;
            for k in 0..hrir_len {
                let pos_base = (pad + frame) as f32 - k as f32;
                let xl = sample_delayed_linear(src.history, pos_base - src.itd_delay_l);
                let xr = sample_delayed_linear(src.history, pos_base - src.itd_delay_r);
                sum_l += xl * src.hrir_left[k];
                sum_r += xr * src.hrir_right[k];
            }
            acc_l += sum_l * src.gain;
            acc_r += sum_r * src.gain;
        }
        out_interleaved_lr[frame * 2] = flush_denormal(acc_l);
        out_interleaved_lr[frame * 2 + 1] = flush_denormal(acc_r);
    }
    Ok(())
}

/// CPU SIMD accelerated batched binaural HRIR convolution using SA02/SA03 dot-product kernels.
pub fn hrtf_convolve_batch_cpu_simd(
    sources: &[GpuHrtfSourceInput<'_>],
    frame_count: usize,
    out_interleaved_lr: &mut [f32],
) -> Result<(), GpuAudioBackendError> {
    let hrir_len = validate_hrtf_batch(sources, frame_count, out_interleaved_lr)?;
    out_interleaved_lr[..frame_count * 2].fill(0.0);
    if hrir_len == 0 {
        return Ok(());
    }

    let simd = SimdDsp::active();
    let pad = hrir_len - 1;
    let mut rev_l = vec![0.0f32; hrir_len];
    let mut rev_r = vec![0.0f32; hrir_len];

    for src in sources {
        if !src.enabled || src.gain == 0.0 {
            continue;
        }
        for m in 0..hrir_len {
            rev_l[m] = src.hrir_left[hrir_len - 1 - m];
            rev_r[m] = src.hrir_right[hrir_len - 1 - m];
        }
        let hist_len = src.history.len();
        let max_valid_start = hist_len.saturating_sub(hrir_len + 1);

        for frame in 0..frame_count {
            let sum_l = convolve_ear_simd(
                simd,
                src.history,
                src.hrir_left,
                &rev_l,
                pad,
                frame,
                src.itd_delay_l,
                max_valid_start,
            );
            let sum_r = convolve_ear_simd(
                simd,
                src.history,
                src.hrir_right,
                &rev_r,
                pad,
                frame,
                src.itd_delay_r,
                max_valid_start,
            );
            out_interleaved_lr[frame * 2] += sum_l * src.gain;
            out_interleaved_lr[frame * 2 + 1] += sum_r * src.gain;
        }
    }

    (simd.clamp_and_flush_denormals)(
        &mut out_interleaved_lr[..frame_count * 2],
        -f32::MAX,
        f32::MAX,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn convolve_ear_simd(
    simd: &crate::simd::SimdDspVtable,
    history: &[f32],
    hrir: &[f32],
    rev_hrir: &[f32],
    pad: usize,
    frame: usize,
    delay: f32,
    max_valid_start: usize,
) -> f32 {
    let base_pos = frame as f32 - delay;
    let hrir_len = hrir.len();
    if base_pos >= 0.0 {
        let i0 = base_pos.floor() as usize;
        let frac = base_pos - i0 as f32;
        if frac == 0.0 && i0 + hrir_len <= history.len() {
            return (simd.dot_product_f32)(&history[i0..i0 + hrir_len], rev_hrir);
        }
        if i0 <= max_valid_start {
            let d0 = (simd.dot_product_f32)(&history[i0..i0 + hrir_len], rev_hrir);
            let d1 = (simd.dot_product_f32)(&history[i0 + 1..i0 + 1 + hrir_len], rev_hrir);
            return d0 + (d1 - d0) * frac;
        }
    }
    let mut sum = 0.0f32;
    for (k, &tap) in hrir.iter().enumerate() {
        let pos = (pad + frame) as f32 - k as f32 - delay;
        sum += sample_delayed_linear(history, pos) * tap;
    }
    sum
}

/// Pluggable execution backend for GPU audio compute pipelines.
pub trait GpuAudioBackend {
    fn capabilities(&self) -> VulkanAudioComputeCaps;

    fn is_available(&self) -> bool;

    fn mix_voices(
        &mut self,
        voices: &[GpuMixVoiceInput<'_>],
        frame_count: usize,
        bus_count: usize,
        timeout_us: u32,
        bus_outputs: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError>;

    fn fft_convolve_block(
        &mut self,
        convolver: &mut UniformPartitionedConvolver,
        input_l: &[f32],
        input_r: &[f32],
        timeout_us: u32,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError>;

    fn hrtf_spatial(
        &mut self,
        sources: &[GpuHrtfSourceInput<'_>],
        frame_count: usize,
        timeout_us: u32,
        out_interleaved_lr: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError>;
}

fn probe_to_accel_caps(probe: &VulkanAudioComputeProbe) -> VulkanAudioComputeCaps {
    VulkanAudioComputeCaps {
        available: probe.available,
        hardware_gpu: probe.hardware_gpu,
        device_name: probe.device_name.clone(),
        dedicated_compute_queue: probe.dedicated_compute_queue,
        subgroup_size: probe.subgroup_size,
        max_workgroup_invocations: probe.max_workgroup_invocations,
    }
}

fn map_vulkan_error(err: VulkanAudioComputeError, budget_us: u32) -> GpuAudioBackendError {
    match err {
        VulkanAudioComputeError::Unavailable(msg) => GpuAudioBackendError::Unavailable(msg),
        VulkanAudioComputeError::DeviceLost => GpuAudioBackendError::DeviceLost,
        VulkanAudioComputeError::Timeout => GpuAudioBackendError::DeadlineTimeout {
            elapsed_us: budget_us.saturating_add(1),
            budget_us,
        },
        VulkanAudioComputeError::InvalidInput(msg) => GpuAudioBackendError::InvalidInput(msg),
        VulkanAudioComputeError::DriverError(code) => {
            GpuAudioBackendError::ExecutionFailed(format!("Vulkan error code {code}"))
        }
    }
}

/// Real Vulkan Compute audio backend wrapping hex_toolkit::gpu::VulkanAudioComputeDevice.
pub struct VulkanGpuAudioBackend {
    device: Option<VulkanAudioComputeDevice>,
    caps: VulkanAudioComputeCaps,
    voice_params_scratch: Vec<GpuVoiceParamAbi>,
    voice_samples_scratch: Vec<f32>,
    hrtf_params_scratch: Vec<GpuHrtfSourceParamAbi>,
    hrtf_history_scratch: Vec<f32>,
    hrtf_ir_scratch: Vec<[f32; 2]>,
    hrtf_out_scratch: Vec<[f32; 2]>,
}

impl VulkanGpuAudioBackend {
    /// Attempts to open a hardware Vulkan compute device; falls back cleanly to unavailable.
    pub fn try_open() -> Self {
        Self::from_result(VulkanAudioComputeDevice::open_default())
    }

    /// Attempts to open a Vulkan compute device, optionally allowing software Vulkan drivers.
    pub fn try_open_with_options(allow_software: bool) -> Self {
        Self::from_result(VulkanAudioComputeDevice::open_with_options(allow_software))
    }

    /// Creates an unavailable placeholder backend (useful when GPU compute is disabled).
    pub fn unavailable() -> Self {
        Self {
            device: None,
            caps: VulkanAudioComputeCaps::default(),
            voice_params_scratch: Vec::new(),
            voice_samples_scratch: Vec::new(),
            hrtf_params_scratch: Vec::new(),
            hrtf_history_scratch: Vec::new(),
            hrtf_ir_scratch: Vec::new(),
            hrtf_out_scratch: Vec::new(),
        }
    }

    fn from_result(res: Result<VulkanAudioComputeDevice, VulkanAudioComputeError>) -> Self {
        match res {
            Ok(device) => {
                let caps = probe_to_accel_caps(device.caps());
                Self {
                    device: Some(device),
                    caps,
                    voice_params_scratch: Vec::new(),
                    voice_samples_scratch: Vec::new(),
                    hrtf_params_scratch: Vec::new(),
                    hrtf_history_scratch: Vec::new(),
                    hrtf_ir_scratch: Vec::new(),
                    hrtf_out_scratch: Vec::new(),
                }
            }
            Err(_) => Self::unavailable(),
        }
    }
}

impl GpuAudioBackend for VulkanGpuAudioBackend {
    fn capabilities(&self) -> VulkanAudioComputeCaps {
        self.caps.clone()
    }

    fn is_available(&self) -> bool {
        self.device.is_some()
    }

    fn mix_voices(
        &mut self,
        voices: &[GpuMixVoiceInput<'_>],
        frame_count: usize,
        bus_count: usize,
        timeout_us: u32,
        bus_outputs: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        let Some(dev) = self.device.as_mut() else {
            return Err(GpuAudioBackendError::Unavailable(
                "Vulkan compute device not initialized".into(),
            ));
        };
        self.voice_params_scratch.clear();
        self.voice_samples_scratch.clear();
        for voice in voices {
            if voice.samples.len() < frame_count {
                return Err(GpuAudioBackendError::InvalidInput(
                    "voice sample buffer shorter than frame_count".into(),
                ));
            }
            let sample_offset = self.voice_samples_scratch.len() as u32;
            self.voice_samples_scratch
                .extend_from_slice(&voice.samples[..frame_count]);
            self.voice_params_scratch.push(GpuVoiceParamAbi {
                sample_offset,
                gain: voice.gain,
                ramp_slope: voice.ramp_slope,
                pan: voice.pan,
                bus_sends: voice.bus_sends,
            });
        }
        let timeout_ns = u64::from(timeout_us).saturating_mul(1_000);
        let res = dev
            .dispatch_mix_voices(
                &self.voice_params_scratch,
                &self.voice_samples_scratch,
                frame_count as u32,
                bus_count as u32,
                timeout_ns,
                bus_outputs,
            )
            .map_err(|e| map_vulkan_error(e, timeout_us))?;
        Ok(res.elapsed_us)
    }

    fn fft_convolve_block(
        &mut self,
        convolver: &mut UniformPartitionedConvolver,
        input_l: &[f32],
        input_r: &[f32],
        timeout_us: u32,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        convolver.validate_block_slices(input_l, input_r, out_l, out_r)?;
        let Some(dev) = self.device.as_mut() else {
            return Err(GpuAudioBackendError::Unavailable(
                "Vulkan compute device not initialized".into(),
            ));
        };
        let n = convolver.fft_size;
        let p_size = convolver.partition_size;
        let p_count = convolver.partition_count;
        let timeout_ns = u64::from(timeout_us).saturating_mul(1_000);
        let mut total_elapsed_us = 0u32;

        convolver.scratch_time.fill([0.0, 0.0]);
        for i in 0..p_size {
            convolver.scratch_time[i] = [input_l[i], 0.0];
            convolver.scratch_time[n + i] = [input_r[i], 0.0];
        }

        for ch in 0..2u32 {
            let ch_usize = ch as usize;
            let slot_offset = (ch_usize * p_count + convolver.fdl_slot) * n;
            let fwd_push = GpuFftConvolvePushConstants {
                fft_size: n as u32,
                log2_fft_size: convolver.log2_fft_size,
                partition_count: p_count as u32,
                mode: 0,
                fdl_slot: convolver.fdl_slot as u32,
                channel_index: ch,
            };
            let r0 = dev
                .dispatch_fft_convolve(
                    fwd_push,
                    &convolver.scratch_time,
                    &convolver.ir_spectra[..1],
                    timeout_ns,
                    &mut convolver.scratch_freq,
                )
                .map_err(|e| map_vulkan_error(e, timeout_us))?;
            total_elapsed_us = total_elapsed_us.saturating_add(r0.elapsed_us);

            convolver.fdl[slot_offset..slot_offset + n]
                .copy_from_slice(&convolver.scratch_freq[ch_usize * n..(ch_usize + 1) * n]);

            let mac_push = GpuFftConvolvePushConstants {
                mode: 1,
                ..fwd_push
            };
            let r1 = dev
                .dispatch_fft_convolve(
                    mac_push,
                    &convolver.fdl,
                    &convolver.ir_spectra,
                    timeout_ns,
                    &mut convolver.scratch_time,
                )
                .map_err(|e| map_vulkan_error(e, timeout_us))?;
            total_elapsed_us = total_elapsed_us.saturating_add(r1.elapsed_us);

            let inv_push = GpuFftConvolvePushConstants {
                mode: 2,
                ..fwd_push
            };
            let r2 = dev
                .dispatch_fft_convolve(
                    inv_push,
                    &convolver.scratch_time,
                    &convolver.ir_spectra[..1],
                    timeout_ns,
                    &mut convolver.scratch_freq,
                )
                .map_err(|e| map_vulkan_error(e, timeout_us))?;
            total_elapsed_us = total_elapsed_us.saturating_add(r2.elapsed_us);
        }

        convolver.apply_overlap_add(out_l, out_r);
        convolver.fdl_slot = (convolver.fdl_slot + 1) % p_count;
        Ok(total_elapsed_us)
    }

    fn hrtf_spatial(
        &mut self,
        sources: &[GpuHrtfSourceInput<'_>],
        frame_count: usize,
        timeout_us: u32,
        out_interleaved_lr: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        let hrir_len = validate_hrtf_batch(sources, frame_count, out_interleaved_lr)?;
        if hrir_len == 0 {
            out_interleaved_lr[..frame_count * 2].fill(0.0);
            return Ok(0);
        }
        let Some(dev) = self.device.as_mut() else {
            return Err(GpuAudioBackendError::Unavailable(
                "Vulkan compute device not initialized".into(),
            ));
        };
        let stride = sources.iter().map(|s| s.history.len()).max().unwrap_or(0);
        self.hrtf_params_scratch.clear();
        self.hrtf_history_scratch.clear();
        self.hrtf_ir_scratch.clear();
        self.hrtf_out_scratch.resize(frame_count, [0.0, 0.0]);

        for src in sources {
            self.hrtf_params_scratch.push(GpuHrtfSourceParamAbi {
                gain: src.gain,
                itd_delay_l: src.itd_delay_l,
                itd_delay_r: src.itd_delay_r,
                enabled: u32::from(src.enabled),
            });
            self.hrtf_history_scratch.extend_from_slice(src.history);
            if src.history.len() < stride {
                self.hrtf_history_scratch
                    .resize(self.hrtf_history_scratch.len() + (stride - src.history.len()), 0.0);
            }
            for k in 0..hrir_len {
                self.hrtf_ir_scratch
                    .push([src.hrir_left[k], src.hrir_right[k]]);
            }
        }

        let timeout_ns = u64::from(timeout_us).saturating_mul(1_000);
        let res = dev
            .dispatch_hrtf_spatial(
                &self.hrtf_params_scratch,
                &self.hrtf_history_scratch,
                &self.hrtf_ir_scratch,
                frame_count as u32,
                hrir_len as u32,
                stride as u32,
                timeout_ns,
                &mut self.hrtf_out_scratch,
            )
            .map_err(|e| map_vulkan_error(e, timeout_us))?;

        for (i, pair) in self.hrtf_out_scratch.iter().enumerate() {
            out_interleaved_lr[i * 2] = pair[0];
            out_interleaved_lr[i * 2 + 1] = pair[1];
        }
        Ok(res.elapsed_us)
    }
}

/// Deterministic offline Vulkan Compute simulator with SPIR-V verification and fault injection
/// (latency budget overrun, fence timeout, VK_ERROR_DEVICE_LOST) for headless CI verification.
pub struct SimulatedVulkanGpuBackend {
    caps: VulkanAudioComputeCaps,
    available: bool,
    simulated_latency_us: u32,
    device_lost: bool,
    device_lost_once: bool,
    timeout_once: bool,
    dispatch_count: u64,
    validated_shaders: [SpirvComputeModuleInfo; 3],
}

/// Alias for test clarity when using the deterministic offline GPU compute backend.
pub type MockGpuAudioBackend = SimulatedVulkanGpuBackend;

impl SimulatedVulkanGpuBackend {
    /// Creates a deterministic simulated hardware Vulkan compute backend after validating
    /// all three embedded SPIR-V compute shaders.
    pub fn new() -> Result<Self, GpuAudioBackendError> {
        let mix_info = validate_spirv_compute_module(MIX_VOICES_SPV)
            .map_err(|e| GpuAudioBackendError::ExecutionFailed(format!("mix_voices SPV: {e}")))?;
        let fft_info = validate_spirv_compute_module(FFT_CONVOLVE_SPV)
            .map_err(|e| GpuAudioBackendError::ExecutionFailed(format!("fft_convolve SPV: {e}")))?;
        let hrtf_info = validate_spirv_compute_module(HRTF_SPATIAL_SPV)
            .map_err(|e| GpuAudioBackendError::ExecutionFailed(format!("hrtf_spatial SPV: {e}")))?;

        Ok(Self {
            caps: VulkanAudioComputeCaps {
                available: true,
                hardware_gpu: true,
                device_name: Some("HexTk Simulated Vulkan Compute GPU".to_owned()),
                dedicated_compute_queue: true,
                subgroup_size: 32,
                max_workgroup_invocations: 1024,
            },
            available: true,
            simulated_latency_us: 180,
            device_lost: false,
            device_lost_once: false,
            timeout_once: false,
            dispatch_count: 0,
            validated_shaders: [mix_info, fft_info, hrtf_info],
        })
    }

    pub fn validated_shader_info(&self, kind: AudioComputeShaderKind) -> &SpirvComputeModuleInfo {
        match kind {
            AudioComputeShaderKind::MixVoices => &self.validated_shaders[0],
            AudioComputeShaderKind::FftConvolve => &self.validated_shaders[1],
            AudioComputeShaderKind::HrtfSpatial => &self.validated_shaders[2],
        }
    }

    pub fn set_available(&mut self, available: bool) {
        self.available = available;
        self.caps.available = available;
    }

    pub fn set_simulated_latency_us(&mut self, latency_us: u32) {
        self.simulated_latency_us = latency_us;
    }

    pub fn set_device_lost(&mut self, lost: bool) {
        self.device_lost = lost;
    }

    pub fn inject_device_lost_next(&mut self) {
        self.device_lost_once = true;
    }

    pub fn inject_timeout_next(&mut self) {
        self.timeout_once = true;
    }

    pub fn reset_faults(&mut self) {
        self.device_lost = false;
        self.device_lost_once = false;
        self.timeout_once = false;
    }

    pub fn dispatch_count(&self) -> u64 {
        self.dispatch_count
    }

    fn pre_dispatch_check(&mut self, timeout_us: u32) -> Result<u32, GpuAudioBackendError> {
        if !self.available {
            return Err(GpuAudioBackendError::Unavailable(
                "simulated GPU marked unavailable".into(),
            ));
        }
        if self.device_lost || self.device_lost_once {
            self.device_lost_once = false;
            return Err(GpuAudioBackendError::DeviceLost);
        }
        if self.timeout_once {
            self.timeout_once = false;
            return Err(GpuAudioBackendError::DeadlineTimeout {
                elapsed_us: timeout_us.saturating_add(500),
                budget_us: timeout_us,
            });
        }
        self.dispatch_count = self.dispatch_count.saturating_add(1);
        Ok(self.simulated_latency_us)
    }
}

impl GpuAudioBackend for SimulatedVulkanGpuBackend {
    fn capabilities(&self) -> VulkanAudioComputeCaps {
        self.caps.clone()
    }

    fn is_available(&self) -> bool {
        self.available
    }

    fn mix_voices(
        &mut self,
        voices: &[GpuMixVoiceInput<'_>],
        frame_count: usize,
        bus_count: usize,
        timeout_us: u32,
        bus_outputs: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        let elapsed_us = self.pre_dispatch_check(timeout_us)?;
        mix_voices_scalar_reference(voices, frame_count, bus_count, bus_outputs)?;
        Ok(elapsed_us)
    }

    fn fft_convolve_block(
        &mut self,
        convolver: &mut UniformPartitionedConvolver,
        input_l: &[f32],
        input_r: &[f32],
        timeout_us: u32,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        let elapsed_us = self.pre_dispatch_check(timeout_us)?;
        convolver.process_block_cpu(input_l, input_r, out_l, out_r)?;
        Ok(elapsed_us)
    }

    fn hrtf_spatial(
        &mut self,
        sources: &[GpuHrtfSourceInput<'_>],
        frame_count: usize,
        timeout_us: u32,
        out_interleaved_lr: &mut [f32],
    ) -> Result<u32, GpuAudioBackendError> {
        let elapsed_us = self.pre_dispatch_check(timeout_us)?;
        hrtf_convolve_batch_scalar(sources, frame_count, out_interleaved_lr)?;
        Ok(elapsed_us)
    }
}

/// High-level safe GPU audio DSP engine integrating Vulkan Compute, SA01 global/controller
/// toggles, lock-free RT telemetry, 60% block deadline guards, and 64-sample cosine crossfade.
pub struct GpuAudioEngine<B: GpuAudioBackend> {
    backend: B,
    controller: AudioAccelController,
    sample_rate: u32,
    block_frames: usize,
    gpu_faulted: bool,
    pending_crossfade: bool,
    has_prev_gpu_tail: bool,
    prev_gpu_tail: Vec<f32>,
    prev_gpu_tail_l: Vec<f32>,
    prev_gpu_tail_r: Vec<f32>,
}

impl GpuAudioEngine<VulkanGpuAudioBackend> {
    /// Creates an engine backed by the host's hardware Vulkan Compute device when present.
    pub fn with_host_vulkan(
        sample_rate: u32,
        block_frames: usize,
        controller: AudioAccelController,
    ) -> Self {
        Self::new(VulkanGpuAudioBackend::try_open(), sample_rate, block_frames, controller)
    }
}

impl<B: GpuAudioBackend> GpuAudioEngine<B> {
    /// Creates a GPU audio engine with an explicit backend, sample rate, block size, and controller.
    pub fn new(
        backend: B,
        sample_rate: u32,
        block_frames: usize,
        controller: AudioAccelController,
    ) -> Self {
        let max_tail = GPU_FALLBACK_CROSSFADE_FRAMES * MAX_GPU_MIX_BUSES * 2;
        Self {
            backend,
            controller,
            sample_rate: sample_rate.max(1),
            block_frames: block_frames.max(1),
            gpu_faulted: false,
            pending_crossfade: false,
            has_prev_gpu_tail: false,
            prev_gpu_tail: vec![0.0f32; max_tail],
            prev_gpu_tail_l: vec![0.0f32; GPU_FALLBACK_CROSSFADE_FRAMES],
            prev_gpu_tail_r: vec![0.0f32; GPU_FALLBACK_CROSSFADE_FRAMES],
        }
    }

    /// Convenience constructor building a controller populated with this backend's GPU caps.
    pub fn with_policy(
        backend: B,
        sample_rate: u32,
        block_frames: usize,
        policy: AudioAccelPolicy,
    ) -> Self {
        let caps = AudioAccelCapabilities {
            simd: SimdIsa::detect_host(),
            vulkan_compute: backend.capabilities(),
            ..AudioAccelCapabilities::default()
        };
        let controller = AudioAccelController::with_capabilities(caps, policy);
        Self::new(backend, sample_rate, block_frames, controller)
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn controller(&self) -> &AudioAccelController {
        &self.controller
    }

    pub fn telemetry(&self) -> Arc<AudioAccelTelemetry> {
        self.controller.telemetry()
    }

    pub fn block_budget_us(&self) -> u32 {
        compute_gpu_block_budget_us(self.block_frames as u32, self.sample_rate)
    }

    pub fn is_gpu_faulted(&self) -> bool {
        self.gpu_faulted
    }

    /// Clears a latched GPU fault state so subsequent blocks may attempt GPU dispatch again.
    pub fn reset_gpu_fault(&mut self) {
        self.gpu_faulted = false;
        self.pending_crossfade = false;
        self.has_prev_gpu_tail = false;
    }

    fn active_cpu_backend(&self) -> AudioDspBackend {
        if sound_acceleration()
            && simd_acceleration()
            && self.controller.is_enabled()
            && self.controller.features().simd
            && self.controller.policy() != AudioAccelPolicy::ScalarReference
        {
            let isa = SimdDsp::active().isa;
            if isa.is_simd() {
                return AudioDspBackend::CpuSimd(isa);
            }
        }
        AudioDspBackend::Scalar
    }

    fn should_use_gpu(&self) -> bool {
        if self.gpu_faulted || !self.backend.is_available() {
            return false;
        }
        if !sound_acceleration() || !gpu_audio_acceleration() {
            return false;
        }
        let cfg = self.controller.config();
        if !cfg.enabled || !cfg.features.gpu_compute {
            return false;
        }
        matches!(
            cfg.policy,
            AudioAccelPolicy::Auto | AudioAccelPolicy::PreferGpuCompute
        )
    }

    fn save_interleaved_tail(&mut self, output: &[f32], frame_count: usize, channels: usize) {
        let fade = GPU_FALLBACK_CROSSFADE_FRAMES.min(frame_count);
        let needed = fade * channels;
        if self.prev_gpu_tail.len() < needed {
            self.prev_gpu_tail.resize(needed, 0.0);
        }
        for i in 0..fade {
            let src_frame = frame_count - 1 - i;
            let src_base = src_frame * channels;
            let dst_base = i * channels;
            self.prev_gpu_tail[dst_base..dst_base + channels]
                .copy_from_slice(&output[src_base..src_base + channels]);
        }
        self.has_prev_gpu_tail = true;
    }

    fn save_planar_stereo_tail(&mut self, out_l: &[f32], out_r: &[f32], frame_count: usize) {
        let fade = GPU_FALLBACK_CROSSFADE_FRAMES.min(frame_count);
        for i in 0..fade {
            let src = frame_count - 1 - i;
            self.prev_gpu_tail_l[i] = out_l[src];
            self.prev_gpu_tail_r[i] = out_r[src];
        }
        self.has_prev_gpu_tail = true;
    }

    /// Mixes up to 1,024+ voices across up to 4 stereo buses using GPU compute when enabled
    /// and within budget, seamlessly falling back with a 64-sample cosine crossfade on fault.
    pub fn mix_voices_batch(
        &mut self,
        voices: &[GpuMixVoiceInput<'_>],
        frame_count: usize,
        bus_count: usize,
        bus_outputs: &mut [f32],
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let start = Instant::now();
        let budget_us = compute_gpu_block_budget_us(frame_count as u32, self.sample_rate);
        let channels = bus_count.saturating_mul(2);

        if self.should_use_gpu() {
            match self
                .backend
                .mix_voices(voices, frame_count, bus_count, budget_us, bus_outputs)
            {
                Ok(gpu_elapsed_us) => {
                    self.save_interleaved_tail(bus_outputs, frame_count, channels);
                    let fallback_triggered = if gpu_elapsed_us > budget_us {
                        self.gpu_faulted = true;
                        self.pending_crossfade = true;
                        let _ = self
                            .controller
                            .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                        Some(AudioFallbackReason::GpuDeadlineExceeded)
                    } else {
                        None
                    };
                    let total_us = start
                        .elapsed()
                        .as_micros()
                        .min(u128::from(u32::MAX)) as u32;
                    let recorded_us = gpu_elapsed_us.max(total_us);
                    self.controller
                        .telemetry()
                        .record_block(frame_count as u32, recorded_us);
                    return Ok(GpuDispatchReport {
                        backend_used: AudioDspBackend::VulkanCompute,
                        gpu_elapsed_us,
                        total_elapsed_us: recorded_us,
                        budget_us,
                        fallback_triggered,
                        crossfade_applied: false,
                    });
                }
                Err(GpuAudioBackendError::DeviceLost) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeviceLost);
                    return self.run_mix_cpu_fallback(
                        voices,
                        frame_count,
                        bus_count,
                        bus_outputs,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeviceLost),
                        true,
                    );
                }
                Err(GpuAudioBackendError::DeadlineTimeout { .. }) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                    return self.run_mix_cpu_fallback(
                        voices,
                        frame_count,
                        bus_count,
                        bus_outputs,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeadlineExceeded),
                        true,
                    );
                }
                Err(GpuAudioBackendError::InvalidInput(msg)) => {
                    return Err(GpuAudioBackendError::InvalidInput(msg));
                }
                Err(_) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::VulkanComputeUnavailable);
                    return self.run_mix_cpu_fallback(
                        voices,
                        frame_count,
                        bus_count,
                        bus_outputs,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::VulkanComputeUnavailable),
                        true,
                    );
                }
            }
        }

        let do_crossfade = self.pending_crossfade;
        self.pending_crossfade = false;
        self.run_mix_cpu_fallback(
            voices,
            frame_count,
            bus_count,
            bus_outputs,
            budget_us,
            start,
            None,
            do_crossfade,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_mix_cpu_fallback(
        &mut self,
        voices: &[GpuMixVoiceInput<'_>],
        frame_count: usize,
        bus_count: usize,
        bus_outputs: &mut [f32],
        budget_us: u32,
        start: Instant,
        fallback_triggered: Option<AudioFallbackReason>,
        apply_crossfade: bool,
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let backend_used = self.active_cpu_backend();
        match backend_used {
            AudioDspBackend::CpuSimd(_) => {
                mix_voices_cpu_simd(voices, frame_count, bus_count, bus_outputs)?;
            }
            _ => {
                mix_voices_scalar_reference(voices, frame_count, bus_count, bus_outputs)?;
            }
        }
        let mut crossfade_applied = false;
        if apply_crossfade && self.has_prev_gpu_tail {
            let channels = bus_count * 2;
            apply_cosine_crossfade_interleaved(
                &self.prev_gpu_tail,
                bus_outputs,
                channels,
                GPU_FALLBACK_CROSSFADE_FRAMES,
            );
            crossfade_applied = true;
        }
        let total_elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.controller
            .telemetry()
            .record_block(frame_count as u32, total_elapsed_us);
        Ok(GpuDispatchReport {
            backend_used,
            gpu_elapsed_us: 0,
            total_elapsed_us,
            budget_us,
            fallback_triggered,
            crossfade_applied,
        })
    }

    /// Executes one stereo block of uniform partitioned FFT convolution reverb with
    /// real-time deadline enforcement and automatic CPU SIMD cosine-crossfade fallback.
    pub fn process_fft_convolve_block(
        &mut self,
        convolver: &mut UniformPartitionedConvolver,
        input_l: &[f32],
        input_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let start = Instant::now();
        let frame_count = convolver.partition_size();
        let budget_us = compute_gpu_block_budget_us(frame_count as u32, convolver.sample_rate());

        if self.should_use_gpu() {
            match self.backend.fft_convolve_block(
                convolver,
                input_l,
                input_r,
                budget_us,
                out_l,
                out_r,
            ) {
                Ok(gpu_elapsed_us) => {
                    self.save_planar_stereo_tail(out_l, out_r, frame_count);
                    let fallback_triggered = if gpu_elapsed_us > budget_us {
                        self.gpu_faulted = true;
                        self.pending_crossfade = true;
                        let _ = self
                            .controller
                            .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                        Some(AudioFallbackReason::GpuDeadlineExceeded)
                    } else {
                        None
                    };
                    let total_us = start
                        .elapsed()
                        .as_micros()
                        .min(u128::from(u32::MAX)) as u32;
                    let recorded_us = gpu_elapsed_us.max(total_us);
                    self.controller
                        .telemetry()
                        .record_block(frame_count as u32, recorded_us);
                    return Ok(GpuDispatchReport {
                        backend_used: AudioDspBackend::VulkanCompute,
                        gpu_elapsed_us,
                        total_elapsed_us: recorded_us,
                        budget_us,
                        fallback_triggered,
                        crossfade_applied: false,
                    });
                }
                Err(GpuAudioBackendError::DeviceLost) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeviceLost);
                    return self.run_convolve_cpu_fallback(
                        convolver,
                        input_l,
                        input_r,
                        out_l,
                        out_r,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeviceLost),
                        true,
                    );
                }
                Err(GpuAudioBackendError::DeadlineTimeout { .. }) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                    return self.run_convolve_cpu_fallback(
                        convolver,
                        input_l,
                        input_r,
                        out_l,
                        out_r,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeadlineExceeded),
                        true,
                    );
                }
                Err(GpuAudioBackendError::InvalidInput(msg)) => {
                    return Err(GpuAudioBackendError::InvalidInput(msg));
                }
                Err(_) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::VulkanComputeUnavailable);
                    return self.run_convolve_cpu_fallback(
                        convolver,
                        input_l,
                        input_r,
                        out_l,
                        out_r,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::VulkanComputeUnavailable),
                        true,
                    );
                }
            }
        }

        let do_crossfade = self.pending_crossfade;
        self.pending_crossfade = false;
        self.run_convolve_cpu_fallback(
            convolver,
            input_l,
            input_r,
            out_l,
            out_r,
            budget_us,
            start,
            None,
            do_crossfade,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_convolve_cpu_fallback(
        &mut self,
        convolver: &mut UniformPartitionedConvolver,
        input_l: &[f32],
        input_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
        budget_us: u32,
        start: Instant,
        fallback_triggered: Option<AudioFallbackReason>,
        apply_crossfade: bool,
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let backend_used = self.active_cpu_backend();
        convolver.process_block_cpu(input_l, input_r, out_l, out_r)?;
        let mut crossfade_applied = false;
        if apply_crossfade && self.has_prev_gpu_tail {
            apply_cosine_crossfade_planar(
                &self.prev_gpu_tail_l,
                out_l,
                GPU_FALLBACK_CROSSFADE_FRAMES,
            );
            apply_cosine_crossfade_planar(
                &self.prev_gpu_tail_r,
                out_r,
                GPU_FALLBACK_CROSSFADE_FRAMES,
            );
            crossfade_applied = true;
        }
        let total_elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.controller
            .telemetry()
            .record_block(convolver.partition_size() as u32, total_elapsed_us);
        Ok(GpuDispatchReport {
            backend_used,
            gpu_elapsed_us: 0,
            total_elapsed_us,
            budget_us,
            fallback_triggered,
            crossfade_applied,
        })
    }

    /// Executes batched binaural HRIR convolution for 128+ 3D audio sources in a single
    /// dispatch with real-time deadline protection and cosine crossfade fallback.
    pub fn hrtf_convolve_batch(
        &mut self,
        sources: &[GpuHrtfSourceInput<'_>],
        frame_count: usize,
        out_interleaved_lr: &mut [f32],
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let start = Instant::now();
        let budget_us = compute_gpu_block_budget_us(frame_count as u32, self.sample_rate);

        if self.should_use_gpu() {
            match self
                .backend
                .hrtf_spatial(sources, frame_count, budget_us, out_interleaved_lr)
            {
                Ok(gpu_elapsed_us) => {
                    self.save_interleaved_tail(out_interleaved_lr, frame_count, 2);
                    let fallback_triggered = if gpu_elapsed_us > budget_us {
                        self.gpu_faulted = true;
                        self.pending_crossfade = true;
                        let _ = self
                            .controller
                            .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                        Some(AudioFallbackReason::GpuDeadlineExceeded)
                    } else {
                        None
                    };
                    let total_us = start
                        .elapsed()
                        .as_micros()
                        .min(u128::from(u32::MAX)) as u32;
                    let recorded_us = gpu_elapsed_us.max(total_us);
                    self.controller
                        .telemetry()
                        .record_block(frame_count as u32, recorded_us);
                    return Ok(GpuDispatchReport {
                        backend_used: AudioDspBackend::VulkanCompute,
                        gpu_elapsed_us,
                        total_elapsed_us: recorded_us,
                        budget_us,
                        fallback_triggered,
                        crossfade_applied: false,
                    });
                }
                Err(GpuAudioBackendError::DeviceLost) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeviceLost);
                    return self.run_hrtf_cpu_fallback(
                        sources,
                        frame_count,
                        out_interleaved_lr,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeviceLost),
                        true,
                    );
                }
                Err(GpuAudioBackendError::DeadlineTimeout { .. }) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::GpuDeadlineExceeded);
                    return self.run_hrtf_cpu_fallback(
                        sources,
                        frame_count,
                        out_interleaved_lr,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::GpuDeadlineExceeded),
                        true,
                    );
                }
                Err(GpuAudioBackendError::InvalidInput(msg)) => {
                    return Err(GpuAudioBackendError::InvalidInput(msg));
                }
                Err(_) => {
                    self.gpu_faulted = true;
                    let _ = self
                        .controller
                        .record_runtime_fallback(AudioFallbackReason::VulkanComputeUnavailable);
                    return self.run_hrtf_cpu_fallback(
                        sources,
                        frame_count,
                        out_interleaved_lr,
                        budget_us,
                        start,
                        Some(AudioFallbackReason::VulkanComputeUnavailable),
                        true,
                    );
                }
            }
        }

        let do_crossfade = self.pending_crossfade;
        self.pending_crossfade = false;
        self.run_hrtf_cpu_fallback(
            sources,
            frame_count,
            out_interleaved_lr,
            budget_us,
            start,
            None,
            do_crossfade,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_hrtf_cpu_fallback(
        &mut self,
        sources: &[GpuHrtfSourceInput<'_>],
        frame_count: usize,
        out_interleaved_lr: &mut [f32],
        budget_us: u32,
        start: Instant,
        fallback_triggered: Option<AudioFallbackReason>,
        apply_crossfade: bool,
    ) -> Result<GpuDispatchReport, GpuAudioBackendError> {
        let backend_used = self.active_cpu_backend();
        match backend_used {
            AudioDspBackend::CpuSimd(_) => {
                hrtf_convolve_batch_cpu_simd(sources, frame_count, out_interleaved_lr)?;
            }
            _ => {
                hrtf_convolve_batch_scalar(sources, frame_count, out_interleaved_lr)?;
            }
        }
        let mut crossfade_applied = false;
        if apply_crossfade && self.has_prev_gpu_tail {
            apply_cosine_crossfade_interleaved(
                &self.prev_gpu_tail,
                out_interleaved_lr,
                2,
                GPU_FALLBACK_CROSSFADE_FRAMES,
            );
            crossfade_applied = true;
        }
        let total_elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.controller
            .telemetry()
            .record_block(frame_count as u32, total_elapsed_us);
        Ok(GpuDispatchReport {
            backend_used,
            gpu_elapsed_us: 0,
            total_elapsed_us,
            budget_us,
            fallback_triggered,
            crossfade_applied,
        })
    }
}
