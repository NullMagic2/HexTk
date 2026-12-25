//! Module: hextk_vm_view.input_capture
//! Purpose: Wayland relative-pointer/pointer-constraints capture, fractional coordinate mapping, and cursor state.
//! Created: 2026-12-25
//! Architecture: Translates widget-local pointer/key/tablet events into RemoteInputEvent streams
//! with configurable escape combos, sub-frame hardware cursor tracking, and button-serial capture.

#![deny(unsafe_code)]

use crate::scanout::{HardwareCursorPlane, InputSink, RemoteInputEvent};
use hex_toolkit::ToolkitResult;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ZWP_RELATIVE_POINTER_MANAGER_V1: &str = "zwp_relative_pointer_manager_v1";
pub const ZWP_POINTER_CONSTRAINTS_V1: &str = "zwp_pointer_constraints_v1";
pub const WL_POINTER_SET_CURSOR_OPCODE: u16 = 0;
pub const ZWP_RELATIVE_POINTER_MGR_GET_OPCODE: u16 = 1;
pub const ZWP_POINTER_CONSTRAINTS_LOCK_OPCODE: u16 = 1;
pub const ZWP_POINTER_CONSTRAINTS_CONFINE_OPCODE: u16 = 2;

/// Linux evdev scancodes for default Ctrl + Alt pointer-grab release combo.
pub const KEY_LEFTCTRL: u32 = 29;
pub const KEY_LEFTALT: u32 = 56;
pub const KEY_RIGHTCTRL: u32 = 97;
pub const KEY_RIGHTALT: u32 = 100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerCaptureMode {
    Released,
    Locked { hint_x: i32, hint_y: i32 },
    Confined { x: i32, y: i32, width: u32, height: u32 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EscapeCombo {
    pub primary_keys: Vec<u32>,
    pub secondary_keys: Vec<u32>,
}

impl Default for EscapeCombo {
    fn default() -> Self {
        Self {
            primary_keys: vec![KEY_LEFTCTRL, KEY_RIGHTCTRL],
            secondary_keys: vec![KEY_LEFTALT, KEY_RIGHTALT],
        }
    }
}

impl EscapeCombo {
    pub fn is_triggered(&self, pressed: &HashSet<u32>) -> bool {
        let p = self.primary_keys.iter().any(|k| pressed.contains(k));
        let s = self.secondary_keys.iter().any(|k| pressed.contains(k));
        p && s
    }
}

/// Encodes Wayland zwp_pointer_constraints_v1.lock_pointer wire request payload.
pub fn encode_wl_lock_pointer(
    constraints_id: u32,
    new_locked_id: u32,
    surface_id: u32,
    pointer_id: u32,
    region_id: u32,
    lifetime: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(20);
    payload.extend_from_slice(&new_locked_id.to_ne_bytes());
    payload.extend_from_slice(&surface_id.to_ne_bytes());
    payload.extend_from_slice(&pointer_id.to_ne_bytes());
    payload.extend_from_slice(&region_id.to_ne_bytes());
    payload.extend_from_slice(&lifetime.to_ne_bytes());
    encode_wl_frame(constraints_id, ZWP_POINTER_CONSTRAINTS_LOCK_OPCODE, &payload)
}

/// Encodes Wayland zwp_relative_pointer_manager_v1.get_relative_pointer wire request payload.
pub fn encode_wl_get_relative_pointer(
    mgr_id: u32,
    new_rel_id: u32,
    pointer_id: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(8);
    payload.extend_from_slice(&new_rel_id.to_ne_bytes());
    payload.extend_from_slice(&pointer_id.to_ne_bytes());
    encode_wl_frame(mgr_id, ZWP_RELATIVE_POINTER_MGR_GET_OPCODE, &payload)
}

/// Encodes Wayland wl_pointer.set_cursor wire request payload.
pub fn encode_wl_set_cursor(
    pointer_id: u32,
    serial: u32,
    cursor_surface_id: u32,
    hotspot_x: i32,
    hotspot_y: i32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend_from_slice(&serial.to_ne_bytes());
    payload.extend_from_slice(&cursor_surface_id.to_ne_bytes());
    payload.extend_from_slice(&hotspot_x.to_ne_bytes());
    payload.extend_from_slice(&hotspot_y.to_ne_bytes());
    encode_wl_frame(pointer_id, WL_POINTER_SET_CURSOR_OPCODE, &payload)
}

fn encode_wl_frame(object_id: u32, opcode: u16, payload: &[u8]) -> Vec<u8> {
    let total = (8 + payload.len()) as u16;
    let mut out = Vec::with_capacity(usize::from(total));
    out.extend_from_slice(&object_id.to_ne_bytes());
    let word2 = (u32::from(total) << 16) | u32::from(opcode);
    out.extend_from_slice(&word2.to_ne_bytes());
    out.extend_from_slice(payload);
    out
}

#[derive(Clone, Copy, Debug)]
pub struct CursorLatencySample {
    pub generation: u64,
    pub apply_duration: Duration,
}

struct CaptureState {
    mode: PointerCaptureMode,
    escape_combo: EscapeCombo,
    pressed_keys: HashSet<u32>,
    cursor: Option<HardwareCursorPlane>,
    last_cursor_latency: Option<CursorLatencySample>,
    scale_milli: u32,
    logical_width: u32,
    logical_height: u32,
    guest_width: u32,
    guest_height: u32,
}

/// Manages pointer lock/confinement, relative pointer forwarding, escape combo, and cursor plane.
#[derive(Clone)]
pub struct InputCaptureController {
    sink: Arc<Mutex<Option<Arc<dyn InputSink>>>>,
    last_button_serial: Arc<AtomicU32>,
    state: Arc<Mutex<CaptureState>>,
}

impl Default for InputCaptureController {
    fn default() -> Self {
        Self::new(None)
    }
}

impl InputCaptureController {
    pub fn new(sink: Option<Arc<dyn InputSink>>) -> Self {
        Self {
            sink: Arc::new(Mutex::new(sink)),
            last_button_serial: Arc::new(AtomicU32::new(0)),
            state: Arc::new(Mutex::new(CaptureState {
                mode: PointerCaptureMode::Released,
                escape_combo: EscapeCombo::default(),
                pressed_keys: HashSet::new(),
                cursor: None,
                last_cursor_latency: None,
                scale_milli: 1000,
                logical_width: 1,
                logical_height: 1,
                guest_width: 1,
                guest_height: 1,
            })),
        }
    }

    pub fn set_input_sink(&self, sink: Option<Arc<dyn InputSink>>) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = sink;
    }

    pub fn set_escape_combo(&self, combo: EscapeCombo) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .escape_combo = combo;
    }

    pub fn update_geometry(
        &self,
        logical_width: u32,
        logical_height: u32,
        guest_width: u32,
        guest_height: u32,
        scale_milli: u32,
    ) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.logical_width = logical_width.max(1);
        st.logical_height = logical_height.max(1);
        st.guest_width = guest_width.max(1);
        st.guest_height = guest_height.max(1);
        st.scale_milli = scale_milli.clamp(1000, 4000);
    }

    pub fn mode(&self) -> PointerCaptureMode {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).mode
    }

    pub fn lock_pointer(&self, hint_x: i32, hint_y: i32) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).mode =
            PointerCaptureMode::Locked { hint_x, hint_y };
    }

    pub fn confine_pointer(&self, x: i32, y: i32, width: u32, height: u32) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).mode = PointerCaptureMode::Confined {
            x,
            y,
            width,
            height,
        };
    }

    pub fn release_pointer(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.mode = PointerCaptureMode::Released;
        st.pressed_keys.clear();
    }

    pub fn last_button_serial(&self) -> u32 {
        self.last_button_serial.load(Ordering::Acquire)
    }

    /// Maps logical surface coordinates (at 100%-200% fractional scaling) into exact guest pixel coordinates.
    pub fn map_logical_to_guest(&self, lx: f64, ly: f64) -> (f64, f64) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let gx = (lx / f64::from(st.logical_width)) * f64::from(st.guest_width);
        let gy = (ly / f64::from(st.logical_height)) * f64::from(st.guest_height);
        (
            gx.clamp(0.0, f64::from(st.guest_width)),
            gy.clamp(0.0, f64::from(st.guest_height)),
        )
    }

    /// Applies a hardware cursor update immediately (sub-frame latency, decoupled from scanout).
    pub fn apply_hardware_cursor(&self, cursor: HardwareCursorPlane) -> CursorLatencySample {
        let t0 = Instant::now();
        let generation = cursor.generation;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.cursor = Some(cursor);
        let sample = CursorLatencySample {
            generation,
            apply_duration: t0.elapsed(),
        };
        st.last_cursor_latency = Some(sample);
        sample
    }

    pub fn current_cursor(&self) -> Option<HardwareCursorPlane> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cursor
            .clone()
    }

    pub fn last_cursor_latency(&self) -> Option<CursorLatencySample> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_cursor_latency
    }

    pub fn on_key(&self, scancode: u32, pressed: bool, timestamp_ms: u32) -> ToolkitResult<bool> {
        let released_by_escape = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if pressed {
                st.pressed_keys.insert(scancode);
            } else {
                st.pressed_keys.remove(&scancode);
            }
            if st.mode != PointerCaptureMode::Released && st.escape_combo.is_triggered(&st.pressed_keys)
            {
                st.mode = PointerCaptureMode::Released;
                true
            } else {
                false
            }
        };
        if released_by_escape {
            return Ok(true);
        }
        self.emit(RemoteInputEvent::Key {
            scancode,
            pressed,
            timestamp_ms,
        })?;
        Ok(false)
    }

    pub fn on_pointer_motion(
        &self,
        lx: f64,
        ly: f64,
        dx: f64,
        dy: f64,
        timestamp_ms: u32,
    ) -> ToolkitResult<()> {
        let mode = self.mode();
        match mode {
            PointerCaptureMode::Locked { .. } => self.emit(RemoteInputEvent::PointerRelative {
                dx,
                dy,
                timestamp_ms,
            }),
            PointerCaptureMode::Released | PointerCaptureMode::Confined { .. } => {
                let (gx, gy) = self.map_logical_to_guest(lx, ly);
                self.emit(RemoteInputEvent::PointerAbsolute {
                    x: gx,
                    y: gy,
                    timestamp_ms,
                })
            }
        }
    }

    pub fn on_pointer_button(
        &self,
        button: u32,
        pressed: bool,
        serial: u32,
        timestamp_ms: u32,
    ) -> ToolkitResult<()> {
        if pressed && serial != 0 {
            self.last_button_serial.store(serial, Ordering::Release);
        }
        self.emit(RemoteInputEvent::PointerButton {
            button,
            pressed,
            timestamp_ms,
        })
    }

    pub fn on_pointer_scroll(&self, dx: f64, dy: f64, timestamp_ms: u32) -> ToolkitResult<()> {
        self.emit(RemoteInputEvent::PointerScroll {
            dx,
            dy,
            timestamp_ms,
        })
    }

    pub fn request_guest_resize(
        &self,
        width: u32,
        height: u32,
        scale_milli: u32,
    ) -> ToolkitResult<()> {
        self.emit(RemoteInputEvent::ResizeRequest {
            width,
            height,
            scale_milli,
        })
    }

    fn emit(&self, ev: RemoteInputEvent) -> ToolkitResult<()> {
        let sink = self.sink.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(sink) = sink {
            sink.send_input(ev)?;
        }
        Ok(())
    }
}
