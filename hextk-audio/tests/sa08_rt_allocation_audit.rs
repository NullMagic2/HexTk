//! SA08 real-time allocation audit: proves 0 heap allocations on audio hot paths
//! (SIMD DSP kernels, PcmMixer, PcmResampler, BiquadBank, AudioScene 3D HRTF, and telemetry)
//! using a dedicated process-wide counting global allocator.

#![allow(unsafe_code)]

use hex_toolkit::audio::{SoundMode, Volume};
use hextk_audio::{
    AudioAccelTelemetry, AudioScene, AudioSource3D, BiquadBank, BiquadFilterType, PcmMixInput,
    PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingPlan, PcmResampleConfig,
    PcmResampleOutput, PcmResampler, PcmRoutingMatrix, SimdDsp, Vec3,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct CountingAllocator;

static TRACKING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Acquire) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Acquire) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn assert_zero_allocs(label: &str, f: impl FnOnce()) {
    ALLOC_CALLS.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    TRACKING_ENABLED.store(true, Ordering::SeqCst);
    f();
    TRACKING_ENABLED.store(false, Ordering::SeqCst);
    let calls = ALLOC_CALLS.load(Ordering::SeqCst);
    let bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    assert_eq!(
        calls, 0,
        "{label} performed {calls} heap allocations ({bytes} bytes) on real-time path"
    );
}

#[test]
fn sa08_realtime_audio_hot_paths_perform_zero_heap_allocations() {
    let frames = 256usize;
    let mono_a: Vec<f32> = (0..frames)
        .map(|i| (TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5)
        .collect();
    let mono_b: Vec<f32> = (0..frames)
        .map(|i| (TAU * 660.0 * i as f32 / 48_000.0).cos() * 0.5)
        .collect();
    let mut dst_mono = vec![0.0f32; frames];
    let mut dst_stereo = vec![0.0f32; frames * 2];
    let mut dst_l = vec![0.0f32; frames];
    let mut dst_r = vec![0.0f32; frames];
    let mut dst_i16 = vec![0i16; frames];
    let taps_a = [0.015625f32; 64];
    let taps_b = [0.5f32; 64];

    // 1. All SA02 / SA03 SIMD kernels must execute with 0 allocations.
    let dsp = SimdDsp::active();
    assert_zero_allocs("SimdDsp hot kernels", || {
        (dsp.mix_add_scaled)(&mut dst_mono, &mono_a, 0.5);
        (dsp.scale_in_place)(&mut dst_mono, 0.9);
        (dsp.ramp_linear_in_place)(&mut dst_mono, 0.25, 0.75);
        (dsp.clamp_and_flush_denormals)(&mut dst_mono, -1.0, 1.0);
        (dsp.interleave_stereo)(&mono_a, &mono_b, &mut dst_stereo);
        (dsp.deinterleave_stereo)(&dst_stereo, &mut dst_l, &mut dst_r);
        (dsp.encode_f32_to_i16)(&mono_a, &mut dst_i16);
        (dsp.decode_i16_to_f32)(&dst_i16, &mut dst_mono);
        let _dot = (dsp.dot_product_64)(&taps_a, &taps_b);
    });

    // 2. PcmMixer steady-state mix must perform 0 allocations.
    let stereo = SoundMode::Stereo.channels();
    let identity = PcmRoutingMatrix::new(stereo, stereo, &[1.0, 0.0, 0.0, 1.0]).expect("identity");
    let sources = [
        PcmMixSourcePlan {
            routing: identity.clone(),
            gain: Volume::new(0.5).expect("vol"),
        },
        PcmMixSourcePlan {
            routing: identity,
            gain: Volume::new(0.5).expect("vol"),
        },
    ];
    let mix_plan = PcmMixingPlan::new(
        stereo,
        &sources,
        Volume::new(0.9).expect("master"),
        PcmMixOutputPolicy::ClampNormalized,
    )
    .expect("mixing plan");
    let mut mixer = PcmMixer::new(mix_plan, frames).expect("mixer");
    let stereo_a: Vec<f32> = (0..frames * 2).map(|i| (i as f32 * 0.01).sin() * 0.3).collect();
    let stereo_b: Vec<f32> = (0..frames * 2).map(|i| (i as f32 * 0.02).cos() * 0.3).collect();
    let mut mix_out = vec![0.0f32; frames * 2];

    assert_zero_allocs("PcmMixer steady-state", || {
        let inputs = [
            PcmMixInput {
                channels: stereo,
                samples: &stereo_a,
            },
            PcmMixInput {
                channels: stereo,
                samples: &stereo_b,
            },
        ];
        mixer
            .process_into(&inputs, frames, &mut mix_out)
            .expect("mix process");
    });

    // 3. PcmResampler steady-state 44.1 kHz -> 48 kHz block must perform 0 allocations.
    let res_cfg = PcmResampleConfig {
        source_rate: 44_100,
        destination_rate: 48_000,
        output: PcmResampleOutput::ClampNormalized,
    };
    let mut resampler = PcmResampler::new(res_cfg, stereo).expect("resampler");
    let mut res_out = vec![0.0f32; frames * 4];
    // Warm up once before auditing steady state.
    let _ = resampler.process(&stereo_a, &mut res_out).expect("warmup");
    assert_zero_allocs("PcmResampler steady-state", || {
        let _ = resampler.process(&stereo_a, &mut res_out).expect("resample");
    });

    // 4. BiquadBank 8-channel processing must perform 0 allocations.
    let mut bq_buf = vec![0.25f32; frames * 8];
    let mut biquad = BiquadBank::new(8);
    biquad.set_all_filter(
        BiquadFilterType::LowPass {
            cutoff_hz: 4_000.0,
            q: 0.707,
        },
        48_000.0,
    );
    assert_zero_allocs("BiquadBank 8-ch", || {
        biquad.process_interleaved_in_place(&mut bq_buf);
    });

    // 5. AudioScene 3D HRTF (32 moving sources + Doppler + air absorption + reverb bus) = 0 allocs.
    let mut scene = AudioScene::new(48_000, frames);
    for i in 0..32u32 {
        let mut src = AudioSource3D::new(i + 1, Vec3::new((i as f32) - 16.0, 0.5, -4.0));
        src.velocity = Vec3::new(1.5, 0.0, -0.5);
        scene.add_source(src);
    }
    let refs: Vec<&[f32]> = vec![mono_a.as_slice(); 32];
    let mut spatial_out = vec![0.0f32; frames * 2];
    let mut reverb_out = vec![0.0f32; frames * 2];
    // Warmup pass.
    let _ = scene.render_block(&refs, &mut spatial_out, Some(&mut reverb_out));
    assert_zero_allocs("AudioScene 3D HRTF render_block", || {
        let _ = scene.render_block(&refs, &mut spatial_out, Some(&mut reverb_out));
    });

    // 6. Lock-free AudioAccelTelemetry updates must perform 0 allocations.
    let telemetry = AudioAccelTelemetry::new();
    assert_zero_allocs("AudioAccelTelemetry RT updates", || {
        for _ in 0..128 {
            telemetry.record_block(frames as u32, 120);
        }
        telemetry.record_xrun();
        telemetry.record_fallback();
        telemetry.record_gpu_deadline_miss();
    });
}
