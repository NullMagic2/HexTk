//! Module: hex_toolkit.tests.render_thread
//! Purpose: Verify MT03 Send GpuDrawList, dedicated Render Thread mailbox, fencing, and GpuCanvas.
//! Created: 2026-12-25
//! Architecture: Exercises RenderWorker<E> stall isolation, damage coalescing, teardown fencing,
//! and end-to-end Audio + Custom GPU threads feeding GpuCanvas via FrameProducer.

use hex_toolkit::context::MainContext;
use hex_toolkit::dmabuf::{DmabufCapabilities, DmabufFrame};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::gpu::{
    CanvasFrame, GpuBackendKind, GpuCanvas, GpuDeviceInfo, GpuDrawList, GpuDrawOp, GpuError,
    RenderExecutor, RenderSurfaceMeta, RenderWorker,
};
use hex_toolkit::prelude::*;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct MockSurface {
    dropped: Arc<AtomicBool>,
}

impl Drop for MockSurface {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

struct MockSpec {
    dropped: Arc<AtomicBool>,
}

struct RecordedPass {
    clip: PixelRect,
    present: bool,
    damage: Vec<PixelRect>,
    cuts: Vec<PixelRect>,
}

struct MockExecutor {
    stall: Duration,
    fail_next: Arc<AtomicBool>,
    rendered_frames: Arc<AtomicUsize>,
    last_damage: Arc<Mutex<Vec<PixelRect>>>,
    recorded: Arc<Mutex<Vec<RecordedPass>>>,
    render_thread_id: Arc<Mutex<Option<std::thread::ThreadId>>>,
}

impl MockExecutor {
    fn new(stall: Duration, fail_next: Arc<AtomicBool>) -> (Self, Arc<AtomicUsize>, Arc<Mutex<Vec<PixelRect>>>, Arc<Mutex<Vec<RecordedPass>>>, Arc<Mutex<Option<std::thread::ThreadId>>>) {
        let rendered_frames = Arc::new(AtomicUsize::new(0));
        let last_damage = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let render_thread_id = Arc::new(Mutex::new(None));
        (
            Self {
                stall,
                fail_next,
                rendered_frames: rendered_frames.clone(),
                last_damage: last_damage.clone(),
                recorded: recorded.clone(),
                render_thread_id: render_thread_id.clone(),
            },
            rendered_frames,
            last_damage,
            recorded,
            render_thread_id,
        )
    }
}

impl RenderExecutor for MockExecutor {
    type Spec = MockSpec;
    type Surface = MockSurface;

    fn create_surface(
        &mut self,
        spec: Self::Spec,
    ) -> Result<(Self::Surface, RenderSurfaceMeta), GpuError> {
        *self.render_thread_id.lock().unwrap() = Some(std::thread::current().id());
        Ok((
            MockSurface {
                dropped: spec.dropped,
            },
            RenderSurfaceMeta {
                backend: GpuBackendKind::Vulkan,
                device_info: GpuDeviceInfo {
                    backend: GpuBackendKind::Vulkan,
                    name: String::from("Mock GPU"),
                    hardware: true,
                },
                supports_draw_list: true,
                dmabuf_capabilities: DmabufCapabilities::cpu(),
            },
        ))
    }

    fn render_draw_list(
        &mut self,
        _surface: &mut Self::Surface,
        list: &GpuDrawList,
        present: bool,
        cuts: Option<&[PixelRect]>,
        damage: &[PixelRect],
    ) -> Result<(), GpuError> {
        if !self.stall.is_zero() {
            std::thread::sleep(self.stall);
        }
        *self.last_damage.lock().unwrap() = damage.to_vec();
        self.recorded.lock().unwrap().push(RecordedPass {
            clip: list.clip,
            present,
            damage: damage.to_vec(),
            cuts: cuts.unwrap_or_default().to_vec(),
        });
        self.rendered_frames.fetch_add(1, Ordering::AcqRel);
        if self.fail_next.swap(false, Ordering::AcqRel) {
            return Err(GpuError(String::from("simulated device lost")));
        }
        Ok(())
    }

    fn present_rgba(
        &mut self,
        _surface: &mut Self::Surface,
        _pixels: &[RgbaPixel],
        _width: u32,
        _height: u32,
        _alpha: bool,
        _dirty: Option<PixelRect>,
    ) -> Result<(), GpuError> {
        self.rendered_frames.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn try_import_dmabuf(
        &mut self,
        _surface: &mut Self::Surface,
        _frame: &DmabufFrame,
    ) -> Result<(), GpuError> {
        Ok(())
    }
}

fn pump_until(context: &MainContext, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = context.iteration();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    done()
}

#[test]
fn gpu_draw_list_is_send_and_sync_with_glyph_quads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<GpuDrawList>();
    assert_send_sync::<GpuDrawOp>();

    let clip = PixelRect::new(0, 0, 120, 40).expect("clip");
    let mut list = GpuDrawList::new(120, 40, clip);
    list.push(GpuDrawOp::GlyphQuad {
        key: 7,
        rect: PixelRect::new(4, 4, 8, 12).expect("glyph rect"),
        clip,
        color: RgbaPixel::new(255, 255, 255, 255),
        mask_w: 8,
        mask_h: 12,
        coverage: Arc::from(vec![200u8; 96]),
    });

    let count = std::thread::spawn(move || list.ops.len())
        .join()
        .expect("send draw list across thread");
    assert_eq!(count, 1);
}

#[test]
fn render_thread_isolates_100ms_gpu_stall_and_coalesces_damage() {
    let (executor, rendered, _last_damage, _recorded, render_tid) =
        MockExecutor::new(Duration::from_millis(60), Arc::new(AtomicBool::new(false)));
    let worker = RenderWorker::spawn("test-gpu-render", executor).expect("spawn render worker");

    let dropped = Arc::new(AtomicBool::new(false));
    let surface = worker
        .create_surface(MockSpec {
            dropped: dropped.clone(),
        })
        .expect("create surface");

    assert_ne!(
        render_tid.lock().unwrap().expect("render tid"),
        std::thread::current().id(),
        "GPU surface must live on dedicated render thread"
    );

    // Submit 15 frames rapidly while the render thread is stalled for 60 ms/frame.
    let submit_start = Instant::now();
    let mut last_serial = 0;
    for i in 0..15u32 {
        let clip = PixelRect::new(i64::from(i * 10), 0, 10, 20).expect("clip");
        let mut list = GpuDrawList::new(400, 300, clip);
        list.clear_clip = false;
        list.push(GpuDrawOp::FillRect {
            rect: clip,
            color: RgbaPixel::new(10, 20, 30, 255),
        });
        last_serial = surface.submit_draw_list(list, true, None, vec![clip]);
    }
    let submit_elapsed = submit_start.elapsed();

    // Non-blocking UI submission must complete far faster than a single 60 ms GPU frame.
    assert!(
        submit_elapsed < Duration::from_millis(25),
        "UI submission blocked for {submit_elapsed:?}"
    );

    worker.flush();
    assert!(
        surface.coalesced_count() >= 10,
        "expected intermediate frames to coalesce, got {}",
        surface.coalesced_count()
    );
    assert!(
        rendered.load(Ordering::Acquire) <= 4,
        "render thread should not execute all 15 superseded frames"
    );
    let feedback = surface.last_feedback().expect("presentation feedback");
    assert_eq!(feedback.serial, last_serial);
    assert!(feedback.error.is_none());

    // Dropping surface must synchronously retire it on the render thread before returning.
    assert!(!dropped.load(Ordering::Acquire));
    drop(surface);
    assert!(
        dropped.load(Ordering::Acquire),
        "surface teardown must synchronously fence render thread Drop"
    );
    worker.shutdown();
}

#[test]
fn render_thread_propagates_async_errors_back_to_handle() {
    let (executor, _, _, _, _) =
        MockExecutor::new(Duration::ZERO, Arc::new(AtomicBool::new(true)));
    let worker = RenderWorker::spawn("test-gpu-error", executor).expect("spawn");

    let surface = worker
        .create_surface(MockSpec {
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .expect("surface");

    let bounds = PixelRect::new(0, 0, 100, 100).expect("bounds");
    surface.submit_draw_list(GpuDrawList::new(100, 100, bounds), true, None, vec![bounds]);
    worker.flush();

    #[cfg(feature = "render-diagnostics")]
    assert_eq!(surface.presentation_count(), 0);
    let err = surface.take_error().expect("expected device lost error");
    assert!(err.contains("device lost"));
    assert!(surface.take_error().is_none());
    drop(surface);
    worker.shutdown();
}

#[test]
fn audio_and_custom_gpu_threads_drive_gpu_canvas_and_stop_on_window_close() {
    let context = MainContext::new();
    let window = Window::new();
    let volume = Observable::new(0.8_f64);
    let peak = Observable::new(0.0_f64);
    let canvas = GpuCanvas::new();
    let ui_frames = Rc::new(Cell::new(0usize));
    let ui_frames_ref = ui_frames.clone();

    canvas.on_frame(&context, move |c, frame| {
        assert_eq!(frame.dimensions(), (16, 16));
        ui_frames_ref.set(ui_frames_ref.get() + 1);
        c.notify_presented();
    });
    let _ = context.iteration();

    let producer = canvas.producer();
    producer.set_refresh_rate_hz(120);

    // 1. Dedicated realtime audio thread
    let audio_handle = hex_toolkit::thread!(
        "audio",
        realtime,
        scope: &window,
        use volume,
        use peak => |ctx| {
            while ctx.every(5.ms()) {
                peak.set(volume.get() * 0.5);
            }
        }
    );

    // 2. Dedicated custom GPU thread paced by every_frame(&surface)
    let gpu_handle = hex_toolkit::thread!(
        "gpu",
        scope: &window,
        use peak,
        move surface = producer => |ctx| {
            while ctx.every_frame(&surface) {
                let level = (peak.get() * 255.0).round() as u8;
                let pixels = vec![RgbaPixel::new(level, 100, 200, 255); 16 * 16];
                surface.present(CanvasFrame::from_rgba(16, 16, pixels));
            }
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        ui_frames.get() >= 3 && canvas.frame_generation() >= 3
    }));

    // Closing the window must stop both audio and custom GPU threads cleanly and quickly.
    let t0 = Instant::now();
    window.widget().destroy();
    canvas.widget().destroy();
    while (audio_handle.is_running() || gpu_handle.is_running())
        && t0.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!audio_handle.is_running());
    assert!(!gpu_handle.is_running());
    assert!(t0.elapsed() < Duration::from_millis(500));
}

#[test]
fn disjoint_clear_clip_passes_are_never_dropped_when_coalesced() {
    let (executor, _, _, recorded, _) =
        MockExecutor::new(Duration::from_millis(30), Arc::new(AtomicBool::new(false)));
    let worker = RenderWorker::spawn("test-gpu-disjoint", executor).expect("spawn");
    let surface = worker
        .create_surface(MockSpec {
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .expect("surface");

    let stall_rect = PixelRect::new(0, 62, 1024, 706).unwrap();
    let bar_shrink = PixelRect::new(24, 11, 986, 43).unwrap();
    let pause_btn = PixelRect::new(831, 15, 99, 35).unwrap();
    let power_btn = PixelRect::new(942, 15, 73, 35).unwrap();

    // First submission occupies the stalled render thread; the next three arrive in the mailbox
    // with clear_clip = true and must NOT overwrite bar_shrink.
    surface.submit_draw_list(GpuDrawList::new(1024, 768, stall_rect), true, None, vec![stall_rect]);
    std::thread::sleep(Duration::from_millis(5));
    surface.submit_draw_list(GpuDrawList::new(1024, 768, bar_shrink), true, None, vec![bar_shrink]);
    surface.submit_draw_list(GpuDrawList::new(1024, 768, pause_btn), true, None, vec![pause_btn]);
    surface.submit_draw_list(GpuDrawList::new(1024, 768, power_btn), true, None, vec![power_btn]);
    worker.flush();

    let passes = recorded.lock().unwrap();
    let clips: Vec<PixelRect> = passes.iter().map(|p| p.clip).collect();
    assert_eq!(
        clips,
        vec![stall_rect, bar_shrink, pause_btn, power_btn],
        "disjoint/smaller clear_clip passes must preserve earlier bar_shrink pass in FIFO order"
    );
    assert!(passes.last().unwrap().present);
    drop(passes);
    drop(surface);
    worker.shutdown();
}

#[test]
fn multi_rect_upload_pattern_executes_all_earlier_and_final_passes() {
    let (executor, _, _, recorded, _) =
        MockExecutor::new(Duration::from_millis(25), Arc::new(AtomicBool::new(false)));
    let worker = RenderWorker::spawn("test-gpu-multirect", executor).expect("spawn");
    let surface = worker
        .create_surface(MockSpec {
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .expect("surface");

    // Mirrors GdkWindow::upload_frame splitting a multi-rect clip into earlier(present=false) + last(present=true).
    let warmup = PixelRect::new(0, 0, 1024, 768).unwrap();
    let r1 = PixelRect::new(0, 0, 1024, 54).unwrap();
    let r2 = PixelRect::new(0, 738, 1024, 30).unwrap();
    let r3 = PixelRect::new(250, 200, 32, 16).unwrap();
    let cuts = hex_toolkit::gdk_window::rounded_corner_cuts(1024, 768, [20.; 4]);

    surface.submit_draw_list(GpuDrawList::new(1024, 768, warmup), true, Some(cuts.clone()), vec![warmup]);
    std::thread::sleep(Duration::from_millis(5));
    surface.submit_draw_list(GpuDrawList::new(1024, 768, r1), false, Some(cuts.clone()), vec![r1]);
    surface.submit_draw_list(GpuDrawList::new(1024, 768, r2), false, Some(cuts.clone()), vec![r2]);
    surface.submit_draw_list(GpuDrawList::new(1024, 768, r3), true, Some(cuts.clone()), vec![r3]);
    worker.flush();

    let passes = recorded.lock().unwrap();
    assert_eq!(passes.len(), 4, "all 3 multi-rect passes after warmup must execute");
    assert_eq!(passes[1].clip, r1);
    assert!(!passes[1].present);
    assert_eq!(passes[2].clip, r2);
    assert!(!passes[2].present);
    assert_eq!(passes[3].clip, r3);
    assert!(passes[3].present);
    assert!(passes[1..].iter().all(|pass| pass.cuts == cuts), "offscreen passes must retain the window mask");
    assert!(!passes[3].damage.contains(&warmup), "the window mask must not expand damage");
    #[cfg(feature = "render-diagnostics")]
    assert_eq!(surface.presentation_count(), 2, "warmup and final pass");
    assert!(
        passes[3].damage.iter().any(|d| d.intersection(r1) == Some(r1))
            && passes[3].damage.iter().any(|d| d.intersection(r3) == Some(r3)),
        "final present damage must include all coalesced multi-rect passes: {:?}",
        passes[3].damage
    );
    drop(passes);
    drop(surface);
    worker.shutdown();
}

#[test]
fn same_rect_video_stream_coalesces_while_preserving_disjoint_ui_bar() {
    let (executor, _, _, recorded, _) =
        MockExecutor::new(Duration::from_millis(35), Arc::new(AtomicBool::new(false)));
    let worker = RenderWorker::spawn("test-gpu-stream-coalesce", executor).expect("spawn");
    let surface = worker
        .create_surface(MockSpec {
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .expect("surface");

    let top_bar = PixelRect::new(24, 11, 986, 43).unwrap();
    let vm_rect = PixelRect::new(0, 62, 1024, 706).unwrap();

    // Occupy the render thread with one frame, then queue a top_bar shrink + 10 VM video frames.
    surface.submit_draw_list(GpuDrawList::new(1024, 768, vm_rect), true, None, vec![vm_rect]);
    std::thread::sleep(Duration::from_millis(5));
    surface.submit_draw_list(GpuDrawList::new(1024, 768, top_bar), true, None, vec![top_bar]);
    for _ in 0..10 {
        surface.submit_draw_list(GpuDrawList::new(1024, 768, vm_rect), true, None, vec![vm_rect]);
    }
    worker.flush();

    let passes = recorded.lock().unwrap();
    let clips: Vec<PixelRect> = passes.iter().map(|p| p.clip).collect();
    assert_eq!(
        clips,
        vec![vm_rect, top_bar, vm_rect],
        "top_bar must survive while repeated identical vm_rect passes coalesce into one"
    );
    assert_eq!(surface.coalesced_count(), 9);
    drop(passes);
    drop(surface);
    worker.shutdown();
}
