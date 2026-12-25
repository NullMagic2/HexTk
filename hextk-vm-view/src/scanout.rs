//! Module: hextk_vm_view.scanout
//! Purpose: Hypervisor-agnostic ScanoutSource and InputSink traits plus frame/cursor descriptors.
//! Created: 2026-12-25
//! Architecture: Reuses hex_toolkit::dmabuf::DmabufFrame directly so any VM, container, nested
//! compositor, or media decoder feeds zero-copy GPU scanout frames and receives input events.

#![deny(unsafe_code)]

use crate::sync_fence::ExplicitSyncFence;
use hex_toolkit::dmabuf::DmabufFrame;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Surface-local damage rectangle in buffer pixel coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DamageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DamageRect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }
}

/// Hardware RGBA8 cursor plane decoupled from the main scanout frame for sub-frame cursor latency.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardwareCursorPlane {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub hotspot_x: u32,
    pub hotspot_y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba_pixels: Arc<[u8]>,
    pub generation: u64,
}

impl HardwareCursorPlane {
    pub fn new(
        width: u32,
        height: u32,
        hotspot_x: u32,
        hotspot_y: u32,
        rgba_pixels: impl Into<Arc<[u8]>>,
        generation: u64,
    ) -> ToolkitResult<Self> {
        let pixels: Arc<[u8]> = rgba_pixels.into();
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| {
                ToolkitError::new(
                    ErrorDomain::Render,
                    ErrorKind::Overflow,
                    "cursor plane: dimension overflow",
                )
            })?;
        if pixels.len() != expected {
            return Err(ToolkitError::new(
                ErrorDomain::Render,
                ErrorKind::InvalidArgument,
                "cursor plane: RGBA byte length mismatch",
            ));
        }
        Ok(Self {
            visible: true,
            x: 0,
            y: 0,
            hotspot_x,
            hotspot_y,
            width,
            height,
            rgba_pixels: pixels,
            generation,
        })
    }

    pub fn hidden(generation: u64) -> Self {
        Self {
            visible: false,
            x: 0,
            y: 0,
            hotspot_x: 0,
            hotspot_y: 0,
            width: 0,
            height: 0,
            rgba_pixels: Arc::from([]),
            generation,
        }
    }
}

/// One presented DMA-BUF scanout frame with sequence number, damage regions, and explicit sync.
#[derive(Clone, Debug)]
pub struct ScanoutFrame {
    pub frame: DmabufFrame,
    pub sequence: u64,
    pub damage: Vec<DamageRect>,
    pub acquire_fence: Option<ExplicitSyncFence>,
    pub cursor: Option<HardwareCursorPlane>,
}

impl ScanoutFrame {
    pub fn new(frame: DmabufFrame, sequence: u64) -> Self {
        let full = DamageRect::full(frame.width(), frame.height());
        Self {
            frame,
            sequence,
            damage: vec![full],
            acquire_fence: None,
            cursor: None,
        }
    }

    pub fn with_damage(mut self, damage: Vec<DamageRect>) -> Self {
        self.damage = damage;
        self
    }

    pub fn with_acquire_fence(mut self, fence: ExplicitSyncFence) -> Self {
        self.frame = self.frame.with_acquire_fence(Some(fence.shared_fd()));
        self.acquire_fence = Some(fence);
        self
    }

    pub fn with_cursor(mut self, cursor: HardwareCursorPlane) -> Self {
        self.cursor = Some(cursor);
        self
    }
}

/// Input and resize events forwarded from RemoteSurfaceView back to any remote display producer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RemoteInputEvent {
    Key {
        scancode: u32,
        pressed: bool,
        timestamp_ms: u32,
    },
    PointerAbsolute {
        x: f64,
        y: f64,
        timestamp_ms: u32,
    },
    PointerRelative {
        dx: f64,
        dy: f64,
        timestamp_ms: u32,
    },
    PointerButton {
        button: u32,
        pressed: bool,
        timestamp_ms: u32,
    },
    PointerScroll {
        dx: f64,
        dy: f64,
        timestamp_ms: u32,
    },
    TabletMotion {
        x: f64,
        y: f64,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        timestamp_ms: u32,
    },
    ResizeRequest {
        width: u32,
        height: u32,
        scale_milli: u32,
    },
}

/// Producer-side contract exposing zero-copy DMA-BUF scanout frames to a HexTk viewer surface.
pub trait ScanoutSource: Send + Sync {
    fn source_name(&self) -> &str;

    fn current_scanout(&self) -> ToolkitResult<Option<ScanoutFrame>>;

    fn wait_next_frame(
        &self,
        last_sequence: u64,
        timeout: Duration,
    ) -> ToolkitResult<Option<ScanoutFrame>>;

    fn current_cursor(&self) -> Option<HardwareCursorPlane>;

    fn release_frame(
        &self,
        _sequence: u64,
        _release_fence: Option<ExplicitSyncFence>,
    ) -> ToolkitResult<()> {
        Ok(())
    }
}

/// Consumer-to-producer input injection contract (keyboard, pointer, relative capture, tablet).
pub trait InputSink: Send + Sync {
    fn send_input(&self, event: RemoteInputEvent) -> ToolkitResult<()>;
}

struct InProcessState {
    latest: Option<ScanoutFrame>,
    cursor: Option<HardwareCursorPlane>,
    input_queue: VecDeque<RemoteInputEvent>,
    released: Vec<(u64, Option<ExplicitSyncFence>)>,
}

/// Thread-safe in-process ScanoutSource + InputSink hub for embedded producers and tests.
pub struct InProcessScanoutHub {
    name: String,
    state: Mutex<InProcessState>,
    frame_cv: Condvar,
}

impl InProcessScanoutHub {
    pub fn new(name: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            state: Mutex::new(InProcessState {
                latest: None,
                cursor: None,
                input_queue: VecDeque::new(),
                released: Vec::new(),
            }),
            frame_cv: Condvar::new(),
        })
    }

    pub fn publish_frame(&self, frame: ScanoutFrame) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cursor) = frame.cursor.clone() {
            guard.cursor = Some(cursor);
        }
        guard.latest = Some(frame);
        self.frame_cv.notify_all();
    }

    pub fn publish_cursor(&self, cursor: HardwareCursorPlane) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.cursor = Some(cursor);
    }

    pub fn drain_input_events(&self) -> Vec<RemoteInputEvent> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.input_queue.drain(..).collect()
    }

    pub fn released_frames(&self) -> Vec<u64> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .released
            .iter()
            .map(|(seq, _)| *seq)
            .collect()
    }
}

impl ScanoutSource for InProcessScanoutHub {
    fn source_name(&self) -> &str {
        &self.name
    }

    fn current_scanout(&self) -> ToolkitResult<Option<ScanoutFrame>> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest
            .clone())
    }

    fn wait_next_frame(
        &self,
        last_sequence: u64,
        timeout: Duration,
    ) -> ToolkitResult<Option<ScanoutFrame>> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(frame) = &guard.latest
                && frame.sequence > last_sequence
            {
                return Ok(Some(frame.clone()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let (next_guard, wait_res) = self
                .frame_cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
            if wait_res.timed_out() {
                return Ok(guard
                    .latest
                    .as_ref()
                    .filter(|f| f.sequence > last_sequence)
                    .cloned());
            }
        }
    }

    fn current_cursor(&self) -> Option<HardwareCursorPlane> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cursor
            .clone()
    }

    fn release_frame(
        &self,
        sequence: u64,
        release_fence: Option<ExplicitSyncFence>,
    ) -> ToolkitResult<()> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .released
            .push((sequence, release_fence));
        Ok(())
    }
}

impl InputSink for InProcessScanoutHub {
    fn send_input(&self, event: RemoteInputEvent) -> ToolkitResult<()> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .input_queue
            .push_back(event);
        Ok(())
    }
}
