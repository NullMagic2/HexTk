//! Module: hextk_audio.examples.spatial_gpu_mixer
//! Purpose: Interactive HexTk demo rendering 256 orbiting 3D sound sources plus live
//! stereo partitioned FFT convolution reverb with one-click acceleration tier switching
//! (Scalar, CPU SIMD, Vulkan Compute, Hardware Offload) and a live GpuCanvas latency graph.
//! Created: 2026-12-26
//! Architecture: Drives AudioScene + UniformPartitionedConvolver + GpuAudioEngine on a
//! dedicated realtime audio thread while a GPU canvas thread plots live DSP latency bars.
//! Runs deterministically headless without requiring an X11 or Wayland display server.

#![deny(unsafe_code)]

use hex_toolkit::context::MainContext;
use hex_toolkit::prelude::*;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{Button, Label, Window};
use hextk_audio::{
    AudioAccelCapabilities, AudioAccelController, AudioAccelPolicy, AudioScene, AudioSource3D,
    GpuAudioEngine, MockGpuAudioBackend, SpatialBackendMode, UniformPartitionedConvolver, Vec3,
    reset_sound_acceleration, set_sound_acceleration_policy, toggle_sound_acceleration,
};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SOURCE_COUNT: usize = 256;
const SAMPLE_RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 256;
const REVERB_PARTITION: usize = 256;
const GRAPH_WIDTH: u32 = 64;
const GRAPH_HEIGHT: u32 = 32;
const TARGET_UI_FRAMES: usize = 8;
const AUDIO_TICK_MS: u64 = 5;
const RUN_TIMEOUT: Duration = Duration::from_secs(6);

fn build_hall_impulse_response(sample_rate: u32, len: usize) -> (Vec<f32>, Vec<f32>) {
    let mut left = vec![0.0f32; len];
    let mut right = vec![0.0f32; len];
    for i in 0..len {
        let t = i as f32 / sample_rate as f32;
        let env = (-4.5 * t).exp() * 0.06;
        left[i] = env * (i as f32 * 0.073).sin() + if i == 0 { 0.4 } else { 0.0 };
        right[i] = env * (i as f32 * 0.089 + 0.6).cos() + if i == 4 { 0.35 } else { 0.0 };
    }
    (left, right)
}

fn render_latency_graph(history_us: &[u32; 64], peak_us: u32) -> CanvasFrame {
    let w = GRAPH_WIDTH as usize;
    let h = GRAPH_HEIGHT as usize;
    let mut pixels = vec![RgbaPixel::new(14, 18, 28, 255); w * h];
    let scale = peak_us.max(1_000) as f32;
    for x in 0..w {
        let val = history_us[x] as f32;
        let bar_h = ((val / scale) * (h as f32 - 2.0)).round().clamp(1.0, h as f32) as usize;
        let color = if val < 1_000.0 {
            RgbaPixel::new(52, 211, 153, 255)
        } else if val < 2_500.0 {
            RgbaPixel::new(56, 189, 248, 255)
        } else {
            RgbaPixel::new(251, 191, 36, 255)
        };
        for y in (h - bar_h)..h {
            pixels[y * w + x] = color;
        }
    }
    CanvasFrame::from_rgba(GRAPH_WIDTH, GRAPH_HEIGHT, pixels)
}

fn main() {
    reset_sound_acceleration();

    let context = MainContext::new();
    let window = Window::new();
    let status_label = Label::new("Tier: Auto | 256 3D Sources");
    let canvas = GpuCanvas::new();

    // One-click acceleration tier buttons wired to HexTk's transparent global toggles.
    let btn_scalar = Button::new_with_label("Scalar");
    let btn_simd = Button::new_with_label("CPU SIMD");
    let btn_gpu = Button::new_with_label("Vulkan Compute");
    let btn_offload = Button::new_with_label("HW Offload");
    let btn_toggle = Button::new_with_label("Toggle Accel");

    let active_mode = Observable::new(SpatialBackendMode::BuiltinHrtfGpu);
    let latency_us = Observable::new(0u32);

    let active_for_scalar = active_mode.clone();
    let _ = btn_scalar.connect_clicked(move |_| {
        set_sound_acceleration_policy(AudioAccelPolicy::ScalarReference);
        active_for_scalar.set(SpatialBackendMode::BuiltinHrtfSimd);
    });
    let active_for_simd = active_mode.clone();
    let _ = btn_simd.connect_clicked(move |_| {
        set_sound_acceleration_policy(AudioAccelPolicy::CpuSimdOnly);
        active_for_simd.set(SpatialBackendMode::BuiltinHrtfSimd);
    });
    let active_for_gpu = active_mode.clone();
    let _ = btn_gpu.connect_clicked(move |_| {
        set_sound_acceleration_policy(AudioAccelPolicy::PreferGpuCompute);
        active_for_gpu.set(SpatialBackendMode::BuiltinHrtfGpu);
    });
    let active_for_offload = active_mode.clone();
    let _ = btn_offload.connect_clicked(move |_| {
        set_sound_acceleration_policy(AudioAccelPolicy::PreferHardwareOffload);
        active_for_offload.set(SpatialBackendMode::BuiltinHrtfSimd);
    });
    let _ = btn_toggle.connect_clicked(move |_| {
        let _ = toggle_sound_acceleration();
    });

    let caps = AudioAccelCapabilities::probe_fast();
    let controller = AudioAccelController::with_capabilities(caps, AudioAccelPolicy::PreferGpuCompute);

    let status_binding = latency_us.bind(&context, &status_label, |label, us| {
        let _ = label.set_text(&format!("256 3D Sources + Reverb | Block: {us} us"));
    });

    let ui_frames = Rc::new(Cell::new(0usize));
    let ui_frames_ref = ui_frames.clone();
    canvas.on_frame(&context, move |canvas_ref, frame| {
        let (width, height) = frame.dimensions();
        debug_assert_eq!((width, height), (GRAPH_WIDTH, GRAPH_HEIGHT));
        ui_frames_ref.set(ui_frames_ref.get() + 1);
        canvas_ref.notify_presented();
    });
    let _ = context.iteration();

    let producer = canvas.producer();
    producer.set_refresh_rate_hz(120);

    let audio_ctrl = controller.clone();
    let audio_handle = thread!(
        "spatial-audio-rt",
        realtime,
        scope: &window,
        use active_mode,
        use latency_us,
        move ctrl = audio_ctrl => |ctx| {
            let mut scene = AudioScene::new(SAMPLE_RATE, BLOCK_FRAMES).with_controller(ctrl);
            let mut source_bufs = Vec::with_capacity(SOURCE_COUNT);
            for i in 0..SOURCE_COUNT {
                let angle = (i as f32 / SOURCE_COUNT as f32) * TAU;
                let mut src = AudioSource3D::new(
                    (i + 1) as u32,
                    Vec3::new(angle.sin() * 8.0, ((i % 5) as f32 - 2.0) * 0.5, -angle.cos() * 8.0),
                );
                src.gain = 0.04;
                src.reverb_send = 0.2;
                scene.add_source(src);
                let freq = 180.0 + (i as f32) * 4.5;
                let buf: Vec<f32> = (0..BLOCK_FRAMES)
                    .map(|n| (TAU * freq * n as f32 / SAMPLE_RATE as f32).sin())
                    .collect();
                source_bufs.push(buf);
            }
            let input_refs: Vec<&[f32]> = source_bufs.iter().map(Vec::as_slice).collect();
            let (ir_l, ir_r) = build_hall_impulse_response(SAMPLE_RATE, 2_048);
            let mut convolver = UniformPartitionedConvolver::new(
                &ir_l,
                &ir_r,
                REVERB_PARTITION,
                SAMPLE_RATE,
            )
            .expect("reverb convolver");
            let mut gpu = GpuAudioEngine::with_policy(
                MockGpuAudioBackend::new().expect("vulkan backend"),
                SAMPLE_RATE,
                BLOCK_FRAMES,
                AudioAccelPolicy::PreferGpuCompute,
            );

            let mut stereo = vec![0.0f32; BLOCK_FRAMES * 2];
            let mut reverb_in = vec![0.0f32; BLOCK_FRAMES * 2];
            let mut rev_in_l = vec![0.0f32; BLOCK_FRAMES];
            let mut rev_in_r = vec![0.0f32; BLOCK_FRAMES];
            let mut rev_out_l = vec![0.0f32; BLOCK_FRAMES];
            let mut rev_out_r = vec![0.0f32; BLOCK_FRAMES];
            let mut orbit_angle = 0.0f32;

            while ctx.every(AUDIO_TICK_MS.ms()) {
                orbit_angle += 0.04;
                for i in 0..SOURCE_COUNT {
                    let a = (i as f32 / SOURCE_COUNT as f32) * TAU + orbit_angle;
                    if let Some(src) = scene.source_mut(i) {
                        src.position = Vec3::new(a.sin() * 8.0, src.position.y, -a.cos() * 8.0);
                    }
                }
                let mode = active_mode.get();
                scene.switch_backend(mode);
                let rep = scene.render_block_with_gpu(
                    &input_refs,
                    &mut stereo,
                    Some(&mut reverb_in),
                    &mut gpu,
                );
                for n in 0..BLOCK_FRAMES {
                    rev_in_l[n] = reverb_in[n * 2];
                    rev_in_r[n] = reverb_in[n * 2 + 1];
                }
                let _ = gpu.process_fft_convolve_block(
                    &mut convolver,
                    &rev_in_l,
                    &rev_in_r,
                    &mut rev_out_l,
                    &mut rev_out_r,
                );
                latency_us.set(rep.elapsed_us);
            }
        }
    );

    let gpu_handle = thread!(
        "latency-graph-gpu",
        scope: &window,
        use latency_us,
        move surface = producer => |ctx| {
            let mut history = [0u32; 64];
            let mut cursor = 0usize;
            while ctx.every_frame(&surface) {
                let sample = latency_us.get();
                history[cursor % 64] = sample;
                cursor += 1;
                let peak = history.iter().copied().max().unwrap_or(1_000);
                surface.present(render_latency_graph(&history, peak));
            }
        }
    );

    let started = Instant::now();
    let mut switched = false;
    while (ui_frames.get() < TARGET_UI_FRAMES || controller.telemetry().snapshot().blocks_processed < 2)
        && started.elapsed() < RUN_TIMEOUT
    {
        if !switched && controller.telemetry().snapshot().blocks_processed >= 1 {
            // Exercise one-click live tier switch mid-stream.
            let _ = btn_simd.clicked();
            switched = true;
        }
        let _ = context.iteration();
        std::thread::sleep(Duration::from_millis(2));
    }

    let stats = controller.telemetry().snapshot();
    println!(
        "spatial_gpu_mixer: sources={} ui_frames={} dsp_blocks={} p50_us={} p99_us={} status={}",
        SOURCE_COUNT,
        ui_frames.get(),
        stats.blocks_processed,
        stats.dsp_p50_us,
        stats.dsp_p99_us,
        status_label.text(),
    );

    status_binding.unbind();
    window.widget().destroy();
    canvas.widget().destroy();

    let stop_started = Instant::now();
    while (audio_handle.is_running() || gpu_handle.is_running())
        && stop_started.elapsed() < RUN_TIMEOUT
    {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(ui_frames.get() >= TARGET_UI_FRAMES);
    assert!(!audio_handle.is_running());
    assert!(!gpu_handle.is_running());
}
