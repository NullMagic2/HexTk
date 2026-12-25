//! Module: hextk_vm_view
//! Purpose: Hypervisor-agnostic DMABUF ScanoutSource, InputSink, explicit sync, and SCM_RIGHTS IPC.
//! Created: 2026-12-25
//! Architecture: Decouples headless display producers (VMs, containers, nested compositors) from
//! HexTk viewer surfaces via zero-copy DMA-BUF FD passing and stateless crash/restart reconnect.

#![deny(unsafe_code)]

pub mod dnd_bridge;
pub mod input_capture;
pub mod ipc;
pub mod scanout;
pub mod surface_view;
pub mod sync_fence;
pub mod wayland_dmabuf;
pub mod x11_egl_import;

pub use dnd_bridge::{
    DndDropFeedback, DndProtocolKind, DropStreamOpener, IncomingDragEnter, IncomingDragMotion,
    IncomingDropOutcome, IncomingMimeDrop, IncomingMimeDropHandler, MemoryDndBackend,
    NativeSurfaceHandle, OutboundDragDescriptor, OutboundDragGhost, OutboundDragPayload,
    OutboundDragRequest, OutboundDragResult, SurfaceDndBackend, SurfaceDndBridge,
    WaylandDndWireOp, XdndActionAtoms, XdndV5Message, decode_preferred_wayland_action,
    encode_preferred_wayland_action,
};
pub use input_capture::{
    CursorLatencySample, EscapeCombo, InputCaptureController, KEY_LEFTALT, KEY_LEFTCTRL,
    KEY_RIGHTALT, KEY_RIGHTCTRL, PointerCaptureMode, ZWP_POINTER_CONSTRAINTS_V1,
    ZWP_RELATIVE_POINTER_MANAGER_V1, encode_wl_get_relative_pointer, encode_wl_lock_pointer,
    encode_wl_set_cursor,
};
pub use ipc::{DisplayIpcClient, DisplayIpcServer, IPC_MAGIC, IPC_VERSION};
pub use scanout::{
    DamageRect, HardwareCursorPlane, InProcessScanoutHub, InputSink, RemoteInputEvent,
    ScanoutFrame, ScanoutSource,
};
pub use surface_view::{PresentSummary, RemoteSurfaceView, ScanoutBackendMode, VmSurfaceView};
pub use sync_fence::{ExplicitSyncFence, SyncFenceKind};
pub use wayland_dmabuf::{
    FractionalViewport, WP_LINUX_DRM_SYNCOBJ_MANAGER_V1, WP_VIEWPORTER_INTERFACE,
    WaylandDirectScanoutTrace, WaylandScanoutOp, WaylandSubsurfacePresenter,
    ZWP_LINUX_DMABUF_V1_INTERFACE, encode_wl_surface_damage_buffer,
    encode_wp_viewport_set_destination,
};
pub use x11_egl_import::{
    ImportedX11EglImage, X11Dri3EglImporter, X11ImportStats, build_egl_dmabuf_attribs,
};
