//! Module: hex_toolkit.tests.compositor
//! Purpose: Verify MT04 retained SceneTree, incremental diffs, and compositor-thread animations.
//! Created: 2026-12-25
//! Architecture: Exercises SceneTree hierarchy flattening, 120 Hz kinetic scroll + fade/slide
//! during a 150 ms UI stall, autonomous caret blinking, zero-UI-wakeup 60 FPS canvas streaming,
//! and reduced-motion immediate snapping.

#![deny(unsafe_code)]

use hex_toolkit::dmabuf::{DmabufCapabilities, DmabufFrame};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::gpu::scene::{GpuDrawList, GpuDrawOp};
use hex_toolkit::motion::{EasingCurve, MotionSettings, current_motion_settings, set_motion_settings};
use hex_toolkit::prelude::*;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{
    AnimationEventKind, AnimationId, CanvasStreamBinding, CaretBlinkSpec, CompositorAnimation,
    CompositorCurve, CursorBlinkPolicy, GpuBackendKind, GpuDeviceInfo, GpuError, KineticScroll2D,
    LayerId, LayerPropsPatch, LayerTransform, RenderExecutor, RenderSurfaceMeta, RenderWorker,
    SceneDiff, SceneLayer, SceneTree, TransitionSpec, is_compositor_safe_css_property,
};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
struct CapturedFrame {
    ops: Vec<GpuDrawOp>,
}

struct RecordingExecutor {
    frames: Arc<Mutex<Vec<CapturedFrame>>>,
}

impl RenderExecutor for RecordingExecutor {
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
                    name: "Mock Compositor GPU".into(),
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
        _present: bool,
        _cuts: Option<&[PixelRect]>,
        _damage: &[PixelRect],
    ) -> Result<(), GpuError> {
        self.frames
            .lock()
            .unwrap()
            .push(CapturedFrame {
                ops: list.ops.clone(),
            });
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

struct MotionGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: MotionSettings,
}

impl MotionGuard {
    fn lock() -> Self {
        static MOTION_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
        let lock = MOTION_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Self {
            _lock: lock,
            prev: current_motion_settings(),
        }
    }
}

impl Drop for MotionGuard {
    fn drop(&mut self) {
        set_motion_settings(self.prev);
    }
}

#[test]
fn retained_scene_tree_composes_hierarchy_clip_opacity_and_scroll() {
    assert!(is_compositor_safe_css_property("opacity"));
    assert!(is_compositor_safe_css_property("border-radius"));
    assert!(is_compositor_safe_css_property("transform"));
    assert!(!is_compositor_safe_css_property("padding"));

    let mut tree = SceneTree::new(400, 300);
    let mut events = Vec::new();
    let now = Instant::now();
    let viewport = PixelRect::new(20, 30, 200, 120).unwrap();
    let parent_id = LayerId::next();
    let child_id = LayerId::next();

    let parent = SceneLayer::new(parent_id, viewport)
        .with_clip(viewport)
        .with_opacity(0.5)
        .with_scroll_offset(0.0, 25.0);
    let child_rect = PixelRect::new(20, 40, 100, 60).unwrap();
    let child = SceneLayer::new(child_id, child_rect)
        .with_parent(parent_id)
        .with_opacity(0.5)
        .with_ops(vec![GpuDrawOp::FillRect {
            rect: child_rect,
            color: RgbaPixel::new(200, 100, 50, 200),
        }]);

    tree.apply_diff(SceneDiff::UpsertLayer(parent), now, &mut events);
    tree.apply_diff(SceneDiff::UpsertLayer(child), now, &mut events);

    let (list, _) = tree.flatten();
    assert_eq!(list.ops.len(), 1);
    match &list.ops[0] {
        GpuDrawOp::FillRect { rect, color } => {
            // Original y=40 minus scroll_offset 25 => y=15, clipped to parent clip y=30..150.
            assert_eq!(rect.x(), 20);
            assert_eq!(rect.y(), 30);
            assert_eq!(rect.height(), 45);
            // 200 * 0.5 * 0.5 = 50.
            assert_eq!(color.alpha, 50);
        }
        other => panic!("expected FillRect, got {other:?}"),
    }

    // Patching opacity to 0 skips the entire subtree without resending draw ops.
    tree.apply_diff(
        SceneDiff::SetLayerProps {
            id: parent_id,
            props: LayerPropsPatch::default().opacity(0.0),
        },
        now,
        &mut events,
    );
    let (hidden, _) = tree.flatten();
    assert!(hidden.ops.is_empty());

    // Recursive removal removes both parent and child cleanly.
    assert!(tree.apply_diff(SceneDiff::RemoveLayer(parent_id), now, &mut events));
    assert_eq!(tree.layer_count(), 0);
}

#[test]
fn compositor_runs_120hz_kinetic_scroll_and_fade_slide_during_150ms_ui_stall() {
    let _motion_guard = MotionGuard::lock();
    set_motion_settings(MotionSettings::full());

    let frames = Arc::new(Mutex::new(Vec::new()));
    let worker = RenderWorker::spawn(
        "test-compositor-120hz",
        RecordingExecutor {
            frames: frames.clone(),
        },
    )
    .expect("spawn compositor worker");
    let surface = worker.create_surface(()).expect("create mock surface");
    surface.set_compositor_refresh_hz(120);

    let scroll_layer = LayerId::next();
    let content_layer = LayerId::next();
    let toast_layer = LayerId::next();
    let scroll_anim = AnimationId::next();
    let fade_anim = AnimationId::next();
    let slide_anim = AnimationId::next();

    let viewport = PixelRect::new(0, 0, 800, 600).unwrap();
    let item_rect = PixelRect::new(0, 300, 400, 40).unwrap();
    let toast_rect = PixelRect::new(100, 20, 200, 40).unwrap();

    surface.submit_scene_diff(vec![
        SceneDiff::SetViewport {
            width: 800,
            height: 600,
            background: None,
        },
        SceneDiff::UpsertLayer(SceneLayer::new(scroll_layer, viewport).with_clip(viewport)),
        SceneDiff::UpsertLayer(
            SceneLayer::new(content_layer, item_rect)
                .with_parent(scroll_layer)
                .with_ops(vec![GpuDrawOp::FillRect {
                    rect: item_rect,
                    color: RgbaPixel::new(40, 120, 240, 255),
                }]),
        ),
        SceneDiff::UpsertLayer(
            SceneLayer::new(toast_layer, toast_rect)
                .with_opacity(0.0)
                .with_ops(vec![GpuDrawOp::FillRect {
                    rect: toast_rect,
                    color: RgbaPixel::new(255, 255, 255, 255),
                }]),
        ),
        SceneDiff::StartAnimation {
            id: scroll_anim,
            target: scroll_layer,
            animation: CompositorAnimation::KineticScroll(KineticScroll2D::vertical(
                0.0, 1000.0, 0.0, 900.0,
            )),
        },
        SceneDiff::StartAnimation {
            id: fade_anim,
            target: toast_layer,
            animation: CompositorAnimation::Opacity {
                from: 0.0,
                to: 1.0,
                spec: TransitionSpec::new(
                    Duration::from_millis(120),
                    CompositorCurve::Motion(EasingCurve::EaseOutCubic),
                ),
            },
        },
        SceneDiff::StartAnimation {
            id: slide_anim,
            target: toast_layer,
            animation: CompositorAnimation::Transform {
                from: LayerTransform::translate(0.0, -20.0),
                to: LayerTransform::translate(0.0, 0.0),
                spec: TransitionSpec::new(
                    Duration::from_millis(120),
                    CompositorCurve::Motion(EasingCurve::EaseOutCubic),
                ),
            },
        },
    ]);

    // Simulate a severe 150 ms UI thread stall; compositor must keep animating autonomously.
    thread::sleep(Duration::from_millis(150));

    let captured = frames.lock().unwrap();
    assert!(
        captured.len() >= 10,
        "120 Hz compositor must render smoothly during 150 ms UI stall, got {} frames",
        captured.len()
    );

    // Verify scroll moved upward (y decreased) and toast faded in + slid down to final state.
    let first_scroll_y = captured
        .iter()
        .find_map(|f| match f.ops.first() {
            Some(GpuDrawOp::FillRect { rect, .. }) => Some(rect.y()),
            _ => None,
        })
        .expect("first scroll frame");
    let last_frame = captured.last().expect("last frame");
    let last_scroll_y = match last_frame.ops.first() {
        Some(GpuDrawOp::FillRect { rect, .. }) => rect.y(),
        other => panic!("expected scroll item rect, got {other:?}"),
    };
    assert!(
        last_scroll_y < first_scroll_y,
        "kinetic scroll must advance autonomously ({first_scroll_y} -> {last_scroll_y})"
    );
    let last_toast = last_frame
        .ops
        .iter()
        .find_map(|op| match op {
            GpuDrawOp::FillRect { rect, color } if rect.x() == 100 => Some((*rect, *color)),
            _ => None,
        })
        .expect("final toast rect");
    assert_eq!(last_toast.1.alpha, 255);
    assert_eq!(last_toast.0.y(), 20);
    drop(captured);

    // Coarse lifecycle events only (Started + Completed for fade & slide, no per-frame spam).
    let events = surface.take_animation_events();
    assert!(
        events
            .iter()
            .any(|e| e.id == fade_anim && e.kind == AnimationEventKind::Completed),
        "fade transition must emit Completed event"
    );
    assert!(
        events
            .iter()
            .any(|e| e.id == slide_anim && e.kind == AnimationEventKind::Completed),
        "slide transition must emit Completed event"
    );
    assert!(
        events.len() <= 6,
        "only coarse start/complete events should be emitted, got {}",
        events.len()
    );

    // Cancel remaining kinetic tail and confirm zero idle frames afterward.
    surface.submit_scene_diff(vec![SceneDiff::CancelAnimation(scroll_anim)]);
    worker.flush();
    assert!(!surface.has_active_compositor_animations());
    let settled_count = surface.compositor_frames_rendered();
    thread::sleep(Duration::from_millis(35));
    assert_eq!(surface.compositor_frames_rendered(), settled_count);

    drop(surface);
    worker.shutdown();
}

#[test]
fn compositor_caret_blink_toggles_autonomously_without_ui_wakeups() {
    let frames = Arc::new(Mutex::new(Vec::new()));
    let worker = RenderWorker::spawn(
        "test-compositor-caret",
        RecordingExecutor {
            frames: frames.clone(),
        },
    )
    .expect("spawn compositor worker");
    let surface = worker.create_surface(()).expect("create mock surface");

    let caret_layer = LayerId::next();
    let blink_anim = AnimationId::next();
    let caret_rect = PixelRect::new(10, 10, 2, 18).unwrap();

    surface.submit_scene_diff(vec![
        SceneDiff::SetViewport {
            width: 200,
            height: 60,
            background: None,
        },
        SceneDiff::UpsertLayer(
            SceneLayer::new(caret_layer, caret_rect).with_ops(vec![GpuDrawOp::FillRect {
                rect: caret_rect,
                color: RgbaPixel::BLACK,
            }]),
        ),
        SceneDiff::StartAnimation {
            id: blink_anim,
            target: caret_layer,
            animation: CompositorAnimation::CaretBlink(CaretBlinkSpec::new(CursorBlinkPolicy {
                enabled: true,
                cycle_milliseconds: 100,
                timeout_seconds: 10,
            })),
        },
    ]);

    // Wait long enough for initial visible pend (100 ms) + off phase (33 ms) + back on.
    thread::sleep(Duration::from_millis(200));

    let captured = frames.lock().unwrap();
    let saw_visible = captured.iter().any(|f| !f.ops.is_empty());
    let saw_hidden = captured.iter().any(|f| f.ops.is_empty());
    assert!(saw_visible, "caret must render visible phase");
    assert!(saw_hidden, "caret must toggle hidden phase autonomously");
    // Discrete scheduling: only a few toggle frames should be emitted, not 120 Hz busy loops.
    assert!(
        captured.len() <= 10,
        "caret blink must sleep cleanly until toggle deadlines, got {} frames",
        captured.len()
    );
    drop(captured);

    drop(surface);
    worker.shutdown();
}

#[test]
fn compositor_streams_60fps_canvas_frames_directly_without_ui_wakeups() {
    let frames = Arc::new(Mutex::new(Vec::new()));
    let worker = RenderWorker::spawn(
        "test-compositor-stream",
        RecordingExecutor {
            frames: frames.clone(),
        },
    )
    .expect("spawn compositor worker");
    let surface = worker.create_surface(()).expect("create mock surface");

    let video_layer = LayerId::next();
    let video_rect = PixelRect::new(0, 0, 16, 16).unwrap();
    let producer = FrameProducer::standalone();
    producer.set_refresh_rate_hz(60);

    surface.submit_scene_diff(vec![
        SceneDiff::SetViewport {
            width: 16,
            height: 16,
            background: None,
        },
        SceneDiff::UpsertLayer(SceneLayer::new(video_layer, video_rect)),
        SceneDiff::AttachCanvasStream {
            id: video_layer,
            binding: CanvasStreamBinding::new(producer.clone(), video_rect),
        },
    ]);
    worker.flush();

    let scope = TaskScope::new();
    let handle = thread!("video-stream", scope: &scope, move producer = producer.clone() => |ctx| {
        let mut frame_index = 0u8;
        while ctx.every_frame(&producer) {
            frame_index = frame_index.wrapping_add(1);
            let pixels = vec![RgbaPixel::new(frame_index, 128, 255, 255); 16 * 16];
            if !producer.present(CanvasFrame::from_rgba(16, 16, pixels)) {
                break;
            }
            if frame_index >= 8 {
                break;
            }
        }
    });

    // UI thread stays completely idle / stalled while video frames stream directly to compositor.
    thread::sleep(Duration::from_millis(160));
    scope.cancel_all();
    producer.close();
    handle.join();
    worker.flush();

    let captured = frames.lock().unwrap();
    let image_frames = captured
        .iter()
        .filter(|f| {
            f.ops
                .iter()
                .any(|op| matches!(op, GpuDrawOp::ImageQuad { src_w: 16, src_h: 16, .. }))
        })
        .count();
    assert!(
        image_frames >= 5,
        "60 FPS stream must composite directly onto Render Thread, got {image_frames} frames"
    );
    drop(captured);

    drop(surface);
    worker.shutdown();
}

#[test]
fn reduced_motion_snaps_compositor_transitions_immediately() {
    let _motion_guard = MotionGuard::lock();
    set_motion_settings(MotionSettings::reduced());

    let mut tree = SceneTree::new(200, 100);
    let mut events = Vec::new();
    let now = Instant::now();
    let layer_id = LayerId::next();
    let anim_id = AnimationId::next();
    let rect = PixelRect::new(0, 0, 100, 50).unwrap();

    tree.apply_diff(
        SceneDiff::UpsertLayer(SceneLayer::new(layer_id, rect).with_opacity(0.0)),
        now,
        &mut events,
    );
    tree.apply_diff(
        SceneDiff::StartAnimation {
            id: anim_id,
            target: layer_id,
            animation: CompositorAnimation::Opacity {
                from: 0.0,
                to: 0.85,
                spec: TransitionSpec::linear(Duration::from_millis(300)),
            },
        },
        now,
        &mut events,
    );

    assert!(!tree.has_active_animations());
    assert!((tree.layer(layer_id).unwrap().opacity - 0.85).abs() < 1e-5);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, AnimationEventKind::Started);
    assert_eq!(events[1].kind, AnimationEventKind::Completed);
}
