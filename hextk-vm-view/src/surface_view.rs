//! Module: hextk_vm_view.surface_view
//! Purpose: Zero-copy RemoteSurfaceView (VmSurfaceView) HexTk widget built over DmabufSurface.
//! Created: 2026-12-25
//! Architecture: Bridges ScanoutSource + InputSink with HexTk's DmabufSurface, Wayland direct
//! wl_subsurface scanout (zwp_linux_dmabuf_v1 + wp_viewporter), and X11 DRI3/EGLImage import.

#![deny(unsafe_code)]

use crate::dnd_bridge::SurfaceDndBridge;
use crate::input_capture::{CursorLatencySample, InputCaptureController};
use crate::scanout::{HardwareCursorPlane, InputSink, ScanoutFrame, ScanoutSource};
use crate::wayland_dmabuf::{WaylandDirectScanoutTrace, WaylandSubsurfacePresenter};
use crate::x11_egl_import::{X11Dri3EglImporter, X11ImportStats};
use hex_toolkit::dmabuf::{DmabufContentFit, DmabufSurface};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::WidgetObject;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{ShareDirection, TransferSession};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanoutBackendMode {
    WaylandDirectSubsurface,
    X11Dri3Egl,
    HexTkDmabufSurface,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PresentSummary {
    pub backend: ScanoutBackendMode,
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub zero_copy_direct_scanout: bool,
    pub vram_blits: u64,
}

struct RemoteSurfaceViewInner {
    surface: DmabufSurface,
    backend_mode: Cell<ScanoutBackendMode>,
    wayland: WaylandSubsurfacePresenter,
    x11: X11Dri3EglImporter,
    capture: InputCaptureController,
    source: RefCell<Option<Arc<dyn ScanoutSource>>>,
    dnd_bridge: RefCell<Option<SurfaceDndBridge>>,
    transfer_session: RefCell<Option<TransferSession>>,
    last_sequence: Cell<u64>,
    logical_width: Cell<u32>,
    logical_height: Cell<u32>,
    scale_milli: Cell<u32>,
}

/// Zero-copy remote display surface widget owning a HexTk DmabufSurface, direct scanout presenter,
/// fractional scaling viewport, hardware cursor plane, and pointer-capture controller.
#[derive(Clone)]
pub struct RemoteSurfaceView(Rc<RemoteSurfaceViewInner>);

/// Ergonomic alias for VM viewer applications.
pub type VmSurfaceView = RemoteSurfaceView;

impl WidgetObject for RemoteSurfaceView {
    fn widget_state(&self) -> WidgetState {
        self.0.surface.widget()
    }
}

impl Default for RemoteSurfaceView {
    fn default() -> Self {
        Self::new(ScanoutBackendMode::WaylandDirectSubsurface)
    }
}

impl RemoteSurfaceView {
    pub fn new(backend_mode: ScanoutBackendMode) -> Self {
        let surface = DmabufSurface::new();
        surface.set_content_fit(DmabufContentFit::Contain);
        Self(Rc::new(RemoteSurfaceViewInner {
            surface,
            backend_mode: Cell::new(backend_mode),
            wayland: WaylandSubsurfacePresenter::new(10, 11, 12),
            x11: X11Dri3EglImporter::new(true),
            capture: InputCaptureController::new(None),
            source: RefCell::new(None),
            dnd_bridge: RefCell::new(None),
            transfer_session: RefCell::new(None),
            last_sequence: Cell::new(0),
            logical_width: Cell::new(1920),
            logical_height: Cell::new(1080),
            scale_milli: Cell::new(1000),
        }))
    }

    pub fn for_wayland() -> Self {
        Self::new(ScanoutBackendMode::WaylandDirectSubsurface)
    }

    pub fn for_x11() -> Self {
        Self::new(ScanoutBackendMode::X11Dri3Egl)
    }

    pub fn widget(&self) -> WidgetState {
        self.0.surface.widget()
    }

    pub fn dmabuf_surface(&self) -> &DmabufSurface {
        &self.0.surface
    }

    pub fn backend_mode(&self) -> ScanoutBackendMode {
        self.0.backend_mode.get()
    }

    pub fn capture(&self) -> &InputCaptureController {
        &self.0.capture
    }

    pub fn wayland_presenter(&self) -> &WaylandSubsurfacePresenter {
        &self.0.wayland
    }

    pub fn wayland_trace(&self) -> WaylandDirectScanoutTrace {
        self.0.wayland.trace()
    }

    pub fn x11_stats(&self) -> X11ImportStats {
        self.0.x11.stats()
    }

    pub fn set_content_fit(&self, fit: DmabufContentFit) {
        self.0.surface.set_content_fit(fit);
    }

    pub fn set_require_zero_copy(&self, require: bool) {
        self.0.surface.set_require_zero_copy(require);
    }

    pub fn set_scanout_source(&self, source: Option<Arc<dyn ScanoutSource>>) {
        *self.0.source.borrow_mut() = source;
    }

    pub fn set_input_sink(&self, sink: Option<Arc<dyn InputSink>>) {
        self.0.capture.set_input_sink(sink);
    }

    pub fn set_dnd_bridge(&self, bridge: Option<SurfaceDndBridge>) {
        if let Some(ref b) = bridge
            && self.0.transfer_session.borrow().is_none()
        {
            *self.0.transfer_session.borrow_mut() = Some(b.session().clone());
        }
        *self.0.dnd_bridge.borrow_mut() = bridge;
    }

    pub fn dnd_bridge(&self) -> Option<SurfaceDndBridge> {
        self.0.dnd_bridge.borrow().clone()
    }

    pub fn set_transfer_session(&self, session: Option<TransferSession>) {
        *self.0.transfer_session.borrow_mut() = session;
    }

    pub fn transfer_session(&self) -> Option<TransferSession> {
        self.0
            .transfer_session
            .borrow()
            .clone()
            .or_else(|| self.0.dnd_bridge.borrow().as_ref().map(|b| b.session().clone()))
    }

    pub fn set_clipboard_sharing_enabled(&self, enabled: bool) -> bool {
        let Some(session) = self.transfer_session() else {
            return false;
        };
        session.set_clipboard_enabled(enabled);
        true
    }

    pub fn toggle_clipboard_sharing(&self) -> Option<bool> {
        Some(self.transfer_session()?.toggle_clipboard())
    }

    pub fn is_clipboard_sharing_enabled(&self) -> bool {
        self.transfer_session()
            .is_some_and(|s| s.clipboard_sharing_enabled())
    }

    pub fn set_clipboard_sharing_direction(&self, direction: ShareDirection) -> bool {
        let Some(session) = self.transfer_session() else {
            return false;
        };
        session.set_clipboard(direction);
        true
    }

    pub fn clipboard_sharing_direction(&self) -> ShareDirection {
        self.transfer_session()
            .map_or(ShareDirection::Disabled, |s| s.clipboard_direction())
    }

    /// Configures logical viewport size and fractional display scale (1000 = 100%, 1500 = 150%, 2000 = 200%).
    pub fn set_viewport_geometry(&self, logical_w: u32, logical_h: u32, scale_milli: u32) {
        let lw = logical_w.max(1);
        let lh = logical_h.max(1);
        let sm = scale_milli.clamp(1000, 4000);
        self.0.logical_width.set(lw);
        self.0.logical_height.set(lh);
        self.0.scale_milli.set(sm);
        let (gw, gh) = self
            .0
            .surface
            .frame()
            .map_or((lw, lh), |f| (f.width(), f.height()));
        self.0.capture.update_geometry(lw, lh, gw, gh, sm);
    }

    pub fn fractional_scale_milli(&self) -> u32 {
        self.0.scale_milli.get()
    }

    pub fn last_presented_sequence(&self) -> u64 {
        self.0.last_sequence.get()
    }

    /// Updates the hardware cursor plane directly (decoupled from scanout frame cadence).
    pub fn apply_cursor_update(&self, cursor: HardwareCursorPlane) -> CursorLatencySample {
        if self.0.backend_mode.get() == ScanoutBackendMode::WaylandDirectSubsurface {
            self.0.wayland.update_cursor(&cursor);
        }
        self.0.capture.apply_hardware_cursor(cursor)
    }

    /// Pulls the latest scanout frame from the bound ScanoutSource and presents it zero-copy.
    pub fn poll_and_present(&self, timeout: Duration) -> ToolkitResult<Option<PresentSummary>> {
        let source = self.0.source.borrow().clone().ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Render,
                ErrorKind::Unavailable,
                "remote surface view: no ScanoutSource bound",
            )
        })?;
        let last = self.0.last_sequence.get();
        let next = if timeout.is_zero() {
            source.current_scanout()?.filter(|f| f.sequence > last)
        } else {
            source.wait_next_frame(last, timeout)?
        };
        if let Some(cursor) = source.current_cursor() {
            let need_update = self
                .0
                .capture
                .current_cursor()
                .is_none_or(|c| c.generation != cursor.generation || c.x != cursor.x || c.y != cursor.y);
            if need_update {
                self.apply_cursor_update(cursor);
            }
        }
        let Some(scanout) = next else {
            return Ok(None);
        };
        let summary = self.present_scanout(&scanout)?;
        if last != 0 {
            let _ = source.release_frame(last, None);
        }
        Ok(Some(summary))
    }

    /// Presents one ScanoutFrame zero-copy onto the active Wayland or X11 backend + DmabufSurface.
    pub fn present_scanout(&self, scanout: &ScanoutFrame) -> ToolkitResult<PresentSummary> {
        let lw = self.0.logical_width.get();
        let lh = self.0.logical_height.get();
        let sm = self.0.scale_milli.get();
        let bw = scanout.frame.width();
        let bh = scanout.frame.height();

        self.0.capture.update_geometry(lw, lh, bw, bh, sm);
        if let Some(cursor) = &scanout.cursor {
            self.apply_cursor_update(cursor.clone());
        }

        let mode = self.0.backend_mode.get();
        let (direct_scanout, vram_blits) = match mode {
            ScanoutBackendMode::WaylandDirectSubsurface => {
                self.0.wayland.present_direct_scanout(scanout, lw, lh, sm)?;
                (true, self.0.wayland.trace().vram_blits)
            }
            ScanoutBackendMode::X11Dri3Egl => {
                self.0.x11.import_scanout(scanout)?;
                (true, self.0.x11.stats().vram_blits)
            }
            ScanoutBackendMode::HexTkDmabufSurface => (false, 0),
        };

        self.0.surface.set_frame(Some(scanout.frame.clone()));
        self.0.last_sequence.set(scanout.sequence);

        Ok(PresentSummary {
            backend: mode,
            sequence: scanout.sequence,
            width: bw,
            height: bh,
            zero_copy_direct_scanout: direct_scanout,
            vram_blits,
        })
    }
}
