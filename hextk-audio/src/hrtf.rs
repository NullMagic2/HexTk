//! Module: hextk_audio::hrtf
//! Purpose: Pure-Rust embedded minimum-phase KEMAR-inspired HRIR dataset and spherical
//! bilinear interpolation for zero-dependency 3D binaural spatialization.
//! Created: 2026-12-26
//! Architecture: Precomputes a compact spherical grid (7 elevations x 36 azimuths x 2 ears x
//! 64 taps, 32-byte friendly length matching SA03 SIMD dot_product_64 and SA06 hrtf_spatial)
//! with Woodworth-Schlosberg ITD, spherical head-shadow ILD, pinna spectral notches, and
//! optional custom SOFA/KEMAR table injection at runtime.

#![deny(unsafe_code)]

use std::f32::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};

/// HRIR impulse length in taps (matches SA03 64-tap SIMD dot product and SA06 GPU HRTF shader).
pub const HRTF_TAP_COUNT: usize = 64;

/// Number of elevation rings in the embedded KEMAR spherical dataset.
pub const HRTF_ELEVATION_COUNT: usize = 7;

/// Number of azimuth steps per elevation ring (10-degree uniform spacing).
pub const HRTF_AZIMUTH_COUNT: usize = 36;

/// Elevation angles in degrees covered by the embedded dataset.
pub const HRTF_ELEVATIONS_DEG: [f32; HRTF_ELEVATION_COUNT] =
    [-40.0, -20.0, 0.0, 20.0, 40.0, 60.0, 80.0];

/// Typical human head radius in meters (KEMAR anthropometric average).
pub const KEMAR_HEAD_RADIUS_METERS: f32 = 0.0875;

/// Nominal speed of sound in dry air at 20 C (meters per second).
pub const SPEED_OF_SOUND_MPS: f32 = 343.3;

/// One directional binaural HRIR entry with separate left/right impulse responses and ITDs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HrtfSample {
    pub hrir_left: [f32; HRTF_TAP_COUNT],
    pub hrir_right: [f32; HRTF_TAP_COUNT],
    pub itd_delay_l: f32,
    pub itd_delay_r: f32,
}

impl Default for HrtfSample {
    fn default() -> Self {
        let mut l = [0.0f32; HRTF_TAP_COUNT];
        let mut r = [0.0f32; HRTF_TAP_COUNT];
        l[0] = 1.0;
        r[0] = 1.0;
        Self {
            hrir_left: l,
            hrir_right: r,
            itd_delay_l: 0.0,
            itd_delay_r: 0.0,
        }
    }
}

/// Spherical minimum-phase HRIR lookup table supporting smooth bilinear interpolation.
#[derive(Clone, Debug)]
pub struct HrtfDataset {
    sample_rate: u32,
    elevations_deg: Vec<f32>,
    azimuth_count: usize,
    entries: Vec<HrtfSample>,
}

static EMBEDDED_48K: OnceLock<Arc<HrtfDataset>> = OnceLock::new();
static EMBEDDED_44K: OnceLock<Arc<HrtfDataset>> = OnceLock::new();

impl HrtfDataset {
    /// Returns a cached embedded KEMAR-inspired HRIR dataset for common sample rates
    /// (or builds one on demand for custom sample rates).
    pub fn embedded_kemar(sample_rate: u32) -> Arc<Self> {
        let rate = sample_rate.clamp(8_000, 192_000);
        match rate {
            48_000 => Arc::clone(EMBEDDED_48K.get_or_init(|| Arc::new(Self::build_kemar(48_000)))),
            44_100 => Arc::clone(EMBEDDED_44K.get_or_init(|| Arc::new(Self::build_kemar(44_100)))),
            other => Arc::new(Self::build_kemar(other)),
        }
    }

    /// Constructs a custom HRIR table (for external SOFA/KEMAR loaders).
    pub fn from_custom_table(
        sample_rate: u32,
        elevations_deg: Vec<f32>,
        azimuth_count: usize,
        entries: Vec<HrtfSample>,
    ) -> Option<Self> {
        if sample_rate == 0
            || elevations_deg.is_empty()
            || azimuth_count == 0
            || entries.len() != elevations_deg.len().checked_mul(azimuth_count)?
        {
            return None;
        }
        Some(Self {
            sample_rate,
            elevations_deg,
            azimuth_count,
            entries,
        })
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Approximate memory footprint of the table in bytes.
    pub fn table_bytes(&self) -> usize {
        self.entries.len() * std::mem::size_of::<HrtfSample>()
    }

    /// Samples a smoothly interpolated HRIR pair and fractional ITD for the given
    /// listener-relative azimuth (0 = front, +PI/2 = right, -PI/2 = left) and elevation.
    pub fn sample_direction(&self, azimuth_rad: f32, elevation_rad: f32) -> HrtfSample {
        let elev_deg = elevation_rad.to_degrees();
        let (e0, e1, et) = self.locate_elevation(elev_deg);

        // Wrap azimuth into [0, TAU).
        let az_wrapped = azimuth_rad.rem_euclid(TAU);
        let az_pos = (az_wrapped / TAU) * self.azimuth_count as f32;
        let a0 = (az_pos.floor() as usize) % self.azimuth_count;
        let a1 = (a0 + 1) % self.azimuth_count;
        let at = az_pos - az_pos.floor();

        let s00 = &self.entries[e0 * self.azimuth_count + a0];
        let s01 = &self.entries[e0 * self.azimuth_count + a1];
        let s10 = &self.entries[e1 * self.azimuth_count + a0];
        let s11 = &self.entries[e1 * self.azimuth_count + a1];

        let w00 = (1.0 - et) * (1.0 - at);
        let w01 = (1.0 - et) * at;
        let w10 = et * (1.0 - at);
        let w11 = et * at;

        let mut out = HrtfSample {
            hrir_left: [0.0; HRTF_TAP_COUNT],
            hrir_right: [0.0; HRTF_TAP_COUNT],
            itd_delay_l: w00 * s00.itd_delay_l
                + w01 * s01.itd_delay_l
                + w10 * s10.itd_delay_l
                + w11 * s11.itd_delay_l,
            itd_delay_r: w00 * s00.itd_delay_r
                + w01 * s01.itd_delay_r
                + w10 * s10.itd_delay_r
                + w11 * s11.itd_delay_r,
        };

        for k in 0..HRTF_TAP_COUNT {
            out.hrir_left[k] = w00 * s00.hrir_left[k]
                + w01 * s01.hrir_left[k]
                + w10 * s10.hrir_left[k]
                + w11 * s11.hrir_left[k];
            out.hrir_right[k] = w00 * s00.hrir_right[k]
                + w01 * s01.hrir_right[k]
                + w10 * s10.hrir_right[k]
                + w11 * s11.hrir_right[k];
        }
        out
    }

    fn locate_elevation(&self, elev_deg: f32) -> (usize, usize, f32) {
        let last = self.elevations_deg.len() - 1;
        if elev_deg <= self.elevations_deg[0] {
            return (0, 0, 0.0);
        }
        if elev_deg >= self.elevations_deg[last] {
            return (last, last, 0.0);
        }
        for idx in 0..last {
            let lo = self.elevations_deg[idx];
            let hi = self.elevations_deg[idx + 1];
            if elev_deg >= lo && elev_deg <= hi {
                let span = (hi - lo).max(1e-4);
                return (idx, idx + 1, ((elev_deg - lo) / span).clamp(0.0, 1.0));
            }
        }
        (last, last, 0.0)
    }

    fn build_kemar(sample_rate: u32) -> Self {
        let mut entries = Vec::with_capacity(HRTF_ELEVATION_COUNT * HRTF_AZIMUTH_COUNT);
        for &elev_deg in &HRTF_ELEVATIONS_DEG {
            let elev_rad = elev_deg.to_radians();
            for az_idx in 0..HRTF_AZIMUTH_COUNT {
                let az_rad = (az_idx as f32 / HRTF_AZIMUTH_COUNT as f32) * TAU;
                entries.push(synthesize_kemar_hrir(az_rad, elev_rad, sample_rate));
            }
        }
        Self {
            sample_rate,
            elevations_deg: HRTF_ELEVATIONS_DEG.to_vec(),
            azimuth_count: HRTF_AZIMUTH_COUNT,
            entries,
        }
    }
}

/// Computes Woodworth-Schlosberg interaural time difference in samples for left and right ears.
/// Positive azimuth points to the listener's right ear, delaying the left ear.
pub fn woodworth_itd_samples(azimuth_rad: f32, elevation_rad: f32, sample_rate: u32) -> (f32, f32) {
    let lateral = (azimuth_rad.sin() * elevation_rad.cos()).clamp(-1.0, 1.0);
    let theta = lateral.abs().asin();
    let itd_sec = (KEMAR_HEAD_RADIUS_METERS / SPEED_OF_SOUND_MPS) * (theta.sin() + theta);
    let itd_samples = (itd_sec * sample_rate as f32).clamp(0.0, 48.0);
    if lateral >= 0.0 {
        (itd_samples, 0.0)
    } else {
        (0.0, itd_samples)
    }
}

/// Synthesizes a physically motivated 64-tap minimum-phase HRIR pair for (azimuth, elevation).
fn synthesize_kemar_hrir(azimuth_rad: f32, elevation_rad: f32, sample_rate: u32) -> HrtfSample {
    let (itd_delay_l, itd_delay_r) = woodworth_itd_samples(azimuth_rad, elevation_rad, sample_rate);
    let sr = sample_rate as f32;

    // Direction unit vector in listener frame: +X right, +Y up, +Z forward.
    let cos_el = elevation_rad.cos();
    let dx = azimuth_rad.sin() * cos_el;
    let dy = elevation_rad.sin();
    let dz = azimuth_rad.cos() * cos_el;

    // Ear incidence cosines: ipsilateral (+1.0) vs contralateral (-1.0).
    let left_inc = (-dx).clamp(-1.0, 1.0);
    let right_inc = dx.clamp(-1.0, 1.0);

    let hrir_left = synthesize_ear_ir(left_inc, dy, dz, sr);
    let hrir_right = synthesize_ear_ir(right_inc, dy, dz, sr);

    HrtfSample {
        hrir_left,
        hrir_right,
        itd_delay_l,
        itd_delay_r,
    }
}

/// Generates one 64-tap minimum-phase ear IR combining spherical head-shadowing,
/// pinna elevation notch, front-back concha cue, and subtle shoulder bounce.
fn synthesize_ear_ir(ear_inc: f32, up_y: f32, front_z: f32, sample_rate: f32) -> [f32; HRTF_TAP_COUNT] {
    // 1. Head shadow ILD gain and low-pass pole: contralateral ear loses high frequencies.
    let shadow = (0.5 * (ear_inc + 1.0)).clamp(0.0, 1.0);
    let ear_gain = 0.38 + 0.62 * shadow.powf(0.75);
    // Low-pass cutoff from 2.4 kHz (far shadow) to 18.5 kHz (ipsilateral).
    let shadow_cutoff = 2_400.0 + 16_100.0 * shadow;
    let alpha_lp = (-TAU * shadow_cutoff / sample_rate).exp().clamp(0.05, 0.96);

    // 2. Pinna elevation notch (shifts upward from ~5.5 kHz below to ~10.5 kHz above).
    let notch_hz = (7_200.0 + 2_800.0 * up_y).clamp(4_500.0, 12_000.0);
    let notch_w = TAU * notch_hz / sample_rate;
    let notch_depth = 0.22 * (1.0 - 0.35 * up_y.abs());

    // 3. Front-back spectral cue: rear sources attenuate ~3-5 kHz concha presence slightly.
    let rear_factor = (0.5 * (1.0 - front_z)).clamp(0.0, 1.0);
    let concha_w = TAU * 4_200.0 / sample_rate;
    let concha_dip = 0.14 * rear_factor;

    // 4. Shoulder/torso early bounce (~0.65 ms delay, stronger for elevated sources).
    let bounce_tap = ((0.00065 * sample_rate).round() as usize).clamp(4, HRTF_TAP_COUNT - 4);
    let bounce_gain = 0.08 * (0.4 + 0.6 * ((up_y + 1.0) * 0.5));

    // Build minimum-phase impulse by filtering a unit impulse through our head/pinna model.
    let mut ir = [0.0f32; HRTF_TAP_COUNT];
    let mut lp_state = 0.0f32;
    for (n, dst) in ir.iter_mut().enumerate() {
        let mut x = if n == 0 { 1.0f32 } else { 0.0f32 };
        if n == bounce_tap {
            x += bounce_gain;
        }
        // Single-pole head-shadow lowpass.
        lp_state = (1.0 - alpha_lp) * x + alpha_lp * lp_state;

        // Minimum-phase damped pinna + concha spectral shaping in early taps.
        let t = n as f32;
        let pinna = if n > 0 && n < 24 {
            let env = (-0.28 * t).exp();
            -notch_depth * env * (notch_w * t).cos() - concha_dip * env * (concha_w * t).cos()
        } else {
            0.0
        };

        // Smooth Hann tail taper over the last 16 taps so IR decays cleanly to zero.
        let taper = if n >= HRTF_TAP_COUNT - 16 {
            let u = (n - (HRTF_TAP_COUNT - 16)) as f32 / 16.0;
            0.5 * (1.0 + (PI * u).cos())
        } else {
            1.0
        };

        *dst = (lp_state + pinna * 0.25) * ear_gain * taper;
    }

    // Normalize L2 energy proportional to ear_gain so total binaural loudness stays calibrated.
    let energy: f32 = ir.iter().map(|v| v * v).sum::<f32>().sqrt();
    if energy > 1e-6 {
        let scale = ear_gain / energy;
        for v in &mut ir {
            *v *= scale;
        }
    }
    ir
}
