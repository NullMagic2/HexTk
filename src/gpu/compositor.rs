//! Module: hex_toolkit.gpu.compositor
//! Purpose: Retained Layer SceneTree, incremental SceneDiff updates, and compositor animations.
//! Created: 2026-12-25
//! Architecture: Lives on the dedicated GPU render/compositor thread. Evaluates CSS/Motion
//! opacity, transform, clip, corner radii, kinetic scroll deceleration, caret blink, and live
//! DMA-BUF/RGBA canvas streams at display refresh rate without waking the UI thread per frame.

#![deny(unsafe_code)]

pub use crate::css_animation::{CssTiming, is_compositor_safe_css_property};
pub use crate::cursor_blink::CursorBlinkPolicy;
use crate::geometry::PixelRect;
use crate::gpu::canvas::{CanvasFrame, FrameProducer};
use crate::gpu::scene::{GpuDrawList, GpuDrawOp, QuadPixels};
pub use crate::kinetic_scroll::{KineticAxis, KineticPhase, KineticScroll2D};
use crate::motion::EasingCurve;
use crate::cursor_blink::MIN_CURSOR_BLINK_TIME_MS;
use crate::surface::RgbaPixel;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const INITIAL_LAYER_ID: u64 = 1;
const INITIAL_ANIMATION_ID: u64 = 1;
const CURSOR_PHASE_DIVISOR: u64 = 3;
const CURSOR_ON_MULTIPLIER: u64 = 2;
const CURSOR_OFF_MULTIPLIER: u64 = 1;
const MILLIS_PER_SECOND: u64 = 1000;
const OPAQUE_THRESHOLD: f32 = 0.999;
const TRANSPARENT_THRESHOLD: f32 = 0.001;
const MAX_CARET_CATCHUP_STEPS: usize = 64;

static NEXT_LAYER_ID: AtomicU64 = AtomicU64::new(INITIAL_LAYER_ID);
static NEXT_ANIMATION_ID: AtomicU64 = AtomicU64::new(INITIAL_ANIMATION_ID);

/// Stable copyable identifier for one retained layer node inside a SceneTree.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct LayerId(u64);

impl LayerId {
    pub const ROOT: Self = Self(0);

    pub fn next() -> Self {
        Self(NEXT_LAYER_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Stable copyable identifier for one compositor-thread animation instance.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AnimationId(u64);

impl AnimationId {
    pub fn next() -> Self {
        Self(NEXT_ANIMATION_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// 2D translation and axis-aligned scale transform evaluated on the compositor thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerTransform {
    pub tx: f32,
    pub ty: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl LayerTransform {
    pub const IDENTITY: Self = Self {
        tx: 0.0,
        ty: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
    };

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self {
            tx,
            ty,
            scale_x: 1.0,
            scale_y: 1.0,
        }
    }

    pub const fn scale(scale_x: f32, scale_y: f32) -> Self {
        Self {
            tx: 0.0,
            ty: 0.0,
            scale_x,
            scale_y,
        }
    }

    pub fn compose(parent: Self, child: Self) -> Self {
        Self {
            tx: parent.tx + child.tx * parent.scale_x,
            ty: parent.ty + child.ty * parent.scale_y,
            scale_x: parent.scale_x * child.scale_x,
            scale_y: parent.scale_y * child.scale_y,
        }
    }

    pub fn lerp(from: Self, to: Self, t: f32) -> Self {
        Self {
            tx: lerp_f32(from.tx, to.tx, t),
            ty: lerp_f32(from.ty, to.ty, t),
            scale_x: lerp_f32(from.scale_x, to.scale_x, t),
            scale_y: lerp_f32(from.scale_y, to.scale_y, t),
        }
    }

    fn transform_rect(self, rect: PixelRect) -> Option<PixelRect> {
        let x0 = (rect.x() as f32 * self.scale_x + self.tx).round() as i64;
        let y0 = (rect.y() as f32 * self.scale_y + self.ty).round() as i64;
        let w = (rect.width() as f32 * self.scale_x.abs()).round().max(0.0) as u32;
        let h = (rect.height() as f32 * self.scale_y.abs()).round().max(0.0) as u32;
        if w == 0 || h == 0 {
            return None;
        }
        PixelRect::new(x0, y0, w, h).ok()
    }
}

/// Direct binding between a retained SceneLayer and a Send+Sync FrameProducer stream.
#[derive(Clone, Debug)]
pub struct CanvasStreamBinding {
    pub producer: FrameProducer,
    pub rect: PixelRect,
    pub radii: [f32; 4],
    pub linear_filter: bool,
}

impl CanvasStreamBinding {
    pub fn new(producer: FrameProducer, rect: PixelRect) -> Self {
        Self {
            producer,
            rect,
            radii: [0.0; 4],
            linear_filter: true,
        }
    }

    pub fn with_radii(mut self, radii: [f32; 4]) -> Self {
        self.radii = radii;
        self
    }

    pub fn with_linear_filter(mut self, linear_filter: bool) -> Self {
        self.linear_filter = linear_filter;
        self
    }
}

/// Retained compositor node storing cached draw ops and compositor-animatable properties.
#[derive(Clone, Debug)]
pub struct SceneLayer {
    pub id: LayerId,
    pub parent: Option<LayerId>,
    pub bounds: PixelRect,
    pub clip: Option<PixelRect>,
    pub corner_radii: [f32; 4],
    pub transform: LayerTransform,
    pub scroll_offset: [f32; 2],
    pub opacity: f32,
    pub visible: bool,
    pub ops: Vec<GpuDrawOp>,
    pub canvas_stream: Option<CanvasStreamBinding>,
}

impl SceneLayer {
    pub fn new(id: LayerId, bounds: PixelRect) -> Self {
        Self {
            id,
            parent: None,
            bounds,
            clip: None,
            corner_radii: [0.0; 4],
            transform: LayerTransform::IDENTITY,
            scroll_offset: [0.0, 0.0],
            opacity: 1.0,
            visible: true,
            ops: Vec::new(),
            canvas_stream: None,
        }
    }

    pub fn with_parent(mut self, parent: LayerId) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn with_clip(mut self, clip: PixelRect) -> Self {
        self.clip = Some(clip);
        self
    }

    pub fn with_corner_radii(mut self, radii: [f32; 4]) -> Self {
        self.corner_radii = radii;
        self
    }

    pub fn with_transform(mut self, transform: LayerTransform) -> Self {
        self.transform = transform;
        self
    }

    pub fn with_scroll_offset(mut self, x: f32, y: f32) -> Self {
        self.scroll_offset = [x, y];
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn with_ops(mut self, ops: Vec<GpuDrawOp>) -> Self {
        self.ops = ops;
        self
    }

    pub fn with_canvas_stream(mut self, binding: CanvasStreamBinding) -> Self {
        self.canvas_stream = Some(binding);
        self
    }
}

/// Incremental property update applied to an existing SceneLayer without re-uploading draw ops.
#[derive(Clone, Debug, Default)]
pub struct LayerPropsPatch {
    pub bounds: Option<PixelRect>,
    pub clip: Option<Option<PixelRect>>,
    pub corner_radii: Option<[f32; 4]>,
    pub transform: Option<LayerTransform>,
    pub scroll_offset: Option<[f32; 2]>,
    pub opacity: Option<f32>,
    pub visible: Option<bool>,
}

impl LayerPropsPatch {
    pub fn bounds(mut self, bounds: PixelRect) -> Self {
        self.bounds = Some(bounds);
        self
    }

    pub fn clip(mut self, clip: Option<PixelRect>) -> Self {
        self.clip = Some(clip);
        self
    }

    pub fn corner_radii(mut self, radii: [f32; 4]) -> Self {
        self.corner_radii = Some(radii);
        self
    }

    pub fn transform(mut self, transform: LayerTransform) -> Self {
        self.transform = Some(transform);
        self
    }

    pub fn scroll_offset(mut self, x: f32, y: f32) -> Self {
        self.scroll_offset = Some([x, y]);
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity.clamp(0.0, 1.0));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = Some(visible);
        self
    }
}

/// Timing function shared between CSS transitions/keyframes and MotionSettings curves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompositorCurve {
    Css(CssTiming),
    Motion(EasingCurve),
}

impl Default for CompositorCurve {
    fn default() -> Self {
        Self::Motion(EasingCurve::EaseOutCubic)
    }
}

impl CompositorCurve {
    pub fn sample(self, progress: f32) -> f32 {
        let t = progress.clamp(0.0, 1.0);
        match self {
            Self::Css(timing) => timing.apply(f64::from(t)) as f32,
            Self::Motion(curve) => curve.sample(t),
        }
    }
}

/// Deterministic timing parameters for a compositor-driven property transition or keyframe loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionSpec {
    pub duration: Duration,
    pub delay: Duration,
    pub curve: CompositorCurve,
    pub repeat_count: f32,
    pub alternate: bool,
    pub respect_motion_settings: bool,
}

impl TransitionSpec {
    pub fn new(duration: Duration, curve: CompositorCurve) -> Self {
        Self {
            duration,
            delay: Duration::ZERO,
            curve,
            repeat_count: 1.0,
            alternate: false,
            respect_motion_settings: true,
        }
    }

    pub fn linear(duration: Duration) -> Self {
        Self::new(duration, CompositorCurve::Motion(EasingCurve::Linear))
    }

    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    pub fn with_repeat(mut self, repeat_count: f32) -> Self {
        self.repeat_count = if repeat_count.is_nan() {
            1.0
        } else {
            repeat_count.max(0.0)
        };
        self
    }

    pub fn with_alternate(mut self, alternate: bool) -> Self {
        self.alternate = alternate;
        self
    }

    pub fn ignore_motion_settings(mut self) -> Self {
        self.respect_motion_settings = false;
        self
    }
}

/// Autonomous caret blinking configuration evaluated directly on the compositor thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaretBlinkSpec {
    pub policy: CursorBlinkPolicy,
}

impl Default for CaretBlinkSpec {
    fn default() -> Self {
        Self {
            policy: CursorBlinkPolicy::default(),
        }
    }
}

impl CaretBlinkSpec {
    pub const fn new(policy: CursorBlinkPolicy) -> Self {
        Self { policy }
    }
}

/// Compositor-safe animation programs evaluated on the dedicated render thread.
#[derive(Clone, Debug)]
pub enum CompositorAnimation {
    Opacity {
        from: f32,
        to: f32,
        spec: TransitionSpec,
    },
    Transform {
        from: LayerTransform,
        to: LayerTransform,
        spec: TransitionSpec,
    },
    Clip {
        from: PixelRect,
        to: PixelRect,
        spec: TransitionSpec,
    },
    CornerRadii {
        from: [f32; 4],
        to: [f32; 4],
        spec: TransitionSpec,
    },
    KineticScroll(KineticScroll2D),
    CaretBlink(CaretBlinkSpec),
}

/// Lifecycle state change emitted to the UI thread only when animations start or finish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnimationEventKind {
    Started,
    Completed,
    Cancelled,
}

/// Coarse lifecycle notification for one compositor animation (never emitted per frame).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnimationEvent {
    pub id: AnimationId,
    pub layer: LayerId,
    pub kind: AnimationEventKind,
}

/// Incremental mutation submitted from the UI thread to the Render Thread's retained SceneTree.
#[derive(Clone, Debug)]
pub enum SceneDiff {
    SetViewport {
        width: u32,
        height: u32,
        background: Option<RgbaPixel>,
    },
    UpsertLayer(SceneLayer),
    RemoveLayer(LayerId),
    SetLayerOps {
        id: LayerId,
        ops: Vec<GpuDrawOp>,
    },
    SetLayerProps {
        id: LayerId,
        props: LayerPropsPatch,
    },
    AttachCanvasStream {
        id: LayerId,
        binding: CanvasStreamBinding,
    },
    DetachCanvasStream {
        id: LayerId,
    },
    StartAnimation {
        id: AnimationId,
        target: LayerId,
        animation: CompositorAnimation,
    },
    CancelAnimation(AnimationId),
    CancelLayerAnimations(LayerId),
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<LayerId>();
    assert_send_sync::<AnimationId>();
    assert_send_sync::<LayerTransform>();
    assert_send_sync::<CanvasStreamBinding>();
    assert_send_sync::<SceneLayer>();
    assert_send_sync::<LayerPropsPatch>();
    assert_send_sync::<CompositorAnimation>();
    assert_send_sync::<AnimationEvent>();
    assert_send_sync::<SceneDiff>();
};

enum ActiveAnimationState {
    Opacity {
        from: f32,
        to: f32,
        spec: TransitionSpec,
        started_at: Instant,
    },
    Transform {
        from: LayerTransform,
        to: LayerTransform,
        spec: TransitionSpec,
        started_at: Instant,
    },
    Clip {
        from: PixelRect,
        to: PixelRect,
        spec: TransitionSpec,
        started_at: Instant,
    },
    CornerRadii {
        from: [f32; 4],
        to: [f32; 4],
        spec: TransitionSpec,
        started_at: Instant,
    },
    KineticScroll {
        scroll: KineticScroll2D,
        last_tick: Instant,
    },
    CaretBlink {
        policy: CursorBlinkPolicy,
        visible: bool,
        elapsed_ms: u64,
        next_toggle_at: Instant,
    },
}

struct ActiveAnimation {
    id: AnimationId,
    target: LayerId,
    state: ActiveAnimationState,
}

impl ActiveAnimation {
    fn next_deadline(&self, now: Instant, refresh_interval: Duration) -> Instant {
        match &self.state {
            ActiveAnimationState::CaretBlink { next_toggle_at, .. } => *next_toggle_at,
            _ => now + refresh_interval,
        }
    }
}

struct LayerEntry {
    layer: SceneLayer,
    children: Vec<LayerId>,
}

/// Retained layer graph and compositor-thread animation evaluator for one window surface.
pub struct SceneTree {
    width: u32,
    height: u32,
    background: Option<RgbaPixel>,
    layers: BTreeMap<LayerId, LayerEntry>,
    roots: Vec<LayerId>,
    animations: Vec<ActiveAnimation>,
}

impl SceneTree {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            background: None,
            layers: BTreeMap::new(),
            roots: Vec::new(),
            animations: Vec::new(),
        }
    }

    pub const fn viewport_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn layer(&self, id: LayerId) -> Option<&SceneLayer> {
        self.layers.get(&id).map(|entry| &entry.layer)
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub fn has_active_animations(&self) -> bool {
        !self.animations.is_empty()
    }

    pub fn active_animation_count(&self) -> usize {
        self.animations.len()
    }

    /// Applies one incremental SceneDiff, recording animation lifecycle events.
    pub fn apply_diff(
        &mut self,
        diff: SceneDiff,
        now: Instant,
        events: &mut Vec<AnimationEvent>,
    ) -> bool {
        match diff {
            SceneDiff::SetViewport {
                width,
                height,
                background,
            } => {
                self.width = width.max(1);
                self.height = height.max(1);
                self.background = background;
                true
            }
            SceneDiff::UpsertLayer(layer) => {
                self.upsert_layer(layer);
                true
            }
            SceneDiff::RemoveLayer(id) => self.remove_layer(id, events),
            SceneDiff::SetLayerOps { id, ops } => {
                if let Some(entry) = self.layers.get_mut(&id) {
                    entry.layer.ops = ops;
                    true
                } else {
                    false
                }
            }
            SceneDiff::SetLayerProps { id, props } => {
                if let Some(entry) = self.layers.get_mut(&id) {
                    apply_props_patch(&mut entry.layer, props);
                    true
                } else {
                    false
                }
            }
            SceneDiff::AttachCanvasStream { id, binding } => {
                if let Some(entry) = self.layers.get_mut(&id) {
                    entry.layer.canvas_stream = Some(binding);
                    true
                } else {
                    false
                }
            }
            SceneDiff::DetachCanvasStream { id } => {
                if let Some(entry) = self.layers.get_mut(&id) {
                    entry.layer.canvas_stream.take().is_some()
                } else {
                    false
                }
            }
            SceneDiff::StartAnimation {
                id,
                target,
                animation,
            } => self.start_animation(id, target, animation, now, events),
            SceneDiff::CancelAnimation(id) => self.cancel_animation(id, events),
            SceneDiff::CancelLayerAnimations(layer) => {
                self.cancel_layer_animations(layer, events)
            }
        }
    }

    fn upsert_layer(&mut self, layer: SceneLayer) {
        let id = layer.id;
        let new_parent = layer.parent.filter(|p| *p != id);
        let existing_children = if let Some(prev) = self.layers.remove(&id) {
            self.detach_from_parent(id, prev.layer.parent);
            prev.children
        } else {
            Vec::new()
        };
        let mut layer = layer;
        layer.parent = new_parent;
        self.layers.insert(
            id,
            LayerEntry {
                layer,
                children: existing_children,
            },
        );
        match new_parent {
            Some(parent_id) => {
                if let Some(parent) = self.layers.get_mut(&parent_id) {
                    if !parent.children.contains(&id) {
                        parent.children.push(id);
                    }
                } else if !self.roots.contains(&id) {
                    self.roots.push(id);
                }
            }
            None => {
                if !self.roots.contains(&id) {
                    self.roots.push(id);
                }
            }
        }
        // Re-parent any previously orphaned roots that point to this newly inserted layer.
        let adopt: Vec<LayerId> = self
            .roots
            .iter()
            .copied()
            .filter(|child_id| {
                *child_id != id
                    && self
                        .layers
                        .get(child_id)
                        .is_some_and(|child| child.layer.parent == Some(id))
            })
            .collect();
        if !adopt.is_empty() {
            self.roots.retain(|root_id| !adopt.contains(root_id));
            if let Some(entry) = self.layers.get_mut(&id) {
                for child_id in adopt {
                    if !entry.children.contains(&child_id) {
                        entry.children.push(child_id);
                    }
                }
            }
        }
    }

    fn detach_from_parent(&mut self, id: LayerId, parent: Option<LayerId>) {
        if let Some(parent_id) = parent
            && let Some(parent_entry) = self.layers.get_mut(&parent_id)
        {
            parent_entry.children.retain(|child| *child != id);
        }
        self.roots.retain(|root| *root != id);
    }

    fn remove_layer(&mut self, id: LayerId, events: &mut Vec<AnimationEvent>) -> bool {
        let Some(entry) = self.layers.remove(&id) else {
            return false;
        };
        self.detach_from_parent(id, entry.layer.parent);
        self.cancel_layer_animations(id, events);
        for child_id in entry.children {
            let _ = self.remove_layer(child_id, events);
        }
        true
    }

    fn start_animation(
        &mut self,
        id: AnimationId,
        target: LayerId,
        animation: CompositorAnimation,
        now: Instant,
        events: &mut Vec<AnimationEvent>,
    ) -> bool {
        let Some(entry) = self.layers.get_mut(&target) else {
            return false;
        };
        if let Some(idx) = self.animations.iter().position(|a| a.id == id) {
            let replaced = self.animations.remove(idx);
            events.push(AnimationEvent {
                id: replaced.id,
                layer: replaced.target,
                kind: AnimationEventKind::Cancelled,
            });
        }
        events.push(AnimationEvent {
            id,
            layer: target,
            kind: AnimationEventKind::Started,
        });
        let state = match animation {
            CompositorAnimation::Opacity { from, to, spec } => {
                if should_snap_transition(&spec) {
                    entry.layer.opacity = to.clamp(0.0, 1.0);
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                entry.layer.opacity = from.clamp(0.0, 1.0);
                ActiveAnimationState::Opacity {
                    from,
                    to,
                    spec,
                    started_at: now,
                }
            }
            CompositorAnimation::Transform { from, to, spec } => {
                if should_snap_transition(&spec) {
                    entry.layer.transform = to;
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                entry.layer.transform = from;
                ActiveAnimationState::Transform {
                    from,
                    to,
                    spec,
                    started_at: now,
                }
            }
            CompositorAnimation::Clip { from, to, spec } => {
                if should_snap_transition(&spec) {
                    entry.layer.clip = Some(to);
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                entry.layer.clip = Some(from);
                ActiveAnimationState::Clip {
                    from,
                    to,
                    spec,
                    started_at: now,
                }
            }
            CompositorAnimation::CornerRadii { from, to, spec } => {
                if should_snap_transition(&spec) {
                    entry.layer.corner_radii = to;
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                entry.layer.corner_radii = from;
                ActiveAnimationState::CornerRadii {
                    from,
                    to,
                    spec,
                    started_at: now,
                }
            }
            CompositorAnimation::KineticScroll(scroll) => {
                entry.layer.scroll_offset = scroll.offset();
                if scroll.is_finished() {
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                ActiveAnimationState::KineticScroll {
                    scroll,
                    last_tick: now,
                }
            }
            CompositorAnimation::CaretBlink(spec) => {
                let policy = spec.policy;
                entry.layer.visible = true;
                if !policy.enabled || policy.cycle_milliseconds < MIN_CURSOR_BLINK_TIME_MS {
                    events.push(AnimationEvent {
                        id,
                        layer: target,
                        kind: AnimationEventKind::Completed,
                    });
                    return true;
                }
                ActiveAnimationState::CaretBlink {
                    policy,
                    visible: true,
                    elapsed_ms: 0,
                    next_toggle_at: now + Duration::from_millis(policy.cycle_milliseconds),
                }
            }
        };
        self.animations.push(ActiveAnimation { id, target, state });
        true
    }

    fn cancel_animation(&mut self, id: AnimationId, events: &mut Vec<AnimationEvent>) -> bool {
        if let Some(idx) = self.animations.iter().position(|a| a.id == id) {
            let removed = self.animations.remove(idx);
            events.push(AnimationEvent {
                id: removed.id,
                layer: removed.target,
                kind: AnimationEventKind::Cancelled,
            });
            true
        } else {
            false
        }
    }

    fn cancel_layer_animations(
        &mut self,
        layer: LayerId,
        events: &mut Vec<AnimationEvent>,
    ) -> bool {
        let mut cancelled = false;
        let mut kept = Vec::with_capacity(self.animations.len());
        for anim in self.animations.drain(..) {
            if anim.target == layer {
                cancelled = true;
                events.push(AnimationEvent {
                    id: anim.id,
                    layer: anim.target,
                    kind: AnimationEventKind::Cancelled,
                });
            } else {
                kept.push(anim);
            }
        }
        self.animations = kept;
        cancelled
    }

    /// Evaluates all active compositor animations at now without involving any UI thread.
    pub fn tick_animations(&mut self, now: Instant, events: &mut Vec<AnimationEvent>) -> bool {
        if self.animations.is_empty() {
            return false;
        }
        let mut changed = false;
        let mut remaining = Vec::with_capacity(self.animations.len());
        for mut anim in self.animations.drain(..) {
            let Some(entry) = self.layers.get_mut(&anim.target) else {
                events.push(AnimationEvent {
                    id: anim.id,
                    layer: anim.target,
                    kind: AnimationEventKind::Cancelled,
                });
                continue;
            };
            let (mutated, finished) = step_animation(&mut anim.state, &mut entry.layer, now);
            changed |= mutated;
            if finished {
                events.push(AnimationEvent {
                    id: anim.id,
                    layer: anim.target,
                    kind: AnimationEventKind::Completed,
                });
            } else {
                remaining.push(anim);
            }
        }
        self.animations = remaining;
        changed
    }

    /// Computes the earliest wakeup timestamp needed by active animations, or None when idle.
    pub fn next_animation_deadline(
        &self,
        now: Instant,
        refresh_interval: Duration,
    ) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for anim in &self.animations {
            let candidate = anim.next_deadline(now, refresh_interval);
            earliest = Some(match earliest {
                Some(current) => current.min(candidate),
                None => candidate,
            });
            if !matches!(anim.state, ActiveAnimationState::CaretBlink { .. }) && earliest.is_some_and(|t| t <= now) {
                break;
            }
        }
        earliest
    }

    /// Flattens the retained layer hierarchy into a physical-pixel GpuDrawList for presentation.
    pub fn flatten(&self) -> (GpuDrawList, Vec<FrameProducer>) {
        let viewport = PixelRect::new(0, 0, self.width, self.height).expect("viewport bounds");
        let mut list = GpuDrawList::new(self.width, self.height, viewport);
        if let Some(bg) = self.background {
            list.push(GpuDrawOp::FillRect {
                rect: viewport,
                color: bg,
            });
        }
        let mut consumed = Vec::new();
        for &root_id in &self.roots {
            self.flatten_layer(
                root_id,
                LayerTransform::IDENTITY,
                viewport,
                1.0,
                &mut list,
                &mut consumed,
            );
        }
        (list, consumed)
    }

    fn flatten_layer(
        &self,
        id: LayerId,
        parent_transform: LayerTransform,
        parent_clip: PixelRect,
        parent_opacity: f32,
        list: &mut GpuDrawList,
        consumed: &mut Vec<FrameProducer>,
    ) {
        let Some(entry) = self.layers.get(&id) else {
            return;
        };
        let layer = &entry.layer;
        if !layer.visible {
            return;
        }
        let opacity = (parent_opacity * layer.opacity).clamp(0.0, 1.0);
        if opacity <= TRANSPARENT_THRESHOLD {
            return;
        }
        let world_transform = LayerTransform::compose(parent_transform, layer.transform);
        let layer_clip = match layer.clip {
            Some(local_clip) => {
                let Some(transformed) = world_transform.transform_rect(local_clip) else {
                    return;
                };
                let Some(clipped) = transformed.intersection(parent_clip) else {
                    return;
                };
                clipped
            }
            None => parent_clip,
        };
        let radii_override = layer.corner_radii.iter().any(|r| *r > 0.0);
        for op in &layer.ops {
            if let Some(transformed) =
                transform_draw_op(op, world_transform, layer_clip, opacity, radii_override, layer.corner_radii)
            {
                list.push(transformed);
            }
        }
        if let Some(stream) = &layer.canvas_stream
            && let Some(frame) = stream.producer.latest_frame()
        {
            if let Some(op) = build_stream_op(
                &frame,
                stream,
                world_transform,
                layer_clip,
                opacity,
                radii_override,
                layer.corner_radii,
            ) {
                list.push(op);
                consumed.push(stream.producer.clone());
            }
        }
        let child_transform = LayerTransform::compose(
            world_transform,
            LayerTransform::translate(-layer.scroll_offset[0], -layer.scroll_offset[1]),
        );
        for &child_id in &entry.children {
            self.flatten_layer(child_id, child_transform, layer_clip, opacity, list, consumed);
        }
    }
}

fn apply_props_patch(layer: &mut SceneLayer, patch: LayerPropsPatch) {
    if let Some(bounds) = patch.bounds {
        layer.bounds = bounds;
    }
    if let Some(clip) = patch.clip {
        layer.clip = clip;
    }
    if let Some(radii) = patch.corner_radii {
        layer.corner_radii = radii;
    }
    if let Some(transform) = patch.transform {
        layer.transform = transform;
    }
    if let Some(scroll_offset) = patch.scroll_offset {
        layer.scroll_offset = scroll_offset;
    }
    if let Some(opacity) = patch.opacity {
        layer.opacity = opacity.clamp(0.0, 1.0);
    }
    if let Some(visible) = patch.visible {
        layer.visible = visible;
    }
}

fn should_snap_transition(spec: &TransitionSpec) -> bool {
    if spec.respect_motion_settings && !crate::motion::effective_motion_enabled() {
        return true;
    }
    spec.duration.is_zero() || spec.repeat_count == 0.0
}

fn evaluate_transition(spec: &TransitionSpec, started_at: Instant, now: Instant) -> (f32, bool) {
    if should_snap_transition(spec) {
        return (1.0, true);
    }
    let speed = if spec.respect_motion_settings {
        f64::from(crate::motion::effective_speed_scale()).max(0.01)
    } else {
        1.0
    };
    let delay = spec.delay.as_secs_f64() / speed;
    let duration = spec.duration.as_secs_f64() / speed;
    if duration <= 0.0 {
        return (1.0, true);
    }
    let elapsed = now.saturating_duration_since(started_at).as_secs_f64();
    if elapsed < delay {
        return (0.0, false);
    }
    let active_time = elapsed - delay;
    let raw_iters = active_time / duration;
    let total_iters = f64::from(spec.repeat_count);
    let finished = total_iters.is_finite() && raw_iters >= total_iters;
    let iteration_pos = if finished { total_iters } else { raw_iters };
    let iter_index = iteration_pos.floor() as u64;
    let mut local_t = if finished && iteration_pos > 0.0 && (iteration_pos - iteration_pos.floor()) == 0.0 {
        1.0
    } else {
        (iteration_pos - iteration_pos.floor()) as f32
    };
    if spec.alternate {
        let effective_iter = if finished && local_t == 1.0 && iter_index > 0 {
            iter_index - 1
        } else {
            iter_index
        };
        if effective_iter % 2 == 1 {
            local_t = 1.0 - local_t;
        }
    }
    (spec.curve.sample(local_t), finished)
}

fn step_animation(
    state: &mut ActiveAnimationState,
    layer: &mut SceneLayer,
    now: Instant,
) -> (bool, bool) {
    match state {
        ActiveAnimationState::Opacity {
            from,
            to,
            spec,
            started_at,
        } => {
            let (t, finished) = evaluate_transition(spec, *started_at, now);
            let next = lerp_f32(*from, *to, t).clamp(0.0, 1.0);
            let changed = (layer.opacity - next).abs() > f32::EPSILON;
            layer.opacity = next;
            (changed || finished, finished)
        }
        ActiveAnimationState::Transform {
            from,
            to,
            spec,
            started_at,
        } => {
            let (t, finished) = evaluate_transition(spec, *started_at, now);
            let next = LayerTransform::lerp(*from, *to, t);
            let changed = layer.transform != next;
            layer.transform = next;
            (changed || finished, finished)
        }
        ActiveAnimationState::Clip {
            from,
            to,
            spec,
            started_at,
        } => {
            let (t, finished) = evaluate_transition(spec, *started_at, now);
            let next = lerp_rect(*from, *to, t);
            let changed = layer.clip != Some(next);
            layer.clip = Some(next);
            (changed || finished, finished)
        }
        ActiveAnimationState::CornerRadii {
            from,
            to,
            spec,
            started_at,
        } => {
            let (t, finished) = evaluate_transition(spec, *started_at, now);
            let next = [
                lerp_f32(from[0], to[0], t).max(0.0),
                lerp_f32(from[1], to[1], t).max(0.0),
                lerp_f32(from[2], to[2], t).max(0.0),
                lerp_f32(from[3], to[3], t).max(0.0),
            ];
            let changed = layer.corner_radii != next;
            layer.corner_radii = next;
            (changed || finished, finished)
        }
        ActiveAnimationState::KineticScroll { scroll, last_tick } => {
            let dt = now.saturating_duration_since(*last_tick).as_secs_f64();
            if dt <= 0.0 {
                return (false, scroll.is_finished());
            }
            *last_tick = now;
            let active = scroll.tick(dt);
            let next = scroll.offset();
            let changed = layer.scroll_offset != next;
            layer.scroll_offset = next;
            (changed || !active, !active)
        }
        ActiveAnimationState::CaretBlink {
            policy,
            visible,
            elapsed_ms,
            next_toggle_at,
        } => {
            if now < *next_toggle_at {
                return (false, false);
            }
            let prev_visible = *visible;
            let limit_ms = policy.timeout_seconds.saturating_mul(MILLIS_PER_SECOND);
            let mut finished = false;
            for _ in 0..MAX_CARET_CATCHUP_STEPS {
                if now < *next_toggle_at {
                    break;
                }
                if policy.timeout_seconds > 0 && *elapsed_ms >= limit_ms {
                    *visible = true;
                    finished = true;
                    break;
                }
                *visible = !*visible;
                let mult = if *visible {
                    *elapsed_ms = elapsed_ms.saturating_add(policy.cycle_milliseconds);
                    CURSOR_ON_MULTIPLIER
                } else {
                    CURSOR_OFF_MULTIPLIER
                };
                let step_ms = (policy.cycle_milliseconds * mult / CURSOR_PHASE_DIVISOR).max(1);
                *next_toggle_at += Duration::from_millis(step_ms);
            }
            if !finished && *next_toggle_at <= now {
                *next_toggle_at = now + Duration::from_millis(policy.cycle_milliseconds.max(1));
            }
            layer.visible = *visible;
            let changed = prev_visible != *visible || finished;
            (changed, finished)
        }
    }
}

fn transform_draw_op(
    op: &GpuDrawOp,
    transform: LayerTransform,
    clip: PixelRect,
    opacity: f32,
    radii_override: bool,
    layer_radii: [f32; 4],
) -> Option<GpuDrawOp> {
    match op {
        GpuDrawOp::FillRect { rect, color } => {
            let transformed = transform.transform_rect(*rect)?.intersection(clip)?;
            Some(GpuDrawOp::FillRect {
                rect: transformed,
                color: modulate_alpha(*color, opacity),
            })
        }
        GpuDrawOp::RoundedBox {
            rect,
            clip: op_clip,
            radii,
            fill,
            border_width,
            border_color,
        } => {
            let transformed = transform.transform_rect(*rect)?;
            let merged_clip = transform.transform_rect(*op_clip)?.intersection(clip)?;
            transformed.intersection(merged_clip)?;
            let scale = transform.scale_x.abs().min(transform.scale_y.abs());
            let effective_radii = if radii_override { layer_radii } else { *radii };
            Some(GpuDrawOp::RoundedBox {
                rect: transformed,
                clip: merged_clip,
                radii: [
                    effective_radii[0] * scale,
                    effective_radii[1] * scale,
                    effective_radii[2] * scale,
                    effective_radii[3] * scale,
                ],
                fill: modulate_alpha(*fill, opacity),
                border_width: *border_width * scale,
                border_color: modulate_alpha(*border_color, opacity),
            })
        }
        GpuDrawOp::RoundedVerticalGradient {
            rect,
            clip: op_clip,
            radii,
            top,
            mid,
            bottom,
            y_span,
            mid_stop,
        } => {
            let transformed = transform.transform_rect(*rect)?;
            let merged_clip = transform.transform_rect(*op_clip)?.intersection(clip)?;
            transformed.intersection(merged_clip)?;
            let scale = transform.scale_x.abs().min(transform.scale_y.abs());
            let effective_radii = if radii_override { layer_radii } else { *radii };
            Some(GpuDrawOp::RoundedVerticalGradient {
                rect: transformed,
                clip: merged_clip,
                radii: [
                    effective_radii[0] * scale,
                    effective_radii[1] * scale,
                    effective_radii[2] * scale,
                    effective_radii[3] * scale,
                ],
                top: modulate_alpha(*top, opacity),
                mid: modulate_alpha(*mid, opacity),
                bottom: modulate_alpha(*bottom, opacity),
                y_span: [
                    y_span[0] * transform.scale_y + transform.ty,
                    y_span[1] * transform.scale_y + transform.ty,
                ],
                mid_stop: *mid_stop,
            })
        }
        GpuDrawOp::GlyphQuad {
            key,
            rect,
            clip: op_clip,
            color,
            mask_w,
            mask_h,
            coverage,
        } => {
            let transformed = transform.transform_rect(*rect)?;
            let merged_clip = transform.transform_rect(*op_clip)?.intersection(clip)?;
            transformed.intersection(merged_clip)?;
            Some(GpuDrawOp::GlyphQuad {
                key: *key,
                rect: transformed,
                clip: merged_clip,
                color: modulate_alpha(*color, opacity),
                mask_w: *mask_w,
                mask_h: *mask_h,
                coverage: coverage.clone(),
            })
        }
        GpuDrawOp::ImageQuad {
            rect,
            clip: op_clip,
            src_w,
            src_h,
            pixels,
        } => {
            let transformed = transform.transform_rect(*rect)?;
            let merged_clip = transform.transform_rect(*op_clip)?.intersection(clip)?;
            transformed.intersection(merged_clip)?;
            let modulated = modulate_quad_pixels(pixels, *src_w, *src_h, opacity);
            Some(GpuDrawOp::ImageQuad {
                rect: transformed,
                clip: merged_clip,
                src_w: *src_w,
                src_h: *src_h,
                pixels: modulated,
            })
        }
        GpuDrawOp::DmabufQuad {
            rect,
            clip: op_clip,
            radii,
            frame,
            linear_filter,
        } => {
            let transformed = transform.transform_rect(*rect)?;
            let merged_clip = transform.transform_rect(*op_clip)?.intersection(clip)?;
            transformed.intersection(merged_clip)?;
            let effective_radii = if radii_override { layer_radii } else { *radii };
            Some(GpuDrawOp::DmabufQuad {
                rect: transformed,
                clip: merged_clip,
                radii: effective_radii,
                frame: frame.clone(),
                linear_filter: *linear_filter,
            })
        }
    }
}

fn build_stream_op(
    frame: &CanvasFrame,
    binding: &CanvasStreamBinding,
    transform: LayerTransform,
    clip: PixelRect,
    opacity: f32,
    radii_override: bool,
    layer_radii: [f32; 4],
) -> Option<GpuDrawOp> {
    let transformed = transform.transform_rect(binding.rect)?;
    let merged_clip = transformed.intersection(clip)?;
    let effective_radii = if radii_override {
        layer_radii
    } else {
        binding.radii
    };
    match frame {
        CanvasFrame::Dmabuf(dmabuf) => Some(GpuDrawOp::DmabufQuad {
            rect: transformed,
            clip: merged_clip,
            radii: effective_radii,
            frame: dmabuf.clone(),
            linear_filter: binding.linear_filter,
        }),
        CanvasFrame::Rgba {
            width,
            height,
            pixels,
        } => {
            let mut owned = pixels.to_vec();
            if opacity < OPAQUE_THRESHOLD {
                for px in &mut owned {
                    *px = modulate_alpha(*px, opacity);
                }
            }
            Some(GpuDrawOp::ImageQuad {
                rect: transformed,
                clip: merged_clip,
                src_w: *width,
                src_h: *height,
                pixels: QuadPixels::Owned(owned),
            })
        }
    }
}

fn modulate_alpha(pixel: RgbaPixel, opacity: f32) -> RgbaPixel {
    if opacity >= OPAQUE_THRESHOLD {
        return pixel;
    }
    let alpha = (f32::from(pixel.alpha) * opacity.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    RgbaPixel::new(pixel.red, pixel.green, pixel.blue, alpha)
}

fn modulate_quad_pixels(pixels: &QuadPixels, width: u32, height: u32, opacity: f32) -> QuadPixels {
    if opacity >= OPAQUE_THRESHOLD {
        return pixels.clone();
    }
    let mut out = Vec::with_capacity(width as usize * height as usize);
    for row in pixels.rows(width, height) {
        for &px in row {
            out.push(modulate_alpha(px, opacity));
        }
    }
    QuadPixels::Owned(out)
}

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rect(from: PixelRect, to: PixelRect, t: f32) -> PixelRect {
    let x = lerp_f32(from.x() as f32, to.x() as f32, t).round() as i64;
    let y = lerp_f32(from.y() as f32, to.y() as f32, t).round() as i64;
    let w = lerp_f32(from.width() as f32, to.width() as f32, t)
        .round()
        .max(0.0) as u32;
    let h = lerp_f32(from.height() as f32, to.height() as f32, t)
        .round()
        .max(0.0) as u32;
    PixelRect::new(x, y, w, h).unwrap_or(to)
}
