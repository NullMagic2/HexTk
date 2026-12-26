//! Module: hextk_audio::biquad
//! Purpose: Allocation-free multi-channel SIMD biquad filter bank and parametric EQ cascade.
//! Created: 2026-12-26
//! Architecture: Implements Robert Bristow-Johnson Audio EQ Cookbook biquads in Transposed
//! Direct Form II with up to 8 channels stepped in parallel via SimdDsp::biquad_step_8.
//! Denormals are flushed inside the SIMD/scalar leaf kernels; zero allocations on audio paths.

#![deny(unsafe_code)]

use crate::simd::SimdDsp;
use std::f64::consts::TAU;

/// Maximum parallel lanes stepped in one SIMD biquad bank.
pub const MAX_BIQUAD_LANES: usize = 8;

/// Standard RBJ biquad filter topologies plus distance-based air absorption.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BiquadFilterType {
    Bypass,
    LowPass { cutoff_hz: f32, q: f32 },
    HighPass { cutoff_hz: f32, q: f32 },
    BandPass { center_hz: f32, q: f32 },
    Notch { center_hz: f32, q: f32 },
    LowShelf { shelf_hz: f32, gain_db: f32, slope: f32 },
    HighShelf { shelf_hz: f32, gain_db: f32, slope: f32 },
    PeakingEq { center_hz: f32, gain_db: f32, q: f32 },
    /// Physically inspired distance air-absorption low-pass filter for 3D spatial audio.
    AirAbsorption { distance_meters: f32 },
}

/// Normalized Direct-Form II biquad coefficients (a0 normalized to 1.0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoefficients {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Default for BiquadCoefficients {
    fn default() -> Self {
        Self::bypass()
    }
}

impl BiquadCoefficients {
    pub const fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// Computes normalized RBJ biquad coefficients for the given filter type and sample rate.
    pub fn design(filter: BiquadFilterType, sample_rate: f32) -> Self {
        let sr = f64::from(sample_rate).max(1_000.0);
        let nyquist = sr * 0.495;
        match filter {
            BiquadFilterType::Bypass => Self::bypass(),
            BiquadFilterType::LowPass { cutoff_hz, q } => {
                let freq = f64::from(cutoff_hz).clamp(10.0, nyquist);
                let q = f64::from(q).clamp(0.05, 50.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w / (2.0 * q);
                let b1 = 1.0 - cos_w;
                let b0 = b1 * 0.5;
                let b2 = b0;
                let a0 = 1.0 + alpha;
                let a1 = -2.0 * cos_w;
                let a2 = 1.0 - alpha;
                Self::normalize(b0, b1, b2, a0, a1, a2)
            }
            BiquadFilterType::HighPass { cutoff_hz, q } => {
                let freq = f64::from(cutoff_hz).clamp(10.0, nyquist);
                let q = f64::from(q).clamp(0.05, 50.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w / (2.0 * q);
                let b0 = (1.0 + cos_w) * 0.5;
                let b1 = -(1.0 + cos_w);
                let b2 = b0;
                let a0 = 1.0 + alpha;
                let a1 = -2.0 * cos_w;
                let a2 = 1.0 - alpha;
                Self::normalize(b0, b1, b2, a0, a1, a2)
            }
            BiquadFilterType::BandPass { center_hz, q } => {
                let freq = f64::from(center_hz).clamp(10.0, nyquist);
                let q = f64::from(q).clamp(0.05, 50.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w / (2.0 * q);
                Self::normalize(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w, 1.0 - alpha)
            }
            BiquadFilterType::Notch { center_hz, q } => {
                let freq = f64::from(center_hz).clamp(10.0, nyquist);
                let q = f64::from(q).clamp(0.05, 50.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w / (2.0 * q);
                Self::normalize(
                    1.0,
                    -2.0 * cos_w,
                    1.0,
                    1.0 + alpha,
                    -2.0 * cos_w,
                    1.0 - alpha,
                )
            }
            BiquadFilterType::LowShelf {
                shelf_hz,
                gain_db,
                slope,
            } => {
                let freq = f64::from(shelf_hz).clamp(10.0, nyquist);
                let a = 10.0f64.powf(f64::from(gain_db) / 40.0);
                let s = f64::from(slope).clamp(0.1, 4.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w * 0.5 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
                let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
                let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
                let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
                let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
                let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;
                Self::normalize(b0, b1, b2, a0, a1, a2)
            }
            BiquadFilterType::HighShelf {
                shelf_hz,
                gain_db,
                slope,
            } => {
                let freq = f64::from(shelf_hz).clamp(10.0, nyquist);
                let a = 10.0f64.powf(f64::from(gain_db) / 40.0);
                let s = f64::from(slope).clamp(0.1, 4.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w * 0.5 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
                let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
                let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
                let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
                let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
                let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;
                Self::normalize(b0, b1, b2, a0, a1, a2)
            }
            BiquadFilterType::PeakingEq {
                center_hz,
                gain_db,
                q,
            } => {
                let freq = f64::from(center_hz).clamp(10.0, nyquist);
                let a = 10.0f64.powf(f64::from(gain_db) / 40.0);
                let q = f64::from(q).clamp(0.05, 50.0);
                let w0 = TAU * freq / sr;
                let (sin_w, cos_w) = w0.sin_cos();
                let alpha = sin_w / (2.0 * q);
                Self::normalize(
                    1.0 + alpha * a,
                    -2.0 * cos_w,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos_w,
                    1.0 - alpha / a,
                )
            }
            BiquadFilterType::AirAbsorption { distance_meters } => {
                let d = distance_meters.max(0.0);
                if d < 0.5 {
                    return Self::bypass();
                }
                // Maps distance (0.5 m .. 200 m) smoothly to a low-pass cutoff (20 kHz .. 900 Hz).
                let cutoff = (20_000.0 * (-0.018 * d).exp()).clamp(900.0, 20_000.0);
                Self::design(
                    BiquadFilterType::LowPass {
                        cutoff_hz: cutoff,
                        q: std::f32::consts::FRAC_1_SQRT_2,
                    },
                    sample_rate,
                )
            }
        }
    }

    fn normalize(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv_a0 = 1.0 / a0;
        Self {
            b0: (b0 * inv_a0) as f32,
            b1: (b1 * inv_a0) as f32,
            b2: (b2 * inv_a0) as f32,
            a1: (a1 * inv_a0) as f32,
            a2: (a2 * inv_a0) as f32,
        }
    }
}

/// SIMD-accelerated 1..=8 lane biquad filter bank stepped in parallel via SimdDsp::biquad_step_8.
#[derive(Clone, Debug)]
pub struct BiquadBank {
    channels: usize,
    b0: [f32; MAX_BIQUAD_LANES],
    b1: [f32; MAX_BIQUAD_LANES],
    b2: [f32; MAX_BIQUAD_LANES],
    a1: [f32; MAX_BIQUAD_LANES],
    a2: [f32; MAX_BIQUAD_LANES],
    z1: [f32; MAX_BIQUAD_LANES],
    z2: [f32; MAX_BIQUAD_LANES],
}

impl BiquadBank {
    /// Creates a bank for channels (clamped to 1..=8) initialized to Bypass.
    pub fn new(channels: usize) -> Self {
        Self::with_coefficients(channels, BiquadCoefficients::bypass())
    }

    /// Creates a bank with identical coefficients across all active lanes.
    pub fn with_coefficients(channels: usize, coeff: BiquadCoefficients) -> Self {
        let channels = channels.clamp(1, MAX_BIQUAD_LANES);
        let mut bank = Self {
            channels,
            b0: [1.0; MAX_BIQUAD_LANES],
            b1: [0.0; MAX_BIQUAD_LANES],
            b2: [0.0; MAX_BIQUAD_LANES],
            a1: [0.0; MAX_BIQUAD_LANES],
            a2: [0.0; MAX_BIQUAD_LANES],
            z1: [0.0; MAX_BIQUAD_LANES],
            z2: [0.0; MAX_BIQUAD_LANES],
        };
        bank.set_all_coefficients(coeff);
        bank
    }

    pub const fn channels(&self) -> usize {
        self.channels
    }

    pub fn set_all_coefficients(&mut self, coeff: BiquadCoefficients) {
        for ch in 0..self.channels {
            self.set_lane_coefficients(ch, coeff);
        }
    }

    pub fn set_lane_coefficients(&mut self, lane: usize, coeff: BiquadCoefficients) {
        if lane >= MAX_BIQUAD_LANES {
            return;
        }
        self.b0[lane] = coeff.b0;
        self.b1[lane] = coeff.b1;
        self.b2[lane] = coeff.b2;
        self.a1[lane] = coeff.a1;
        self.a2[lane] = coeff.a2;
    }

    pub fn set_all_filter(&mut self, filter: BiquadFilterType, sample_rate: f32) {
        self.set_all_coefficients(BiquadCoefficients::design(filter, sample_rate));
    }

    pub fn set_lane_filter(&mut self, lane: usize, filter: BiquadFilterType, sample_rate: f32) {
        self.set_lane_coefficients(lane, BiquadCoefficients::design(filter, sample_rate));
    }

    pub fn reset_state(&mut self) {
        self.z1 = [0.0; MAX_BIQUAD_LANES];
        self.z2 = [0.0; MAX_BIQUAD_LANES];
    }

    /// Steps all 8 lanes in one SIMD vector operation (zero heap allocations).
    #[inline]
    pub fn process_frame_8(&mut self, frame: &mut [f32; MAX_BIQUAD_LANES]) {
        SimdDsp::biquad_step_8(
            frame,
            &self.b0,
            &self.b1,
            &self.b2,
            &self.a1,
            &self.a2,
            &mut self.z1,
            &mut self.z2,
        );
    }

    /// Processes interleaved frames (self.channels samples per frame) in place.
    pub fn process_interleaved_in_place(&mut self, samples: &mut [f32]) {
        let ch = self.channels;
        let vt = SimdDsp::active();
        if ch == MAX_BIQUAD_LANES {
            for frame in samples.chunks_exact_mut(MAX_BIQUAD_LANES) {
                let arr: &mut [f32; MAX_BIQUAD_LANES] =
                    frame.try_into().expect("8-channel biquad frame");
                (vt.biquad_step_8)(
                    arr,
                    &self.b0,
                    &self.b1,
                    &self.b2,
                    &self.a1,
                    &self.a2,
                    &mut self.z1,
                    &mut self.z2,
                );
            }
            return;
        }
        let mut scratch = [0.0f32; MAX_BIQUAD_LANES];
        for frame in samples.chunks_exact_mut(ch) {
            scratch[..ch].copy_from_slice(frame);
            (vt.biquad_step_8)(
                &mut scratch,
                &self.b0,
                &self.b1,
                &self.b2,
                &self.a1,
                &self.a2,
                &mut self.z1,
                &mut self.z2,
            );
            frame.copy_from_slice(&scratch[..ch]);
        }
    }

    /// Processes interleaved frames from src into dst without mutating src.
    pub fn process_interleaved_into(&mut self, src: &[f32], dst: &mut [f32]) {
        let n = src.len().min(dst.len());
        let aligned = (n / self.channels) * self.channels;
        dst[..aligned].copy_from_slice(&src[..aligned]);
        self.process_interleaved_in_place(&mut dst[..aligned]);
    }
}

/// Multi-band serial cascade of BiquadBank stages for parametric EQ and spatial filtering.
#[derive(Clone, Debug)]
pub struct BiquadCascade {
    channels: usize,
    stages: Vec<BiquadBank>,
}

impl BiquadCascade {
    pub fn new(channels: usize, filters: &[BiquadFilterType], sample_rate: f32) -> Self {
        let channels = channels.clamp(1, MAX_BIQUAD_LANES);
        let stages = filters
            .iter()
            .map(|&f| {
                BiquadBank::with_coefficients(channels, BiquadCoefficients::design(f, sample_rate))
            })
            .collect();
        Self { channels, stages }
    }

    pub const fn channels(&self) -> usize {
        self.channels
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    pub fn stage_mut(&mut self, index: usize) -> Option<&mut BiquadBank> {
        self.stages.get_mut(index)
    }

    pub fn reset_state(&mut self) {
        for stage in &mut self.stages {
            stage.reset_state();
        }
    }

    pub fn process_interleaved_in_place(&mut self, samples: &mut [f32]) {
        for stage in &mut self.stages {
            stage.process_interleaved_in_place(samples);
        }
    }
}
