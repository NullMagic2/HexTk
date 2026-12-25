//! Module: hex_toolkit.examples.audio_gpu_visualizer
//! Purpose: Demonstrate realtime audio and custom GPU threads feeding a GpuCanvas widget.
//! Created: 2026-12-25
//! Architecture: Pairs a realtime audio producer updating Observable<f32> with a display-paced
//! custom GPU thread driving FrameProducer via ThreadContext::every_frame. Runs deterministically
//! headless without requiring a live X11 or Wayland display and exits cleanly on window destroy.

#![deny(unsafe_code)]

use hex_toolkit::context::MainContext;
use hex_toolkit::prelude::*;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{Label, Window};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const CANVAS_WIDTH: u32 = 32;
const CANVAS_HEIGHT: u32 = 16;
const TARGET_REFRESH_HZ: u32 = 120;
const AUDIO_TICK_MS: u64 = 5;
const TARGET_FRAMES: usize = 8;
const PUMP_SLEEP_MS: u64 = 2;
const SHUTDOWN_POLL_MS: u64 = 1;
const RUN_TIMEOUT: Duration = Duration::from_secs(3);
const INITIAL_VOLUME: f32 = 0.75;
const GAIN_SCALE: f32 = 0.8;
const PHASE_STEP: f32 = 0.35;
const CHANNEL_MAX: f32 = 255.0;
const GREEN_SCALE: f32 = 180.0;
const BLUE_CHANNEL: u8 = 220;
const ALPHA_OPAQUE: u8 = 255;

fn main() {
    let context = MainContext::new();
    let window = Window::new();
    let meter_label = Label::new("Peak: 0.00");
    let canvas = GpuCanvas::new();

    let volume = Observable::new(INITIAL_VOLUME);
    let peak = Observable::new(0.0_f32);
    let meter_binding = peak.bind(&context, &meter_label, |label, level| {
        let _ = label.set_text(&format!("Peak: {level:.2}"));
    });

    let ui_frames = Rc::new(Cell::new(0usize));
    let ui_frames_ref = ui_frames.clone();
    canvas.on_frame(&context, move |canvas_ref, frame| {
        let (width, height) = frame.dimensions();
        debug_assert_eq!((width, height), (CANVAS_WIDTH, CANVAS_HEIGHT));
        ui_frames_ref.set(ui_frames_ref.get() + 1);
        canvas_ref.notify_presented();
    });
    let _ = context.iteration();

    let producer = canvas.producer();
    producer.set_refresh_rate_hz(TARGET_REFRESH_HZ);

    let audio_handle = thread!(
        "audio-dsp",
        realtime,
        scope: &window,
        use volume,
        use peak => |ctx| {
            let mut phase: f32 = 0.0;
            while ctx.every(AUDIO_TICK_MS.ms()) {
                phase += PHASE_STEP;
                let level = (phase.sin().abs() * volume.get() * GAIN_SCALE).clamp(0.0, 1.0);
                peak.set(level);
            }
        }
    );

    let gpu_handle = thread!(
        "gpu-visualizer",
        scope: &window,
        use peak,
        move surface = producer => |ctx| {
            let pixel_count = (CANVAS_WIDTH * CANVAS_HEIGHT) as usize;
            while ctx.every_frame(&surface) {
                let level = peak.get();
                let red = (level * CHANNEL_MAX).round() as u8;
                let green = ((1.0 - level) * GREEN_SCALE).round() as u8;
                let pixels = vec![RgbaPixel::new(red, green, BLUE_CHANNEL, ALPHA_OPAQUE); pixel_count];
                surface.present(CanvasFrame::from_rgba(CANVAS_WIDTH, CANVAS_HEIGHT, pixels));
            }
        }
    );

    let started = Instant::now();
    while ui_frames.get() < TARGET_FRAMES && started.elapsed() < RUN_TIMEOUT {
        let _ = context.iteration();
        std::thread::sleep(Duration::from_millis(PUMP_SLEEP_MS));
    }

    println!(
        "audio_gpu_visualizer: frames={} generation={} meter={}",
        ui_frames.get(),
        canvas.frame_generation(),
        meter_label.text(),
    );

    meter_binding.unbind();
    window.widget().destroy();
    canvas.widget().destroy();

    let stop_started = Instant::now();
    while (audio_handle.is_running() || gpu_handle.is_running())
        && stop_started.elapsed() < RUN_TIMEOUT
    {
        std::thread::sleep(Duration::from_millis(SHUTDOWN_POLL_MS));
    }
    assert!(ui_frames.get() >= TARGET_FRAMES);
    assert!(!audio_handle.is_running());
    assert!(!gpu_handle.is_running());
}
