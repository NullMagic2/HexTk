//! Module: hextk_audio::spatial
//! Purpose: Unified 3D spatial audio scene engine (AudioScene, AudioListener, AudioSource3D)
//! with Doppler shift, distance rolloff, directional cones, SA03 air absorption, and three
//! pluggable backends: built-in SIMD/GPU HRTF, dynamic OpenAL, and Windows Spatial Audio.
//! Created: 2026-12-26
//! Architecture: Preallocates per-source history, Doppler phase, air-absorption biquad state,
//! and convolution scratch buffers so render_block performs zero heap allocations on RT paths.
//! Transparently respects SA01 global sound/spatial/GPU toggles with live backend switching.

#![deny(unsafe_code)]

use crate::accel::{
    AudioAccelController, AudioAccelTelemetry, AudioFallbackReason, AudioSpatialBackend,
    gpu_audio_acceleration, sound_acceleration, spatial_hardware_acceleration,
};
use crate::biquad::{BiquadCoefficients, BiquadFilterType};
use crate::gpu_dsp::{GpuAudioBackend, GpuAudioEngine, GpuHrtfSourceInput};
use crate::hrtf::{HRTF_TAP_COUNT, HrtfDataset, HrtfSample, SPEED_OF_SOUND_MPS};
use crate::openal_bridge::{
    AL_EXPONENT_DISTANCE_CLAMPED, AL_INVERSE_DISTANCE, AL_INVERSE_DISTANCE_CLAMPED,
    AL_LINEAR_DISTANCE_CLAMPED, OpenAlBridgeBackend, OpenAlListenerState, OpenAlSourceState,
};
use crate::simd::SimdDsp;
use hex_toolkit::{
    AUDIO_OBJECT_TYPE_DYNAMIC, SpatialAudioClientCapabilities, WindowsSpatialObjectDescriptor,
    WindowsSpatialPassReport, clamp_dynamic_object_budget, probe_windows_spatial_audio_caps,
};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Instant;

/// Maximum integer ITD padding frames reserved ahead of the 64-tap HRIR history window.
pub const MAX_SPATIAL_ITD_FRAMES: usize = 56;
const HISTORY_EXTRA: usize = HRTF_TAP_COUNT + MAX_SPATIAL_ITD_FRAMES;

/// 3D Cartesian vector (meters or meters/second) using right-handed coordinates
/// (+X right, +Y up, -Z or custom forward via AudioListener).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub const fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }

    pub const fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
            z: self.z - other.z,
        }
    }

    pub const fn scale(self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }

    pub const fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub const fn cross(self, other: Self) -> Self {
        Self {
            x: self.y * other.z - self.z * other.y,
            y: self.z * other.x - self.x * other.z,
            z: self.x * other.y - self.y * other.x,
        }
    }

    pub fn length(self) -> f32 {
        self.dot(self).max(0.0).sqrt()
    }

    pub fn distance(self, other: Self) -> f32 {
        self.sub(other).length()
    }

    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-6 {
            self.scale(1.0 / len)
        } else {
            Self::new(0.0, 0.0, -1.0)
        }
    }
}

/// OpenAL-compatible distance attenuation rolloff curve.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DistanceModel {
    #[default]
    InverseClamped,
    Inverse,
    LinearClamped,
    ExponentialClamped,
    None,
}

impl DistanceModel {
    pub const fn to_openal_token(self) -> i32 {
        match self {
            Self::Inverse => AL_INVERSE_DISTANCE,
            Self::InverseClamped | Self::None => AL_INVERSE_DISTANCE_CLAMPED,
            Self::LinearClamped => AL_LINEAR_DISTANCE_CLAMPED,
            Self::ExponentialClamped => AL_EXPONENT_DISTANCE_CLAMPED,
        }
    }

    pub fn attenuation(
        self,
        distance: f32,
        ref_dist: f32,
        max_dist: f32,
        rolloff: f32,
    ) -> f32 {
        let ref_d = ref_dist.max(1e-4);
        let max_d = max_dist.max(ref_d + 1e-4);
        let r = rolloff.max(0.0);
        match self {
            Self::None => 1.0,
            Self::Inverse => {
                let d = distance.max(ref_d);
                (ref_d / (ref_d + r * (d - ref_d))).clamp(0.0, 1.0)
            }
            Self::InverseClamped => {
                let d = distance.clamp(ref_d, max_d);
                (ref_d / (ref_d + r * (d - ref_d))).clamp(0.0, 1.0)
            }
            Self::LinearClamped => {
                let d = distance.clamp(ref_d, max_d);
                (1.0 - r * (d - ref_d) / (max_d - ref_d)).clamp(0.0, 1.0)
            }
            Self::ExponentialClamped => {
                let d = distance.clamp(ref_d, max_d);
                (d / ref_d).powf(-r).clamp(0.0, 1.0)
            }
        }
    }
}

/// Directional radiation cone for an AudioSource3D.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundCone {
    pub inner_angle_rad: f32,
    pub outer_angle_rad: f32,
    pub outer_gain: f32,
}

impl Default for SoundCone {
    fn default() -> Self {
        Self::omnidirectional()
    }
}

impl SoundCone {
    pub const fn omnidirectional() -> Self {
        Self {
            inner_angle_rad: TAU,
            outer_angle_rad: TAU,
            outer_gain: 1.0,
        }
    }

    pub fn from_degrees(inner_deg: f32, outer_deg: f32, outer_gain: f32) -> Self {
        let inner = inner_deg.clamp(0.0, 360.0).to_radians();
        let outer = outer_deg.clamp(inner_deg.clamp(0.0, 360.0), 360.0).to_radians();
        Self {
            inner_angle_rad: inner,
            outer_angle_rad: outer,
            outer_gain: outer_gain.clamp(0.0, 1.0),
        }
    }

    /// Evaluates directional cone gain for the off-axis angle in radians.
    pub fn attenuation(&self, off_axis_rad: f32) -> f32 {
        let half_inner = self.inner_angle_rad * 0.5;
        let half_outer = self.outer_angle_rad * 0.5;
        if off_axis_rad <= half_inner {
            1.0
        } else if off_axis_rad >= half_outer {
            self.outer_gain
        } else {
            let span = (half_outer - half_inner).max(1e-5);
            let t = ((off_axis_rad - half_inner) / span).clamp(0.0, 1.0);
            1.0 + (self.outer_gain - 1.0) * t
        }
    }
}

/// 3D listener pose, velocity, and global acoustic parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioListener {
    pub position: Vec3,
    pub velocity: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
    pub master_gain: f32,
    pub speed_of_sound: f32,
    pub doppler_factor: f32,
}

impl Default for AudioListener {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            forward: Vec3::new(0.0, 0.0, -1.0),
            up: Vec3::new(0.0, 1.0, 0.0),
            master_gain: 1.0,
            speed_of_sound: SPEED_OF_SOUND_MPS,
            doppler_factor: 1.0,
        }
    }
}

impl AudioListener {
    /// Returns orthonormal listener basis vectors (right, up, forward).
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let fwd = self.forward.normalize();
        let right = fwd.cross(self.up).normalize();
        let up = right.cross(fwd).normalize();
        (right, up, fwd)
    }
}

/// 3D audio source descriptor attached to an AudioScene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioSource3D {
    pub id: u32,
    pub position: Vec3,
    pub velocity: Vec3,
    pub direction: Vec3,
    pub gain: f32,
    pub reference_distance: f32,
    pub max_distance: f32,
    pub rolloff_factor: f32,
    pub cone: SoundCone,
    pub air_absorption_factor: f32,
    pub reverb_send: f32,
    pub doppler_enabled: bool,
    pub active: bool,
}

impl AudioSource3D {
    pub fn new(id: u32, position: Vec3) -> Self {
        Self {
            id,
            position,
            velocity: Vec3::ZERO,
            direction: Vec3::new(0.0, 0.0, -1.0),
            gain: 1.0,
            reference_distance: 1.0,
            max_distance: 100.0,
            rolloff_factor: 1.0,
            cone: SoundCone::omnidirectional(),
            air_absorption_factor: 1.0,
            reverb_send: 0.15,
            doppler_enabled: true,
            active: true,
        }
    }
}

/// Evaluated 3D acoustic parameters for one source relative to the current listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialSourceEval {
    pub distance: f32,
    pub azimuth_rad: f32,
    pub elevation_rad: f32,
    pub distance_gain: f32,
    pub cone_gain: f32,
    pub combined_gain: f32,
    pub doppler_pitch_ratio: f32,
    pub air_absorption_distance: f32,
    pub reverb_send_gain: f32,
}

/// Evaluates listener-relative geometry, rolloff, cone, Doppler pitch, and reverb send.
pub fn evaluate_source_3d(
    listener: &AudioListener,
    source: &AudioSource3D,
    distance_model: DistanceModel,
) -> SpatialSourceEval {
    let rel = source.position.sub(listener.position);
    let distance = rel.length();
    let (right, up, fwd) = listener.basis();

    let (azimuth_rad, elevation_rad) = if distance > 1e-6 {
        let dir = rel.scale(1.0 / distance);
        let lx = dir.dot(right);
        let ly = dir.dot(up);
        let lz = dir.dot(fwd);
        (lx.atan2(lz), ly.clamp(-1.0, 1.0).asin())
    } else {
        (0.0, 0.0)
    };

    let distance_gain = distance_model.attenuation(
        distance,
        source.reference_distance,
        source.max_distance,
        source.rolloff_factor,
    );

    let cone_gain = if distance > 1e-6 && source.direction.length() > 1e-6 {
        let src_to_listener = listener.position.sub(source.position).scale(1.0 / distance);
        let cos_angle = source.direction.normalize().dot(src_to_listener).clamp(-1.0, 1.0);
        source.cone.attenuation(cos_angle.acos())
    } else {
        1.0
    };

    let doppler_pitch_ratio = if source.doppler_enabled && listener.doppler_factor > 0.0 && distance > 1e-6 {
        let dir_ls = rel.scale(1.0 / distance);
        let c = listener.speed_of_sound.max(50.0);
        let max_v = c * 0.85;
        let v_l = (listener.velocity.dot(dir_ls) * listener.doppler_factor).clamp(-max_v, max_v);
        let v_s = (source.velocity.dot(dir_ls) * listener.doppler_factor).clamp(-max_v, max_v);
        ((c + v_l) / (c + v_s)).clamp(0.25, 4.0)
    } else {
        1.0
    };

    let combined_gain = (source.gain * distance_gain * cone_gain * listener.master_gain).clamp(0.0, 4.0);
    let air_absorption_distance = distance * source.air_absorption_factor.max(0.0);
    let reverb_send_gain = (combined_gain * source.reverb_send.clamp(0.0, 1.0)).clamp(0.0, 2.0);

    SpatialSourceEval {
        distance,
        azimuth_rad,
        elevation_rad,
        distance_gain,
        cone_gain,
        combined_gain,
        doppler_pitch_ratio,
        air_absorption_distance,
        reverb_send_gain,
    }
}

/// Abstract Windows Spatial Audio object rendering bridge (Windows Sonic / Dolby Atmos).
pub trait WindowsSpatialBackend: Send {
    fn caps(&self) -> SpatialAudioClientCapabilities;
    fn submit_objects(
        &mut self,
        objects: &[WindowsSpatialObjectDescriptor],
        frames: u32,
    ) -> Result<WindowsSpatialPassReport, AudioFallbackReason>;
}

/// Native Windows Spatial Audio bridge probing host ISpatialAudioClient capabilities.
#[derive(Clone, Debug)]
pub struct NativeWindowsSpatialBackend {
    caps: SpatialAudioClientCapabilities,
}

impl Default for NativeWindowsSpatialBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeWindowsSpatialBackend {
    pub fn new() -> Self {
        Self {
            caps: probe_windows_spatial_audio_caps(),
        }
    }
}

impl WindowsSpatialBackend for NativeWindowsSpatialBackend {
    fn caps(&self) -> SpatialAudioClientCapabilities {
        self.caps
    }

    fn submit_objects(
        &mut self,
        objects: &[WindowsSpatialObjectDescriptor],
        frames: u32,
    ) -> Result<WindowsSpatialPassReport, AudioFallbackReason> {
        if !self.caps.available || self.caps.max_dynamic_objects == 0 {
            return Err(AudioFallbackReason::SpatialBackendUnavailable);
        }
        let active = objects.iter().filter(|o| o.active).count() as u32;
        let (dynamic_objects_active, overflow_objects_folded) =
            clamp_dynamic_object_budget(active, self.caps.max_dynamic_objects);
        Ok(WindowsSpatialPassReport {
            dynamic_objects_active,
            overflow_objects_folded,
            frames_submitted: frames,
        })
    }
}

/// Deterministic mock Windows Spatial Audio backend for offline cross-platform tests.
#[derive(Clone, Debug)]
pub struct MockWindowsSpatialBackend {
    pub caps: SpatialAudioClientCapabilities,
    pub last_objects: Vec<WindowsSpatialObjectDescriptor>,
    pub pass_count: u64,
    pub disconnected: bool,
}

impl Default for MockWindowsSpatialBackend {
    fn default() -> Self {
        Self::windows_sonic()
    }
}

impl MockWindowsSpatialBackend {
    pub fn windows_sonic() -> Self {
        Self {
            caps: SpatialAudioClientCapabilities::windows_sonic_profile(),
            last_objects: Vec::new(),
            pass_count: 0,
            disconnected: false,
        }
    }

    pub fn dolby_atmos() -> Self {
        Self {
            caps: SpatialAudioClientCapabilities::dolby_atmos_profile(),
            last_objects: Vec::new(),
            pass_count: 0,
            disconnected: false,
        }
    }
}

impl WindowsSpatialBackend for MockWindowsSpatialBackend {
    fn caps(&self) -> SpatialAudioClientCapabilities {
        self.caps
    }

    fn submit_objects(
        &mut self,
        objects: &[WindowsSpatialObjectDescriptor],
        frames: u32,
    ) -> Result<WindowsSpatialPassReport, AudioFallbackReason> {
        if self.disconnected || !self.caps.available {
            return Err(AudioFallbackReason::SpatialBackendUnavailable);
        }
        let active = objects.iter().filter(|o| o.active).count() as u32;
        let (dynamic_objects_active, overflow_objects_folded) =
            clamp_dynamic_object_budget(active, self.caps.max_dynamic_objects);
        self.last_objects.clear();
        self.last_objects
            .extend(objects.iter().filter(|o| o.active).take(dynamic_objects_active as usize).copied());
        self.pass_count += 1;
        Ok(WindowsSpatialPassReport {
            dynamic_objects_active,
            overflow_objects_folded,
            frames_submitted: frames,
        })
    }
}

/// Active spatialization execution tier selected by AudioScene.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpatialBackendMode {
    BuiltinHrtfSimd,
    BuiltinHrtfGpu,
    OpenAlDynamic,
    WindowsSpatialAudio,
}

impl SpatialBackendMode {
    pub const fn to_accel_spatial_backend(self) -> AudioSpatialBackend {
        match self {
            Self::BuiltinHrtfSimd | Self::BuiltinHrtfGpu => AudioSpatialBackend::BuiltinHrtf,
            Self::OpenAlDynamic => AudioSpatialBackend::OpenAlDynamic,
            Self::WindowsSpatialAudio => AudioSpatialBackend::WindowsSpatialAudio,
        }
    }
}

/// Per-block diagnostics returned by AudioScene::render_block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialRenderReport {
    pub backend_used: SpatialBackendMode,
    pub sources_rendered: usize,
    pub frames_rendered: usize,
    pub elapsed_us: u32,
    pub fallback_triggered: Option<AudioFallbackReason>,
    pub windows_pass: Option<WindowsSpatialPassReport>,
}

/// Continuous zero-allocation DSP state owned per 3D source inside AudioScene.
#[derive(Clone, Debug)]
struct SourceDspState {
    history: Vec<f32>,
    delayed_l: Vec<f32>,
    delayed_r: Vec<f32>,
    hrir_l_rev: [f32; HRTF_TAP_COUNT],
    hrir_r_rev: [f32; HRTF_TAP_COUNT],
    biquad_z1: f32,
    biquad_z2: f32,
    doppler_prev_sample: f32,
    doppler_phase: f32,
}

impl SourceDspState {
    fn new(max_block_frames: usize) -> Self {
        let len = max_block_frames + HISTORY_EXTRA;
        Self {
            history: vec![0.0; len],
            delayed_l: vec![0.0; max_block_frames + HRTF_TAP_COUNT],
            delayed_r: vec![0.0; max_block_frames + HRTF_TAP_COUNT],
            hrir_l_rev: [0.0; HRTF_TAP_COUNT],
            hrir_r_rev: [0.0; HRTF_TAP_COUNT],
            biquad_z1: 0.0,
            biquad_z2: 0.0,
            doppler_prev_sample: 0.0,
            doppler_phase: 0.0,
        }
    }

    fn ensure_capacity(&mut self, block_frames: usize) {
        let hist_len = block_frames + HISTORY_EXTRA;
        if self.history.len() < hist_len {
            self.history.resize(hist_len, 0.0);
        }
        let del_len = block_frames + HRTF_TAP_COUNT;
        if self.delayed_l.len() < del_len {
            self.delayed_l.resize(del_len, 0.0);
            self.delayed_r.resize(del_len, 0.0);
        }
    }
}

/// Unified 3D spatial audio scene supporting up to 256+ moving sources with Doppler shift,
/// distance rolloff, directional cones, SA03 air absorption, and seamless backend switching.
pub struct AudioScene {
    sample_rate: u32,
    max_block_frames: usize,
    distance_model: DistanceModel,
    listener: AudioListener,
    sources: Vec<AudioSource3D>,
    source_states: Vec<SourceDspState>,
    hrtf: Arc<HrtfDataset>,
    requested_backend: SpatialBackendMode,
    active_backend: SpatialBackendMode,
    openal_bridge: Option<Box<dyn OpenAlBridgeBackend>>,
    windows_bridge: Option<Box<dyn WindowsSpatialBackend>>,
    controller: Option<AudioAccelController>,
    telemetry: Arc<AudioAccelTelemetry>,
    scratch_evals: Vec<SpatialSourceEval>,
    scratch_hrtf_samples: Vec<HrtfSample>,
    scratch_win_objects: Vec<WindowsSpatialObjectDescriptor>,
    scratch_left: Vec<f32>,
    scratch_right: Vec<f32>,
    scratch_reverb_l: Vec<f32>,
    scratch_reverb_r: Vec<f32>,
}

impl AudioScene {
    /// Creates a new 3D AudioScene preallocated for max_block_frames with embedded KEMAR HRTF.
    pub fn new(sample_rate: u32, max_block_frames: usize) -> Self {
        let sr = sample_rate.clamp(8_000, 192_000);
        let max_frames = max_block_frames.max(64);
        Self {
            sample_rate: sr,
            max_block_frames: max_frames,
            distance_model: DistanceModel::InverseClamped,
            listener: AudioListener::default(),
            sources: Vec::new(),
            source_states: Vec::new(),
            hrtf: HrtfDataset::embedded_kemar(sr),
            requested_backend: SpatialBackendMode::BuiltinHrtfSimd,
            active_backend: SpatialBackendMode::BuiltinHrtfSimd,
            openal_bridge: None,
            windows_bridge: None,
            controller: None,
            telemetry: Arc::new(AudioAccelTelemetry::new()),
            scratch_evals: Vec::new(),
            scratch_hrtf_samples: Vec::new(),
            scratch_win_objects: Vec::new(),
            scratch_left: vec![0.0; max_frames],
            scratch_right: vec![0.0; max_frames],
            scratch_reverb_l: vec![0.0; max_frames],
            scratch_reverb_r: vec![0.0; max_frames],
        }
    }

    pub fn with_controller(mut self, controller: AudioAccelController) -> Self {
        self.telemetry = controller.telemetry();
        self.controller = Some(controller);
        self
    }

    pub fn with_hrtf_dataset(mut self, dataset: Arc<HrtfDataset>) -> Self {
        self.hrtf = dataset;
        self
    }

    pub fn attach_openal_bridge(&mut self, bridge: Box<dyn OpenAlBridgeBackend>) {
        self.openal_bridge = Some(bridge);
    }

    pub fn attach_windows_spatial_bridge(&mut self, bridge: Box<dyn WindowsSpatialBackend>) {
        self.windows_bridge = Some(bridge);
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub const fn distance_model(&self) -> DistanceModel {
        self.distance_model
    }

    pub fn set_distance_model(&mut self, model: DistanceModel) {
        self.distance_model = model;
    }

    pub const fn listener(&self) -> &AudioListener {
        &self.listener
    }

    pub fn set_listener(&mut self, listener: AudioListener) {
        self.listener = listener;
    }

    pub const fn active_backend(&self) -> SpatialBackendMode {
        self.active_backend
    }

    pub const fn requested_backend(&self) -> SpatialBackendMode {
        self.requested_backend
    }

    pub fn telemetry(&self) -> Arc<AudioAccelTelemetry> {
        Arc::clone(&self.telemetry)
    }

    /// Switches the active spatial backend seamlessly while preserving all sources and DSP state.
    pub fn switch_backend(&mut self, mode: SpatialBackendMode) -> SpatialBackendMode {
        self.requested_backend = mode;
        self.active_backend = self.resolve_effective_backend(mode, false);
        self.active_backend
    }

    /// Adds a 3D source and returns its index in the scene.
    pub fn add_source(&mut self, source: AudioSource3D) -> usize {
        self.sources.push(source);
        self.source_states
            .push(SourceDspState::new(self.max_block_frames));
        self.scratch_evals.reserve(1);
        self.scratch_hrtf_samples.reserve(1);
        self.scratch_win_objects.reserve(1);
        self.sources.len() - 1
    }

    pub fn sources(&self) -> &[AudioSource3D] {
        &self.sources
    }

    pub fn source_mut(&mut self, index: usize) -> Option<&mut AudioSource3D> {
        self.sources.get_mut(index)
    }

    pub fn remove_source(&mut self, id: u32) -> bool {
        if let Some(pos) = self.sources.iter().position(|s| s.id == id) {
            self.sources.remove(pos);
            self.source_states.remove(pos);
            if let Some(bridge) = self.openal_bridge.as_mut() {
                let _ = bridge.remove_source(id);
            }
            true
        } else {
            false
        }
    }

    /// Renders one audio block of all active 3D sources into stereo interleaved output
    /// (and optional stereo reverb send bus) using CPU SIMD HRTF, OpenAL, or Windows Spatial.
    pub fn render_block(
        &mut self,
        source_inputs: &[&[f32]],
        out_stereo_interleaved: &mut [f32],
        out_reverb_send_stereo: Option<&mut [f32]>,
    ) -> SpatialRenderReport {
        self.render_block_internal::<crate::gpu_dsp::MockGpuAudioBackend>(
            source_inputs,
            out_stereo_interleaved,
            out_reverb_send_stereo,
            None,
        )
    }

    /// Renders one audio block using SA06 GpuAudioEngine when BuiltinHrtfGpu is active,
    /// falling back seamlessly to SA02/SA03 CPU SIMD if GPU is disabled or misses budget.
    pub fn render_block_with_gpu<G: GpuAudioBackend>(
        &mut self,
        source_inputs: &[&[f32]],
        out_stereo_interleaved: &mut [f32],
        out_reverb_send_stereo: Option<&mut [f32]>,
        gpu_engine: &mut GpuAudioEngine<G>,
    ) -> SpatialRenderReport {
        self.render_block_internal(
            source_inputs,
            out_stereo_interleaved,
            out_reverb_send_stereo,
            Some(gpu_engine),
        )
    }

    fn resolve_effective_backend(
        &self,
        requested: SpatialBackendMode,
        has_gpu_engine: bool,
    ) -> SpatialBackendMode {
        let master_on = sound_acceleration();
        let spatial_hw_on = master_on && spatial_hardware_acceleration();
        let gpu_on = master_on && gpu_audio_acceleration();

        match requested {
            SpatialBackendMode::OpenAlDynamic => {
                if spatial_hw_on && self.openal_bridge.is_some() {
                    SpatialBackendMode::OpenAlDynamic
                } else {
                    SpatialBackendMode::BuiltinHrtfSimd
                }
            }
            SpatialBackendMode::WindowsSpatialAudio => {
                if spatial_hw_on && self.windows_bridge.is_some() {
                    SpatialBackendMode::WindowsSpatialAudio
                } else {
                    SpatialBackendMode::BuiltinHrtfSimd
                }
            }
            SpatialBackendMode::BuiltinHrtfGpu => {
                if gpu_on && has_gpu_engine {
                    SpatialBackendMode::BuiltinHrtfGpu
                } else {
                    SpatialBackendMode::BuiltinHrtfSimd
                }
            }
            SpatialBackendMode::BuiltinHrtfSimd => SpatialBackendMode::BuiltinHrtfSimd,
        }
    }

    fn render_block_internal<G: GpuAudioBackend>(
        &mut self,
        source_inputs: &[&[f32]],
        out_stereo_interleaved: &mut [f32],
        out_reverb_send_stereo: Option<&mut [f32]>,
        gpu_engine: Option<&mut GpuAudioEngine<G>>,
    ) -> SpatialRenderReport {
        let start = Instant::now();
        let frames = out_stereo_interleaved.len() / 2;
        if frames == 0 {
            return SpatialRenderReport {
                backend_used: self.active_backend,
                sources_rendered: 0,
                frames_rendered: 0,
                elapsed_us: 0,
                fallback_triggered: None,
                windows_pass: None,
            };
        }

        if frames > self.scratch_left.len() {
            self.scratch_left.resize(frames, 0.0);
            self.scratch_right.resize(frames, 0.0);
            self.scratch_reverb_l.resize(frames, 0.0);
            self.scratch_reverb_r.resize(frames, 0.0);
        }
        self.scratch_left[..frames].fill(0.0);
        self.scratch_right[..frames].fill(0.0);
        self.scratch_reverb_l[..frames].fill(0.0);
        self.scratch_reverb_r[..frames].fill(0.0);

        let mut effective = self.resolve_effective_backend(
            self.requested_backend,
            gpu_engine.is_some(),
        );
        let mut fallback_triggered = None;
        let mut windows_pass = None;

        let count = self.sources.len().min(source_inputs.len());
        self.scratch_evals.clear();
        self.scratch_hrtf_samples.clear();
        self.scratch_win_objects.clear();

        // 1. Evaluate 3D geometry, Doppler, air absorption, and pre-fill source histories.
        for idx in 0..count {
            let src = self.sources[idx];
            let eval = evaluate_source_3d(&self.listener, &src, self.distance_model);
            self.scratch_evals.push(eval);
            let sample = self.hrtf.sample_direction(eval.azimuth_rad, eval.elevation_rad);
            self.scratch_hrtf_samples.push(sample);

            if !src.active {
                continue;
            }

            let state = &mut self.source_states[idx];
            state.ensure_capacity(frames);

            // Shift previous HISTORY_EXTRA tail to the start of the source history buffer.
            let prev_start = frames;
            state.history.copy_within(prev_start..prev_start + HISTORY_EXTRA, 0);

            // Apply Doppler fractional resampling + SA03 air-absorption biquad in one pass.
            let input = source_inputs[idx];
            let biquad = BiquadCoefficients::design(
                BiquadFilterType::AirAbsorption {
                    distance_meters: eval.air_absorption_distance,
                },
                self.sample_rate as f32,
            );
            let ratio = eval.doppler_pitch_ratio;
            let in_len = input.len();
            let mut z1 = state.biquad_z1;
            let mut z2 = state.biquad_z2;
            let mut phase = state.doppler_phase;
            let prev_s = state.doppler_prev_sample;

            for n in 0..frames {
                let raw = if in_len == 0 {
                    0.0
                } else if (ratio - 1.0).abs() < 1e-4 {
                    input[n.min(in_len - 1)]
                } else {
                    let pos = phase;
                    let i0 = pos.floor() as isize;
                    let frac = pos - pos.floor();
                    let s0 = if i0 < 0 {
                        prev_s
                    } else {
                        input[(i0 as usize).min(in_len - 1)]
                    };
                    let s1 = input[((i0 + 1).max(0) as usize).min(in_len - 1)];
                    phase += ratio;
                    s0 + (s1 - s0) * frac
                };

                // Direct-Form II Transposed biquad step for air absorption.
                let y = raw * biquad.b0 + z1;
                z1 = raw * biquad.b1 - y * biquad.a1 + z2;
                z2 = raw * biquad.b2 - y * biquad.a2;
                state.history[HISTORY_EXTRA + n] = y;

                // Accumulate into stereo reverb send bus when requested.
                if eval.reverb_send_gain > 0.0 {
                    let rev = y * eval.reverb_send_gain;
                    self.scratch_reverb_l[n] += rev;
                    self.scratch_reverb_r[n] += rev;
                }
            }

            state.biquad_z1 = if z1.abs() < 1e-30 { 0.0 } else { z1 };
            state.biquad_z2 = if z2.abs() < 1e-30 { 0.0 } else { z2 };
            if in_len > 0 {
                state.doppler_prev_sample = input[in_len - 1];
            }
            // Keep fractional sub-sample phase bounded cleanly across block boundaries.
            state.doppler_phase = phase - phase.floor();

            // Reverse HRIR taps once per block so SIMD dot_product_64 runs on contiguous slices.
            for k in 0..HRTF_TAP_COUNT {
                state.hrir_l_rev[HRTF_TAP_COUNT - 1 - k] = sample.hrir_left[k];
                state.hrir_r_rev[HRTF_TAP_COUNT - 1 - k] = sample.hrir_right[k];
            }
        }

        // 2. Sync external spatial bridges when selected (falling back cleanly on disconnect).
        if effective == SpatialBackendMode::OpenAlDynamic {
            let sync_ok = self.sync_openal_scene(count);
            if !sync_ok {
                effective = SpatialBackendMode::BuiltinHrtfSimd;
                fallback_triggered = Some(AudioFallbackReason::SpatialBackendUnavailable);
                self.record_fallback(AudioFallbackReason::SpatialBackendUnavailable);
            }
        } else if effective == SpatialBackendMode::WindowsSpatialAudio {
            for idx in 0..count {
                let src = self.sources[idx];
                let eval = self.scratch_evals[idx];
                let rel = src.position.sub(self.listener.position);
                self.scratch_win_objects.push(WindowsSpatialObjectDescriptor {
                    id: src.id,
                    position: rel.to_array(),
                    volume: eval.combined_gain.clamp(0.0, 1.0),
                    object_type: AUDIO_OBJECT_TYPE_DYNAMIC,
                    active: src.active,
                });
            }
            if let Some(bridge) = self.windows_bridge.as_mut() {
                match bridge.submit_objects(&self.scratch_win_objects, frames as u32) {
                    Ok(report) => windows_pass = Some(report),
                    Err(reason) => {
                        effective = SpatialBackendMode::BuiltinHrtfSimd;
                        fallback_triggered = Some(reason);
                        self.record_fallback(reason);
                    }
                }
            }
        }

        // 3. Render binaural stereo output via Vulkan Compute GPU or CPU SIMD 64-tap HRTF.
        let mut active_rendered = 0usize;
        let mut wrote_interleaved_directly = false;
        if effective == SpatialBackendMode::BuiltinHrtfGpu
            && let Some(engine) = gpu_engine
        {
            let pad_start = HISTORY_EXTRA - (HRTF_TAP_COUNT - 1);
            let mut gpu_inputs = Vec::with_capacity(count);
            for idx in 0..count {
                let src = self.sources[idx];
                let eval = self.scratch_evals[idx];
                let sample = &self.scratch_hrtf_samples[idx];
                if src.active {
                    active_rendered += 1;
                }
                gpu_inputs.push(GpuHrtfSourceInput {
                    history: &self.source_states[idx].history[pad_start..HISTORY_EXTRA + frames],
                    hrir_left: &sample.hrir_left,
                    hrir_right: &sample.hrir_right,
                    gain: eval.combined_gain,
                    itd_delay_l: sample.itd_delay_l,
                    itd_delay_r: sample.itd_delay_r,
                    enabled: src.active,
                });
            }
            match engine.hrtf_convolve_batch(
                &gpu_inputs,
                frames,
                &mut out_stereo_interleaved[..frames * 2],
            ) {
                Ok(gpu_report) => {
                    wrote_interleaved_directly = true;
                    if gpu_report.fallback_triggered.is_some() {
                        fallback_triggered = gpu_report.fallback_triggered;
                        effective = SpatialBackendMode::BuiltinHrtfSimd;
                    }
                }
                Err(_) => {
                    fallback_triggered = Some(AudioFallbackReason::VulkanComputeUnavailable);
                    effective = SpatialBackendMode::BuiltinHrtfSimd;
                    active_rendered = 0;
                }
            }
        }

        if !wrote_interleaved_directly {
            let dsp = SimdDsp::active();
            for idx in 0..count {
                let src = self.sources[idx];
                if !src.active {
                    continue;
                }
                active_rendered += 1;
                let eval = self.scratch_evals[idx];
                let sample = &self.scratch_hrtf_samples[idx];
                let state = &mut self.source_states[idx];

                // Pre-shift history by fractional ITD once per block (64x fewer interpolations).
                build_itd_delayed_slice(
                    &state.history,
                    HISTORY_EXTRA,
                    frames,
                    sample.itd_delay_l,
                    &mut state.delayed_l[..frames + HRTF_TAP_COUNT],
                );
                build_itd_delayed_slice(
                    &state.history,
                    HISTORY_EXTRA,
                    frames,
                    sample.itd_delay_r,
                    &mut state.delayed_r[..frames + HRTF_TAP_COUNT],
                );

                let gain = eval.combined_gain;
                for n in 0..frames {
                    if let (Some(l_arr), Some(r_arr)) = (
                        state.delayed_l[n + 1..].first_chunk::<HRTF_TAP_COUNT>(),
                        state.delayed_r[n + 1..].first_chunk::<HRTF_TAP_COUNT>(),
                    ) {
                        let acc_l = (dsp.dot_product_64)(l_arr, &state.hrir_l_rev);
                        let acc_r = (dsp.dot_product_64)(r_arr, &state.hrir_r_rev);
                        self.scratch_left[n] += acc_l * gain;
                        self.scratch_right[n] += acc_r * gain;
                    }
                }
            }
            (dsp.interleave_stereo)(
                &self.scratch_left[..frames],
                &self.scratch_right[..frames],
                &mut out_stereo_interleaved[..frames * 2],
            );
        }

        // 4. Interleave optional reverb send bus via SA02 SIMD kernel.
        if let Some(rev_out) = out_reverb_send_stereo {
            let dsp = SimdDsp::active();
            let rev_frames = frames.min(rev_out.len() / 2);
            (dsp.interleave_stereo)(
                &self.scratch_reverb_l[..rev_frames],
                &self.scratch_reverb_r[..rev_frames],
                &mut rev_out[..rev_frames * 2],
            );
        }

        self.active_backend = effective;
        let elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.telemetry.record_block(frames as u32, elapsed_us);

        SpatialRenderReport {
            backend_used: effective,
            sources_rendered: active_rendered,
            frames_rendered: frames,
            elapsed_us,
            fallback_triggered,
            windows_pass,
        }
    }

    fn sync_openal_scene(&mut self, count: usize) -> bool {
        let Some(bridge) = self.openal_bridge.as_mut() else {
            return false;
        };
        let listener_state = OpenAlListenerState {
            position: self.listener.position.to_array(),
            velocity: self.listener.velocity.to_array(),
            forward: self.listener.forward.to_array(),
            up: self.listener.up.to_array(),
            master_gain: self.listener.master_gain,
            doppler_factor: self.listener.doppler_factor,
            speed_of_sound: self.listener.speed_of_sound,
            distance_model: self.distance_model.to_openal_token(),
        };
        if bridge.sync_listener(&listener_state).is_err() {
            return false;
        }
        for idx in 0..count {
            let src = self.sources[idx];
            if !src.active {
                continue;
            }
            let st = OpenAlSourceState {
                source_id: src.id,
                position: src.position.to_array(),
                velocity: src.velocity.to_array(),
                direction: src.direction.to_array(),
                gain: src.gain,
                reference_distance: src.reference_distance,
                max_distance: src.max_distance,
                rolloff_factor: src.rolloff_factor,
                cone_inner_deg: src.cone.inner_angle_rad.to_degrees(),
                cone_outer_deg: src.cone.outer_angle_rad.to_degrees(),
                cone_outer_gain: src.cone.outer_gain,
                air_absorption_factor: src.air_absorption_factor,
                reverb_send: src.reverb_send,
            };
            if bridge.sync_source(&st).is_err() {
                return false;
            }
        }
        true
    }

    fn record_fallback(&self, reason: AudioFallbackReason) {
        if let Some(ctrl) = &self.controller {
            let _ = ctrl.record_runtime_fallback(reason);
        } else {
            self.telemetry.record_fallback();
        }
    }
}

/// Pre-interpolates a fractional ITD-delayed mono slice so 64-tap SIMD dot products run
/// contiguously with zero inner-loop delay arithmetic.
fn build_itd_delayed_slice(
    history: &[f32],
    history_offset: usize,
    frames: usize,
    itd_delay: f32,
    out: &mut [f32],
) {
    let clamped = itd_delay.clamp(0.0, MAX_SPATIAL_ITD_FRAMES as f32 - 2.0);
    let d_int = clamped.floor() as usize;
    let frac = clamped - clamped.floor();
    let inv_frac = 1.0 - frac;
    let start_idx = history_offset - HRTF_TAP_COUNT - d_int;
    let len = frames + HRTF_TAP_COUNT;
    if frac < 1e-5 {
        out[..len].copy_from_slice(&history[start_idx..start_idx + len]);
    } else {
        for i in 0..len {
            let idx = start_idx + i;
            let s0 = history[idx];
            let s1 = history[idx.saturating_sub(1)];
            out[i] = s0 * inv_frac + s1 * frac;
        }
    }
}
