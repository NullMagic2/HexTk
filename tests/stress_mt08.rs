//! Module: hex_toolkit.tests.stress_mt08
//! Purpose: Verify MT08 stall diagnostics and multithreading stress invariants across subsystems.
//! Created: 2026-12-25
//! Architecture: Exercises dev-mode UI stall detection on MainLoop and Signal callbacks, 16-island
//! concurrent create/destroy races with active threads/observables/canvases/broadcasts, and
//! simultaneous 120 Hz compositor rendering, parallel LayoutSnapshot solves, and 50k UiStream rows.

#![deny(unsafe_code)]

use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::data_models::{DEFAULT_STREAM_MAX_BATCH_SIZE, UiStream};
use hex_toolkit::dmabuf::{DmabufCapabilities, DmabufFrame};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::gpu::scene::{GpuDrawList, GpuDrawOp};
use hex_toolkit::gpu::{GpuPreference, gpu_preference, reset_gpu_preference, set_gpu_preference};
use hex_toolkit::motion::{EasingCurve, MotionSettings, current_motion_settings, set_motion_settings};
use hex_toolkit::prelude::*;
use hex_toolkit::signal::Signal;
use hex_toolkit::stall_detector::{
    StallReport, set_stall_observer, set_stall_warn_threshold_ms, stall_warn_threshold_ms,
};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::theme::{Theme, current_theme, set_theme};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::{
    AnimationId, CanvasStreamBinding, CompositorAnimation, CompositorCurve, GpuBackendKind,
    GpuDeviceInfo, GpuError, KineticScroll2D, Label, LayerId, LayerTransform, LayoutRect,
    LayoutSnapshot, LayoutSnapshotBuilder, RenderExecutor, RenderSurfaceMeta, RenderWorker,
    SceneDiff, SceneLayer, TransitionSpec, Window, WindowGroup, layout_props_with_expand,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const STALL_THRESHOLD_MS: u64 = 15;
const SLOW_CALLBACK_MS: u64 = 30;
const DISABLED_CALLBACK_MS: u64 = 25;

const STRESS_ISLAND_COUNT: usize = 16;
const STRESS_SURFACE_BASE: u64 = 0xA000;
const ISLAND_CANVAS_SIZE: u32 = 8;
const ISLAND_REFRESH_HZ: u32 = 120;
const ISLAND_WORKER_TICK_MS: u64 = 4;
const HAMMER_ITERATIONS: u64 = 40;
const STRESS_WAIT_TIMEOUT: Duration = Duration::from_secs(6);
const POLL_INTERVAL_MS: u64 = 5;

const COMPOSITOR_REFRESH_HZ: u32 = 120;
const COMPOSITOR_VIEWPORT_W: u32 = 640;
const COMPOSITOR_VIEWPORT_H: u32 = 480;
const COMPOSITOR_ANIM_MS: u64 = 140;
const STREAM_VIDEO_SIZE: u32 = 16;
const STREAM_VIDEO_FRAMES: u8 = 12;
const LAYOUT_WORKER_THREADS: usize = 4;
const LAYOUT_PASSES_PER_THREAD: usize = 6;
const LAYOUT_ITEM_COUNT: i32 = 128;
const STREAM_STRESS_ROWS: usize = 50_000;
const STREAM_CHUNK_SIZE: usize = 1_000;
const MIN_COMPOSITOR_FRAMES: usize = 5;

struct StallDetectorGuard {
    _lock: MutexGuard<'static, ()>,
    previous_threshold: Option<u64>,
}

impl StallDetectorGuard {
    fn acquire() -> Self {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let lock = LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous_threshold = stall_warn_threshold_ms();
        Self {
            _lock: lock,
            previous_threshold,
        }
    }
}

impl Drop for StallDetectorGuard {
    fn drop(&mut self) {
        set_stall_observer(None);
        set_stall_warn_threshold_ms(self.previous_threshold);
    }
}

struct GlobalStressSettingsGuard {
    theme: Theme,
    gpu: GpuPreference,
    motion: MotionSettings,
}

impl GlobalStressSettingsGuard {
    fn capture() -> Self {
        Self {
            theme: current_theme(),
            gpu: gpu_preference(),
            motion: current_motion_settings(),
        }
    }
}

impl Drop for GlobalStressSettingsGuard {
    fn drop(&mut self) {
        set_theme(self.theme.clone());
        set_gpu_preference(self.gpu);
        reset_gpu_preference();
        set_motion_settings(self.motion);
    }
}

struct ActiveWorkerGuard {
    counter: Arc<AtomicUsize>,
}

impl ActiveWorkerGuard {
    fn enter(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self { counter }
    }
}

impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

struct CountingExecutor {
    rendered_frames: Arc<AtomicUsize>,
}

impl RenderExecutor for CountingExecutor {
    type Spec = ();
    type Surface = ();

    fn create_surface(
        &mut self,
        _spec: Self::Spec,
    ) -> Result<(Self::Surface, RenderSurfaceMeta), GpuError> {
        Ok((
            (),
            RenderSurfaceMeta {
                backend: GpuBackendKind::Vulkan,
                device_info: GpuDeviceInfo {
                    backend: GpuBackendKind::Vulkan,
                    name: String::from("Stress Mock GPU"),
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
        _list: &GpuDrawList,
        _present: bool,
        _cuts: Option<&[PixelRect]>,
        _damage: &[PixelRect],
    ) -> Result<(), GpuError> {
        self.rendered_frames.fetch_add(1, Ordering::AcqRel);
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

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
    }
    predicate()
}

fn build_stress_layout_snapshot() -> LayoutSnapshot {
    let mut builder = LayoutSnapshotBuilder::new();
    let root = builder.add_flow_box(4, 6, 8, false);
    builder.set_padding(root, [8, 8, 8, 8]);
    let mut cards = Vec::with_capacity(LAYOUT_ITEM_COUNT as usize);
    for idx in 0..LAYOUT_ITEM_COUNT {
        let card = builder.add_box(WidgetLayoutAxis::Vertical, 4, false);
        builder.set_props(
            card,
            layout_props_with_expand(WidgetAlignment::Fill, WidgetAlignment::Start, true, false),
        );
        let title = builder.add_leaf([60 + (idx % 20), 16], [120 + (idx % 30), 20]);
        let body = builder.add_leaf([50, 12], [110, 14]);
        builder.set_children(card, vec![title, body]);
        cards.push(card);
    }
    builder.set_children(root, cards);
    builder.build(root)
}

#[test]
fn stall_detector_flags_slow_main_loop_and_signal_callbacks() {
    let _guard = StallDetectorGuard::acquire();
    let test_tid = thread::current().id();
    let reports: Arc<Mutex<Vec<StallReport>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = reports.clone();

    set_stall_warn_threshold_ms(Some(STALL_THRESHOLD_MS));
    assert_eq!(stall_warn_threshold_ms(), Some(STALL_THRESHOLD_MS));
    set_stall_observer(Some(Arc::new(move |report| {
        if thread::current().id() == test_tid {
            sink.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(report.clone());
        }
    })));

    let context = MainContext::new();
    let main_loop = MainLoop::new(context);

    // 1. Slow MainLoop callback (30 ms) must emit a stall report.
    let slow_ran = Arc::new(AtomicBool::new(false));
    let slow_ran_flag = slow_ran.clone();
    main_loop
        .idle_add(move || {
            thread::sleep(Duration::from_millis(SLOW_CALLBACK_MS));
            slow_ran_flag.store(true, Ordering::Release);
            false
        })
        .expect("schedule slow idle callback");
    let _ = main_loop.main_iteration_do(false).expect("iterate slow main loop");
    assert!(slow_ran.load(Ordering::Acquire));

    // 2. Slow Signal::emit callback (30 ms) must emit a stall report.
    let signal: Signal<u32> = Signal::new();
    let signal_hits = Arc::new(AtomicUsize::new(0));
    let signal_hits_slow = signal_hits.clone();
    let slow_handler = signal.connect(move |_value| {
        thread::sleep(Duration::from_millis(SLOW_CALLBACK_MS));
        signal_hits_slow.fetch_add(1, Ordering::AcqRel);
    });
    signal.emit(&1);
    signal.disconnect(slow_handler);
    assert_eq!(signal_hits.load(Ordering::Acquire), 1);

    {
        let recorded = reports.lock().unwrap_or_else(PoisonError::into_inner);
        let loop_report = recorded
            .iter()
            .find(|r| r.scope == "MainLoop::dispatch_source")
            .expect("expected MainLoop stall report");
        assert!(loop_report.elapsed_ms >= STALL_THRESHOLD_MS);
        assert_eq!(loop_report.threshold_ms, STALL_THRESHOLD_MS);

        let signal_report = recorded
            .iter()
            .find(|r| r.scope == "Signal::emit")
            .expect("expected Signal::emit stall report");
        assert!(signal_report.elapsed_ms >= STALL_THRESHOLD_MS);
        assert_eq!(signal_report.threshold_ms, STALL_THRESHOLD_MS);
    }

    // 3. Fast (< 5 ms) callbacks in MainLoop and Signal::emit must produce zero new reports.
    let count_before_fast = reports.lock().unwrap_or_else(PoisonError::into_inner).len();
    let fast_counter = Arc::new(AtomicUsize::new(0));
    let fast_loop = fast_counter.clone();
    main_loop
        .idle_add(move || {
            fast_loop.fetch_add(1, Ordering::AcqRel);
            false
        })
        .expect("schedule fast idle callback");
    let _ = main_loop.main_iteration_do(false).expect("iterate fast main loop");

    let fast_sig = fast_counter.clone();
    let fast_handler = signal.connect(move |_| {
        fast_sig.fetch_add(1, Ordering::AcqRel);
    });
    signal.emit(&2);
    signal.disconnect(fast_handler);
    assert_eq!(fast_counter.load(Ordering::Acquire), 2);
    assert_eq!(
        reports.lock().unwrap_or_else(PoisonError::into_inner).len(),
        count_before_fast,
        "fast callbacks must not trigger stall reports",
    );

    // 4. Disabling threshold suppresses reports completely.
    set_stall_warn_threshold_ms(None);
    assert_eq!(stall_warn_threshold_ms(), None);
    let disabled_handler = signal.connect(move |_| {
        thread::sleep(Duration::from_millis(DISABLED_CALLBACK_MS));
    });
    signal.emit(&3);
    signal.disconnect(disabled_handler);
    assert_eq!(
        reports.lock().unwrap_or_else(PoisonError::into_inner).len(),
        count_before_fast,
        "disabled stall detector must emit zero reports",
    );
}

#[test]
fn rapid_window_and_island_create_destroy_race_stress() {
    let _settings = GlobalStressSettingsGuard::capture();
    let shared_counter = Observable::new(0_u64);
    let active_workers = Arc::new(AtomicUsize::new(0));
    let routed_events = Arc::new(AtomicUsize::new(0));
    let frames_presented = Arc::new(AtomicUsize::new(0));

    // Spawn 16 independent UI Islands concurrently across Window and WindowGroup entry points.
    let handles: Vec<(IslandHandle, IslandSurfaceKey)> = thread::scope(|scope| {
        let mut joiners = Vec::with_capacity(STRESS_ISLAND_COUNT);
        for index in 0..STRESS_ISLAND_COUNT {
            let counter = shared_counter.clone();
            let workers = active_workers.clone();
            let events = routed_events.clone();
            let frames = frames_presented.clone();
            joiners.push(scope.spawn(move || {
                let surface_key = IslandSurfaceKey::Custom(STRESS_SURFACE_BASE + index as u64);
                let name = format!("stress-island-{index}");
                let handle = if index % 2 == 0 {
                    Window::spawn_on_own_thread(name, move |window, session| {
                        let label = Label::new("ready");
                        let canvas = GpuCanvas::new();
                        let _ = window.add_child(&OwnedWidget::new(label.clone()));

                        let binding = counter.bind(session.context(), &label, |lbl, val| {
                            let _ = lbl.set_text(&format!("v-{val}"));
                        });

                        let worker_count = workers.clone();
                        let w1 = thread!(
                            "stress-tick",
                            scope: window,
                            use worker_count => |ctx| {
                                let _active = ActiveWorkerGuard::enter(worker_count);
                                while ctx.every(ISLAND_WORKER_TICK_MS.ms()) {}
                            }
                        );
                        w1.detach();

                        let producer = canvas.producer();
                        producer.set_refresh_rate_hz(ISLAND_REFRESH_HZ);
                        let gpu_workers = workers.clone();
                        let gpu_frames = frames.clone();
                        let w2 = thread!(
                            "stress-gpu",
                            scope: window,
                            use gpu_workers,
                            use gpu_frames,
                            move surface = producer => |ctx| {
                                let _active = ActiveWorkerGuard::enter(gpu_workers);
                                let count = (ISLAND_CANVAS_SIZE * ISLAND_CANVAS_SIZE) as usize;
                                while ctx.every_frame(&surface) {
                                    let pixels = vec![RgbaPixel::new(64, 128, 220, 255); count];
                                    if surface.present(CanvasFrame::from_rgba(
                                        ISLAND_CANVAS_SIZE,
                                        ISLAND_CANVAS_SIZE,
                                        pixels,
                                    )) {
                                        gpu_frames.fetch_add(1, Ordering::AcqRel);
                                    }
                                }
                            }
                        );
                        w2.detach();

                        let weak_win = window.downgrade();
                        let route_events = events.clone();
                        let guard = IslandEventRouter::register_local(surface_key, move |ev| {
                            match ev {
                                IslandWindowEvent::PointerMotion { .. } => {
                                    route_events.fetch_add(1, Ordering::AcqRel);
                                }
                                IslandWindowEvent::CloseRequested => {
                                    if let Some(win) = weak_win.upgrade() {
                                        win.widget().destroy();
                                    }
                                }
                                _ => {}
                            }
                        });
                        session.retain((canvas, binding, guard));
                    })
                    .expect("spawn window island")
                } else {
                    WindowGroup::spawn_island(name, move |group, session| {
                        let win = Window::new();
                        let _ = group.add_window(&win);
                        let label = Label::new("group-ready");
                        let canvas = GpuCanvas::new();
                        let _ = win.add_child(&OwnedWidget::new(label.clone()));

                        let binding = counter.bind(session.context(), &label, |lbl, val| {
                            let _ = lbl.set_text(&format!("g-{val}"));
                        });

                        let island_scope = session.task_scope();
                        let worker_count = workers.clone();
                        let w1 = thread!(
                            "stress-group-tick",
                            scope: &island_scope,
                            use worker_count => |ctx| {
                                let _active = ActiveWorkerGuard::enter(worker_count);
                                while ctx.every(ISLAND_WORKER_TICK_MS.ms()) {}
                            }
                        );
                        w1.detach();

                        let producer = canvas.producer();
                        producer.set_refresh_rate_hz(ISLAND_REFRESH_HZ);
                        let gpu_workers = workers.clone();
                        let gpu_frames = frames.clone();
                        let w2 = thread!(
                            "stress-group-gpu",
                            scope: &island_scope,
                            use gpu_workers,
                            use gpu_frames,
                            move surface = producer => |ctx| {
                                let _active = ActiveWorkerGuard::enter(gpu_workers);
                                let count = (ISLAND_CANVAS_SIZE * ISLAND_CANVAS_SIZE) as usize;
                                while ctx.every_frame(&surface) {
                                    let pixels = vec![RgbaPixel::new(200, 100, 80, 255); count];
                                    if surface.present(CanvasFrame::from_rgba(
                                        ISLAND_CANVAS_SIZE,
                                        ISLAND_CANVAS_SIZE,
                                        pixels,
                                    )) {
                                        gpu_frames.fetch_add(1, Ordering::AcqRel);
                                    }
                                }
                            }
                        );
                        w2.detach();

                        let route_events = events.clone();
                        let guard = IslandEventRouter::register_local(surface_key, move |ev| {
                            if matches!(ev, IslandWindowEvent::PointerMotion { .. }) {
                                route_events.fetch_add(1, Ordering::AcqRel);
                            }
                        });
                        session.retain((win, canvas, binding, guard, group.clone()));
                    })
                    .expect("spawn group island")
                };
                (handle, surface_key)
            }));
        }
        joiners
            .into_iter()
            .map(|joiner| joiner.join().expect("spawner thread clean"))
            .collect()
    });

    let spawned_ids: Vec<IslandId> = handles.iter().map(|(h, _)| h.id()).collect();
    let live_ids = UiIsland::active_island_ids();
    assert!(UiIsland::active_island_count() >= STRESS_ISLAND_COUNT);
    for id in &spawned_ids {
        assert!(live_ids.contains(id), "spawned island {id:?} must be registered");
    }

    // Hammer observables, surface routing, and global theme + GPU preference toggles concurrently.
    let surface_keys: Vec<IslandSurfaceKey> = handles.iter().map(|(_, key)| *key).collect();
    let hammer_counter = shared_counter.clone();
    let hammer = thread::spawn(move || {
        for step in 0..HAMMER_ITERATIONS {
            hammer_counter.set(step);
            for &key in &surface_keys {
                let _ = IslandEventRouter::route_event(
                    key,
                    IslandWindowEvent::PointerMotion {
                        x: step as f64,
                        y: (step * 2) as f64,
                    },
                );
            }
            if step % 2 == 0 {
                set_theme(Theme::dark());
                set_gpu_preference(GpuPreference::Cpu);
            } else {
                set_theme(Theme::light());
                set_gpu_preference(GpuPreference::Auto);
            }
        }
    });
    hammer.join().expect("hammer thread completed without panic");

    // Tear down all 16 islands concurrently (mix of CloseRequested routing and direct join).
    thread::scope(|scope| {
        for (index, (handle, surface_key)) in handles.into_iter().enumerate() {
            scope.spawn(move || {
                if index % 2 == 0 {
                    let _ = IslandEventRouter::route_event(
                        surface_key,
                        IslandWindowEvent::CloseRequested,
                    );
                }
                handle.join();
            });
        }
    });

    // Verify zero leaked worker threads, zero leftover surface routes, and full island exit.
    assert!(
        wait_until(STRESS_WAIT_TIMEOUT, || {
            active_workers.load(Ordering::Acquire) == 0
        }),
        "all scoped worker and GPU threads must exit cleanly (remaining={})",
        active_workers.load(Ordering::Acquire),
    );
    assert!(frames_presented.load(Ordering::Acquire) >= STRESS_ISLAND_COUNT);
    assert!(routed_events.load(Ordering::Acquire) > 0);

    let remaining_ids = UiIsland::active_island_ids();
    for id in &spawned_ids {
        assert!(
            !remaining_ids.contains(id),
            "torn-down island {id:?} must be unregistered",
        );
    }
    for index in 0..STRESS_ISLAND_COUNT {
        let key = IslandSurfaceKey::Custom(STRESS_SURFACE_BASE + index as u64);
        assert_eq!(IslandEventRouter::owner_of(key), None);
    }
}

#[test]
fn concurrent_compositor_and_layout_stress() {
    let _settings = GlobalStressSettingsGuard::capture();
    set_motion_settings(MotionSettings::full());

    // 1. Start a 120 Hz RenderWorker with retained SceneTree animations + streaming canvas.
    let rendered_frames = Arc::new(AtomicUsize::new(0));
    let worker = RenderWorker::spawn(
        "stress-compositor-120hz",
        CountingExecutor {
            rendered_frames: rendered_frames.clone(),
        },
    )
    .expect("spawn compositor render worker");
    let surface = worker.create_surface(()).expect("create compositor surface");
    surface.set_compositor_refresh_hz(COMPOSITOR_REFRESH_HZ);

    let viewport = PixelRect::new(0, 0, COMPOSITOR_VIEWPORT_W, COMPOSITOR_VIEWPORT_H).expect("vp");
    let scroll_layer = LayerId::next();
    let card_layer = LayerId::next();
    let stream_layer = LayerId::next();
    let scroll_anim = AnimationId::next();
    let fade_anim = AnimationId::next();
    let slide_anim = AnimationId::next();
    let card_rect = PixelRect::new(20, 120, 240, 48).expect("card rect");
    let stream_rect = PixelRect::new(0, 0, STREAM_VIDEO_SIZE, STREAM_VIDEO_SIZE).expect("stream");
    let producer = FrameProducer::standalone();
    producer.set_refresh_rate_hz(COMPOSITOR_REFRESH_HZ);

    surface.submit_scene_diff(vec![
        SceneDiff::SetViewport {
            width: COMPOSITOR_VIEWPORT_W,
            height: COMPOSITOR_VIEWPORT_H,
            background: None,
        },
        SceneDiff::UpsertLayer(SceneLayer::new(scroll_layer, viewport).with_clip(viewport)),
        SceneDiff::UpsertLayer(
            SceneLayer::new(card_layer, card_rect)
                .with_parent(scroll_layer)
                .with_opacity(0.0)
                .with_ops(vec![GpuDrawOp::FillRect {
                    rect: card_rect,
                    color: RgbaPixel::new(40, 140, 240, 255),
                }]),
        ),
        SceneDiff::UpsertLayer(SceneLayer::new(stream_layer, stream_rect)),
        SceneDiff::AttachCanvasStream {
            id: stream_layer,
            binding: CanvasStreamBinding::new(producer.clone(), stream_rect),
        },
        SceneDiff::StartAnimation {
            id: scroll_anim,
            target: scroll_layer,
            animation: CompositorAnimation::KineticScroll(KineticScroll2D::vertical(
                0.0, 900.0, 0.0, 800.0,
            )),
        },
        SceneDiff::StartAnimation {
            id: fade_anim,
            target: card_layer,
            animation: CompositorAnimation::Opacity {
                from: 0.0,
                to: 1.0,
                spec: TransitionSpec::new(
                    Duration::from_millis(COMPOSITOR_ANIM_MS),
                    CompositorCurve::Motion(EasingCurve::EaseOutCubic),
                ),
            },
        },
        SceneDiff::StartAnimation {
            id: slide_anim,
            target: card_layer,
            animation: CompositorAnimation::Transform {
                from: LayerTransform::translate(0.0, -16.0),
                to: LayerTransform::translate(0.0, 0.0),
                spec: TransitionSpec::new(
                    Duration::from_millis(COMPOSITOR_ANIM_MS),
                    CompositorCurve::Motion(EasingCurve::EaseOutCubic),
                ),
            },
        },
    ]);

    let stream_scope = TaskScope::new();
    let stream_thread = thread!(
        "stress-canvas-stream",
        scope: &stream_scope,
        move producer = producer.clone() => |ctx| {
            let pixels_len = (STREAM_VIDEO_SIZE * STREAM_VIDEO_SIZE) as usize;
            let mut frame = 0u8;
            while frame < STREAM_VIDEO_FRAMES && ctx.every_frame(&producer) {
                frame = frame.wrapping_add(1);
                let pixels = vec![RgbaPixel::new(frame, 180, 240, 255); pixels_len];
                if !producer.present(CanvasFrame::from_rgba(
                    STREAM_VIDEO_SIZE,
                    STREAM_VIDEO_SIZE,
                    pixels,
                )) {
                    break;
                }
            }
        }
    );

    // 2. Simultaneously solve LayoutSnapshot in parallel across multiple worker threads.
    let layout_snapshot = Arc::new(build_stress_layout_snapshot());
    let layout_viewport = LayoutRect::new(0, 0, 960, 20_000);
    let expected_layout = Arc::new(layout_snapshot.solve_sequential(layout_viewport));
    let mut layout_threads = Vec::with_capacity(LAYOUT_WORKER_THREADS);
    for _ in 0..LAYOUT_WORKER_THREADS {
        let snap = layout_snapshot.clone();
        let expected = expected_layout.clone();
        layout_threads.push(thread::spawn(move || {
            for _ in 0..LAYOUT_PASSES_PER_THREAD {
                let parallel = snap.solve_parallel(layout_viewport);
                assert_eq!(parallel.measurements, expected.measurements);
                assert_eq!(parallel.allocations, expected.allocations);
            }
        }));
    }

    // 3. Simultaneously stream 50,000 rows through UiStream on a MainContext.
    let context = MainContext::new();
    let received = Rc::new(RefCell::new(Vec::<u32>::with_capacity(STREAM_STRESS_ROWS)));
    let received_ref = received.clone();
    let (ui_stream, subscription) = UiStream::channel(&context, move |batch: Vec<u32>| {
        assert!(batch.len() <= DEFAULT_STREAM_MAX_BATCH_SIZE);
        received_ref.borrow_mut().extend(batch);
    });
    let _ = context.iteration();

    let row_producer = ui_stream.clone();
    let row_thread = thread!("stress-50k-rows", use row_producer => {
        let mut cursor = 0usize;
        while cursor < STREAM_STRESS_ROWS {
            let end = (cursor + STREAM_CHUNK_SIZE).min(STREAM_STRESS_ROWS);
            let chunk = (cursor..end).map(|idx| idx as u32);
            row_producer.push_batch(chunk).expect("ui stream stays open");
            cursor = end;
        }
    });

    let deadline = Instant::now() + STRESS_WAIT_TIMEOUT;
    while received.borrow().len() < STREAM_STRESS_ROWS && Instant::now() < deadline {
        let polled = context.iteration().map_or(0, |report| report.polled);
        if polled == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }

    row_thread.join();
    for handle in layout_threads {
        handle.join().expect("parallel layout thread succeeded");
    }
    assert!(
        wait_until(STRESS_WAIT_TIMEOUT, || {
            rendered_frames.load(Ordering::Acquire) >= MIN_COMPOSITOR_FRAMES
        }),
        "120 Hz compositor must render frames concurrently (got {})",
        rendered_frames.load(Ordering::Acquire),
    );

    stream_scope.cancel_all();
    producer.close();
    stream_thread.join();
    subscription.close();

    surface.submit_scene_diff(vec![SceneDiff::CancelAnimation(scroll_anim)]);
    worker.flush();
    assert!(
        surface.take_error().is_none(),
        "compositor must finish with zero GPU errors",
    );
    assert!(rendered_frames.load(Ordering::Acquire) >= MIN_COMPOSITOR_FRAMES);

    let rows = received.borrow();
    assert_eq!(rows.len(), STREAM_STRESS_ROWS);
    assert_eq!(rows.first().copied(), Some(0));
    assert_eq!(rows.last().copied(), Some((STREAM_STRESS_ROWS - 1) as u32));
    assert!(rows.windows(2).all(|pair| pair[0] + 1 == pair[1]));

    drop(surface);
    worker.shutdown();
}
