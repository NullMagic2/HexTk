//! Module: hextk_vm_view.dnd_bridge
//! Purpose: Native wl_surface and XDND v5 bidirectional drag-and-drop bridge for viewer surfaces.
//! Created: 2026-12-25
//! Architecture: Binds a viewer surface handle and button-press serial to TransferSession,
//! TransferPortal, and XdgPortalTransport with live policy gating and zero eager payload copies.

#![deny(unsafe_code)]

use hex_toolkit::gdk_drag::{
    GdkDragAction, GdkDragActions, gdk_actions_to_wayland, wayland_action_to_gdk,
};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{
    ClipboardOffer, HostStreamOpen, LazyHostRangeReader, MIME_GNOME_COPIED_FILES, MIME_IMAGE_PNG,
    MIME_TEXT_HTML, MIME_TEXT_PLAIN, MIME_TEXT_PLAIN_UTF8, MIME_TEXT_URI_LIST, MIME_UTF8_STRING,
    MIME_XDG_FILE_TRANSFER, OfferEpoch, PolicyChangeEvent, PortalFileOffer, RemoteStreamSource,
    ShareChannel, TransferDirection, TransferHandle, TransferManifest, TransferPortal,
    TransferSession, XdgPortalTransport, XdgTransferKey, export_host_file_offer_to_session,
};
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const WL_DATA_DEVICE_INTERFACE: &str = "wl_data_device";
pub const WL_DATA_DEVICE_START_DRAG_OPCODE: u16 = 0;
pub const WL_DATA_DEVICE_EVENT_ENTER: u16 = 1;
pub const WL_DATA_DEVICE_EVENT_LEAVE: u16 = 2;
pub const WL_DATA_DEVICE_EVENT_MOTION: u16 = 3;
pub const WL_DATA_DEVICE_EVENT_DROP: u16 = 4;

pub const WL_DATA_OFFER_ACCEPT_OPCODE: u16 = 0;
pub const WL_DATA_OFFER_RECEIVE_OPCODE: u16 = 1;
pub const WL_DATA_OFFER_FINISH_OPCODE: u16 = 3;
pub const WL_DATA_OFFER_SET_ACTIONS_OPCODE: u16 = 4;

pub const WL_DATA_SOURCE_OFFER_OPCODE: u16 = 0;
pub const WL_DATA_SOURCE_DESTROY_OPCODE: u16 = 1;
pub const WL_DATA_SOURCE_SET_ACTIONS_OPCODE: u16 = 2;

pub const XDND_PROTOCOL_VERSION: u32 = 5;
pub const XDND_VERSION_SHIFT: u32 = 24;
pub const XDND_MORE_TARGETS_BIT: u32 = 1;
pub const XDND_STATUS_ACCEPT_BIT: u32 = 1;
pub const XDND_STATUS_WANTS_POSITION_BIT: u32 = 2;
pub const XDND_FINISHED_ACCEPT_BIT: u32 = 1;
pub const XDND_COORDINATE_SHIFT: u32 = 16;
pub const XDND_INLINE_TARGET_SLOTS: usize = 3;
pub const XDND_CLIENT_MESSAGE_WORDS: usize = 5;

pub const XDND_MSG_ENTER: &str = "XdndEnter";
pub const XDND_MSG_POSITION: &str = "XdndPosition";
pub const XDND_MSG_STATUS: &str = "XdndStatus";
pub const XDND_MSG_LEAVE: &str = "XdndLeave";
pub const XDND_MSG_DROP: &str = "XdndDrop";
pub const XDND_MSG_FINISHED: &str = "XdndFinished";

pub const MAX_GHOST_DIMENSION: u32 = 4096;

const RGBA8_BYTES_PER_PIXEL: usize = 4;
const MAX_FILE_OFFER_METADATA_BYTES: usize = 2 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 16 * 1024;

const DEFAULT_XDND_ATOM_COPY: u32 = 0x1001;
const DEFAULT_XDND_ATOM_MOVE: u32 = 0x1002;
const DEFAULT_XDND_ATOM_LINK: u32 = 0x1003;
const DEFAULT_XDND_ATOM_ASK: u32 = 0x1004;
const DEFAULT_XDND_ATOM_PRIVATE: u32 = 0x1005;

const PREFERRED_NON_FILE_MIMES: [&str; 5] = [
    MIME_IMAGE_PNG,
    MIME_TEXT_HTML,
    MIME_TEXT_PLAIN_UTF8,
    MIME_TEXT_PLAIN,
    MIME_UTF8_STRING,
];

const ACTION_FALLBACK_ORDER: [GdkDragAction; 5] = [
    GdkDragAction::Copy,
    GdkDragAction::Move,
    GdkDragAction::Link,
    GdkDragAction::Ask,
    GdkDragAction::Private,
];

fn err(domain: ErrorDomain, kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(domain, kind, msg)
}

fn lock_mutex<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// Native windowing drag-and-drop protocol spoken by a viewer surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DndProtocolKind {
    WaylandDataDevice,
    X11XdndV5,
}

/// Native surface identifier bound to a SurfaceDndBridge instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum NativeSurfaceHandle {
    WaylandSurface { wl_surface_id: u32 },
    X11Window { window_id: u32 },
}

impl NativeSurfaceHandle {
    pub const fn protocol(self) -> DndProtocolKind {
        match self {
            Self::WaylandSurface { .. } => DndProtocolKind::WaylandDataDevice,
            Self::X11Window { .. } => DndProtocolKind::X11XdndV5,
        }
    }

    pub const fn raw_id(self) -> u32 {
        match self {
            Self::WaylandSurface { wl_surface_id } => wl_surface_id,
            Self::X11Window { window_id } => window_id,
        }
    }
}

/// Atom IDs for XDND v5 action negotiation; defaults provide deterministic headless IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XdndActionAtoms {
    pub copy: u32,
    pub move_action: u32,
    pub link: u32,
    pub ask: u32,
    pub private: u32,
}

impl Default for XdndActionAtoms {
    fn default() -> Self {
        Self {
            copy: DEFAULT_XDND_ATOM_COPY,
            move_action: DEFAULT_XDND_ATOM_MOVE,
            link: DEFAULT_XDND_ATOM_LINK,
            ask: DEFAULT_XDND_ATOM_ASK,
            private: DEFAULT_XDND_ATOM_PRIVATE,
        }
    }
}

impl XdndActionAtoms {
    pub const fn atom_for(self, action: Option<GdkDragAction>) -> u32 {
        match action {
            Some(GdkDragAction::Copy) => self.copy,
            Some(GdkDragAction::Move) => self.move_action,
            Some(GdkDragAction::Link) => self.link,
            Some(GdkDragAction::Ask) => self.ask,
            Some(GdkDragAction::Private) => self.private,
            None => 0,
        }
    }

    pub const fn action_from(self, atom: u32) -> Option<GdkDragAction> {
        if atom == 0 {
            None
        } else if atom == self.copy {
            Some(GdkDragAction::Copy)
        } else if atom == self.move_action {
            Some(GdkDragAction::Move)
        } else if atom == self.link {
            Some(GdkDragAction::Link)
        } else if atom == self.ask {
            Some(GdkDragAction::Ask)
        } else if atom == self.private {
            Some(GdkDragAction::Private)
        } else {
            None
        }
    }
}

/// Encodes one optional preferred GdkDragAction into a single Wayland dnd_action bit.
pub fn encode_preferred_wayland_action(action: Option<GdkDragAction>) -> u32 {
    action.map_or(0, |a| gdk_actions_to_wayland(GdkDragActions::new([a])))
}

/// Decodes a single Wayland dnd_action bit into an optional GdkDragAction.
pub fn decode_preferred_wayland_action(bit: u32) -> Option<GdkDragAction> {
    wayland_action_to_gdk(bit)
}

/// Structured wl_data_device, wl_data_offer, and wl_data_source wire operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WaylandDndWireOp {
    DataOfferAccept {
        serial: u32,
        mime: Option<String>,
    },
    DataOfferSetActions {
        dnd_actions: u32,
        preferred_action: u32,
    },
    DataOfferReceive {
        mime: String,
    },
    DataOfferFinish,
    DataDeviceStartDrag {
        source_surface_id: u32,
        icon_surface_id: Option<u32>,
        serial: u32,
        mimes: Vec<String>,
        dnd_actions: u32,
    },
    DataSourceCancel {
        drag_id: u64,
        serial: u32,
    },
}

impl WaylandDndWireOp {
    pub const fn opcode(&self) -> u16 {
        match self {
            Self::DataOfferAccept { .. } => WL_DATA_OFFER_ACCEPT_OPCODE,
            Self::DataOfferSetActions { .. } => WL_DATA_OFFER_SET_ACTIONS_OPCODE,
            Self::DataOfferReceive { .. } => WL_DATA_OFFER_RECEIVE_OPCODE,
            Self::DataOfferFinish => WL_DATA_OFFER_FINISH_OPCODE,
            Self::DataDeviceStartDrag { .. } => WL_DATA_DEVICE_START_DRAG_OPCODE,
            Self::DataSourceCancel { .. } => WL_DATA_SOURCE_DESTROY_OPCODE,
        }
    }
}

/// XDND v5 X11 ClientMessage representations with lossless 5-word wire encoding and decoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XdndV5Message {
    Enter {
        source_window: u32,
        version: u32,
        more_than_three_types: bool,
        inline_type_atoms: [u32; XDND_INLINE_TARGET_SLOTS],
    },
    Position {
        source_window: u32,
        root_x: i16,
        root_y: i16,
        timestamp: u32,
        action_atom: u32,
    },
    Status {
        target_window: u32,
        accepted: bool,
        wants_position: bool,
        rect_x: i16,
        rect_y: i16,
        rect_width: u16,
        rect_height: u16,
        action_atom: u32,
    },
    Leave {
        source_window: u32,
    },
    Drop {
        source_window: u32,
        timestamp: u32,
    },
    Finished {
        target_window: u32,
        accepted: bool,
        action_atom: u32,
    },
}

impl XdndV5Message {
    pub const fn message_type_name(&self) -> &'static str {
        match self {
            Self::Enter { .. } => XDND_MSG_ENTER,
            Self::Position { .. } => XDND_MSG_POSITION,
            Self::Status { .. } => XDND_MSG_STATUS,
            Self::Leave { .. } => XDND_MSG_LEAVE,
            Self::Drop { .. } => XDND_MSG_DROP,
            Self::Finished { .. } => XDND_MSG_FINISHED,
        }
    }

    pub const fn to_client_message_words(&self) -> [u32; XDND_CLIENT_MESSAGE_WORDS] {
        match *self {
            Self::Enter {
                source_window,
                version,
                more_than_three_types,
                inline_type_atoms,
            } => {
                let flags = (version << XDND_VERSION_SHIFT)
                    | if more_than_three_types {
                        XDND_MORE_TARGETS_BIT
                    } else {
                        0
                    };
                [
                    source_window,
                    flags,
                    inline_type_atoms[0],
                    inline_type_atoms[1],
                    inline_type_atoms[2],
                ]
            }
            Self::Position {
                source_window,
                root_x,
                root_y,
                timestamp,
                action_atom,
            } => {
                let packed_pos =
                    ((root_x as u16 as u32) << XDND_COORDINATE_SHIFT) | (root_y as u16 as u32);
                [source_window, 0, packed_pos, timestamp, action_atom]
            }
            Self::Status {
                target_window,
                accepted,
                wants_position,
                rect_x,
                rect_y,
                rect_width,
                rect_height,
                action_atom,
            } => {
                let flags = (if accepted { XDND_STATUS_ACCEPT_BIT } else { 0 })
                    | (if wants_position {
                        XDND_STATUS_WANTS_POSITION_BIT
                    } else {
                        0
                    });
                let packed_xy =
                    ((rect_x as u16 as u32) << XDND_COORDINATE_SHIFT) | (rect_y as u16 as u32);
                let packed_wh =
                    ((rect_width as u32) << XDND_COORDINATE_SHIFT) | (rect_height as u32);
                [target_window, flags, packed_xy, packed_wh, action_atom]
            }
            Self::Leave { source_window } => [source_window, 0, 0, 0, 0],
            Self::Drop {
                source_window,
                timestamp,
            } => [source_window, 0, timestamp, 0, 0],
            Self::Finished {
                target_window,
                accepted,
                action_atom,
            } => {
                let flags = if accepted {
                    XDND_FINISHED_ACCEPT_BIT
                } else {
                    0
                };
                [target_window, flags, action_atom, 0, 0]
            }
        }
    }

    pub fn from_client_message_words(
        message_type: &str,
        words: [u32; XDND_CLIENT_MESSAGE_WORDS],
    ) -> ToolkitResult<Self> {
        match message_type {
            XDND_MSG_ENTER => Ok(Self::Enter {
                source_window: words[0],
                version: words[1] >> XDND_VERSION_SHIFT,
                more_than_three_types: words[1] & XDND_MORE_TARGETS_BIT != 0,
                inline_type_atoms: [words[2], words[3], words[4]],
            }),
            XDND_MSG_POSITION => Ok(Self::Position {
                source_window: words[0],
                root_x: (words[2] >> XDND_COORDINATE_SHIFT) as u16 as i16,
                root_y: (words[2] & 0xFFFF) as u16 as i16,
                timestamp: words[3],
                action_atom: words[4],
            }),
            XDND_MSG_STATUS => Ok(Self::Status {
                target_window: words[0],
                accepted: words[1] & XDND_STATUS_ACCEPT_BIT != 0,
                wants_position: words[1] & XDND_STATUS_WANTS_POSITION_BIT != 0,
                rect_x: (words[2] >> XDND_COORDINATE_SHIFT) as u16 as i16,
                rect_y: (words[2] & 0xFFFF) as u16 as i16,
                rect_width: (words[3] >> XDND_COORDINATE_SHIFT) as u16,
                rect_height: (words[3] & 0xFFFF) as u16,
                action_atom: words[4],
            }),
            XDND_MSG_LEAVE => Ok(Self::Leave {
                source_window: words[0],
            }),
            XDND_MSG_DROP => Ok(Self::Drop {
                source_window: words[0],
                timestamp: words[2],
            }),
            XDND_MSG_FINISHED => Ok(Self::Finished {
                target_window: words[0],
                accepted: words[1] & XDND_FINISHED_ACCEPT_BIT != 0,
                action_atom: words[2],
            }),
            _ => Err(err(
                ErrorDomain::Native,
                ErrorKind::Unsupported,
                "dnd bridge: unsupported XDND v5 message type",
            )),
        }
    }
}

/// Live cursor negotiation feedback returned on incoming drag enter and motion events.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DndDropFeedback {
    pub accepted: bool,
    pub preferred_action: Option<GdkDragAction>,
    pub accepted_mime: Option<String>,
}

impl DndDropFeedback {
    pub const fn rejected() -> Self {
        Self {
            accepted: false,
            preferred_action: None,
            accepted_mime: None,
        }
    }
}

/// Incoming Host -> Peer drag enter descriptor normalized from Wayland or XDND v5.
#[derive(Clone, Debug, PartialEq)]
pub struct IncomingDragEnter {
    pub protocol: DndProtocolKind,
    pub serial: u32,
    pub source_window: Option<u32>,
    pub x: f64,
    pub y: f64,
    pub mimes: Vec<String>,
    pub allowed_actions: GdkDragActions,
    pub preferred_action: Option<GdkDragAction>,
}

/// Incoming Host -> Peer pointer motion update during an active drag hover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IncomingDragMotion {
    pub x: f64,
    pub y: f64,
    pub timestamp_ms: u32,
    pub suggested_action: Option<GdkDragAction>,
}

/// Lazy stream opener supplied on incoming drop to pull a single negotiated MIME payload on demand.
pub type DropStreamOpener =
    Arc<dyn Fn(&str) -> ToolkitResult<Box<dyn Read + Send>> + Send + Sync>;

/// Non-file MIME drop delivered lazily to an application callback without eager payload reads.
#[derive(Clone)]
pub struct IncomingMimeDrop {
    pub protocol: DndProtocolKind,
    pub epoch: OfferEpoch,
    pub x: f64,
    pub y: f64,
    pub action: GdkDragAction,
    pub mime: String,
    pub offered_mimes: Vec<String>,
    pub open_stream: DropStreamOpener,
}

impl std::fmt::Debug for IncomingMimeDrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingMimeDrop")
            .field("protocol", &self.protocol)
            .field("epoch", &self.epoch)
            .field("x", &self.x)
            .field("y", &self.y)
            .field("action", &self.action)
            .field("mime", &self.mime)
            .field("offered_mimes", &self.offered_mimes)
            .finish()
    }
}

/// Callback invoked lazily when a host drops a non-file MIME offer onto the viewer surface.
pub type IncomingMimeDropHandler =
    Arc<dyn Fn(IncomingMimeDrop) -> ToolkitResult<()> + Send + Sync>;

/// Outcome of handling an incoming Host -> Peer drop on the viewer surface.
pub enum IncomingDropOutcome {
    FilesExported {
        mime: String,
        action: GdkDragAction,
        reader: Arc<LazyHostRangeReader>,
        handle: TransferHandle,
    },
    MimeDelivered {
        mime: String,
        action: GdkDragAction,
        epoch: OfferEpoch,
        delivered_to_handler: bool,
        forwarded_to_peer_clipboard: bool,
    },
}

/// Validated RGBA8 ghost thumbnail surface attached to an outbound Peer -> Host drag.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboundDragGhost {
    pub width: u32,
    pub height: u32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    pub rgba_pixels: Arc<[u8]>,
}

impl OutboundDragGhost {
    pub fn new(
        width: u32,
        height: u32,
        hotspot_x: i32,
        hotspot_y: i32,
        rgba_pixels: impl Into<Arc<[u8]>>,
    ) -> ToolkitResult<Self> {
        let ghost = Self {
            width,
            height,
            hotspot_x,
            hotspot_y,
            rgba_pixels: rgba_pixels.into(),
        };
        ghost.validate()?;
        Ok(ghost)
    }

    pub fn validate(&self) -> ToolkitResult<()> {
        if self.width == 0 || self.height == 0 {
            return Err(err(
                ErrorDomain::Render,
                ErrorKind::InvalidArgument,
                "dnd ghost: width and height must be non-zero",
            ));
        }
        if self.width > MAX_GHOST_DIMENSION || self.height > MAX_GHOST_DIMENSION {
            return Err(err(
                ErrorDomain::Render,
                ErrorKind::InvalidArgument,
                "dnd ghost: dimensions exceed maximum limit",
            ));
        }
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(RGBA8_BYTES_PER_PIXEL))
            .ok_or_else(|| {
                err(
                    ErrorDomain::Render,
                    ErrorKind::Overflow,
                    "dnd ghost: RGBA byte length overflow",
                )
            })?;
        if self.rgba_pixels.len() != expected {
            return Err(err(
                ErrorDomain::Render,
                ErrorKind::InvalidArgument,
                "dnd ghost: RGBA byte length mismatch",
            ));
        }
        Ok(())
    }
}

/// Payload advertised during an outbound Peer -> Host drag without staging files on disk.
pub enum OutboundDragPayload {
    FileManifest {
        manifest: TransferManifest,
        source: Arc<dyn RemoteStreamSource>,
    },
    MimeOffers {
        mimes: Vec<String>,
        open_stream: HostStreamOpen,
    },
}

/// Request to start an outbound Peer -> Host drag from a viewer surface.
/// If trigger_serial is None, the bridge uses its last recorded button-press serial.
pub struct OutboundDragRequest {
    pub trigger_serial: Option<u32>,
    pub allowed_actions: GdkDragActions,
    pub ghost: Option<OutboundDragGhost>,
    pub payload: OutboundDragPayload,
}

/// Wire-ready outbound drag offer handed to a SurfaceDndBackend implementation.
#[derive(Clone)]
pub struct OutboundDragDescriptor {
    pub drag_id: u64,
    pub surface: NativeSurfaceHandle,
    pub serial: u32,
    pub allowed_actions: GdkDragActions,
    pub mimes: Vec<String>,
    pub ghost: Option<OutboundDragGhost>,
    pub open_stream: HostStreamOpen,
}

impl std::fmt::Debug for OutboundDragDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutboundDragDescriptor")
            .field("drag_id", &self.drag_id)
            .field("surface", &self.surface)
            .field("serial", &self.serial)
            .field("allowed_actions", &self.allowed_actions)
            .field("mimes", &self.mimes)
            .field("has_ghost", &self.ghost.is_some())
            .finish()
    }
}

/// Summary returned to callers when an outbound Peer -> Host drag is started.
#[derive(Clone, Debug)]
pub struct OutboundDragResult {
    pub drag_id: u64,
    pub protocol: DndProtocolKind,
    pub serial: u32,
    pub allowed_actions: GdkDragActions,
    pub advertised_mimes: Vec<String>,
    pub portal_offer: Option<PortalFileOffer>,
    pub has_ghost: bool,
}

/// Platform backend contract bridging SurfaceDndBridge to Wayland wl_data_device or X11 XDND v5.
pub trait SurfaceDndBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;

    fn protocol(&self) -> DndProtocolKind;

    fn send_incoming_feedback(
        &self,
        surface: NativeSurfaceHandle,
        serial: u32,
        source_window: Option<u32>,
        feedback: &DndDropFeedback,
    ) -> ToolkitResult<()>;

    fn finish_incoming_drop(
        &self,
        surface: NativeSurfaceHandle,
        source_window: Option<u32>,
        accepted: bool,
        action: Option<GdkDragAction>,
    ) -> ToolkitResult<()>;

    fn start_outbound_drag(&self, drag: OutboundDragDescriptor) -> ToolkitResult<()>;

    fn cancel_outbound_drag(&self, drag_id: u64) -> ToolkitResult<bool>;
}

struct MemoryBackendState {
    next_icon_surface_id: u32,
    active_outbound: Option<OutboundDragDescriptor>,
    cancelled_drag_ids: Vec<u64>,
    feedback_history: Vec<DndDropFeedback>,
    finished_drops: Vec<(bool, Option<GdkDragAction>)>,
    wayland_ops: Vec<WaylandDndWireOp>,
    xdnd_messages: Vec<XdndV5Message>,
}

/// Deterministic in-memory SurfaceDndBackend recording Wayland wire ops and XDND v5 messages.
pub struct MemoryDndBackend {
    protocol: DndProtocolKind,
    atoms: XdndActionAtoms,
    state: Mutex<MemoryBackendState>,
}

impl MemoryDndBackend {
    pub fn new(protocol: DndProtocolKind) -> Self {
        Self::with_atoms(protocol, XdndActionAtoms::default())
    }

    pub fn wayland() -> Self {
        Self::new(DndProtocolKind::WaylandDataDevice)
    }

    pub fn x11_xdnd() -> Self {
        Self::new(DndProtocolKind::X11XdndV5)
    }

    pub fn with_atoms(protocol: DndProtocolKind, atoms: XdndActionAtoms) -> Self {
        Self {
            protocol,
            atoms,
            state: Mutex::new(MemoryBackendState {
                next_icon_surface_id: 100,
                active_outbound: None,
                cancelled_drag_ids: Vec::new(),
                feedback_history: Vec::new(),
                finished_drops: Vec::new(),
                wayland_ops: Vec::new(),
                xdnd_messages: Vec::new(),
            }),
        }
    }

    pub fn atoms(&self) -> XdndActionAtoms {
        self.atoms
    }

    pub fn active_outbound_drag(&self) -> Option<OutboundDragDescriptor> {
        lock_mutex(&self.state).active_outbound.clone()
    }

    pub fn cancelled_drag_ids(&self) -> Vec<u64> {
        lock_mutex(&self.state).cancelled_drag_ids.clone()
    }

    pub fn feedback_history(&self) -> Vec<DndDropFeedback> {
        lock_mutex(&self.state).feedback_history.clone()
    }

    pub fn finished_drops(&self) -> Vec<(bool, Option<GdkDragAction>)> {
        lock_mutex(&self.state).finished_drops.clone()
    }

    pub fn wayland_ops(&self) -> Vec<WaylandDndWireOp> {
        lock_mutex(&self.state).wayland_ops.clone()
    }

    pub fn xdnd_messages(&self) -> Vec<XdndV5Message> {
        lock_mutex(&self.state).xdnd_messages.clone()
    }

    /// Pulls a MIME payload from the currently active outbound drag's lazy stream.
    pub fn open_outbound_mime(&self, mime: &str) -> ToolkitResult<Vec<u8>> {
        let opener = lock_mutex(&self.state)
            .active_outbound
            .as_ref()
            .map(|d| d.open_stream.clone())
            .ok_or_else(|| {
                err(
                    ErrorDomain::Io,
                    ErrorKind::Unavailable,
                    "memory dnd backend: no active outbound drag",
                )
            })?;
        let mut reader = (opener)(mime)?;
        read_bounded(reader.as_mut(), MAX_FILE_OFFER_METADATA_BYTES)
    }
}

impl SurfaceDndBackend for MemoryDndBackend {
    fn backend_name(&self) -> &'static str {
        match self.protocol {
            DndProtocolKind::WaylandDataDevice => "memory-wayland-data-device",
            DndProtocolKind::X11XdndV5 => "memory-x11-xdnd-v5",
        }
    }

    fn protocol(&self) -> DndProtocolKind {
        self.protocol
    }

    fn send_incoming_feedback(
        &self,
        surface: NativeSurfaceHandle,
        serial: u32,
        _source_window: Option<u32>,
        feedback: &DndDropFeedback,
    ) -> ToolkitResult<()> {
        let mut guard = lock_mutex(&self.state);
        guard.feedback_history.push(feedback.clone());
        match self.protocol {
            DndProtocolKind::WaylandDataDevice => {
                let accepted_mime = if feedback.accepted {
                    feedback.accepted_mime.clone()
                } else {
                    None
                };
                let preferred = if feedback.accepted {
                    encode_preferred_wayland_action(feedback.preferred_action)
                } else {
                    0
                };
                guard.wayland_ops.push(WaylandDndWireOp::DataOfferAccept {
                    serial,
                    mime: accepted_mime,
                });
                guard
                    .wayland_ops
                    .push(WaylandDndWireOp::DataOfferSetActions {
                        dnd_actions: preferred,
                        preferred_action: preferred,
                    });
            }
            DndProtocolKind::X11XdndV5 => {
                let action_atom = if feedback.accepted {
                    self.atoms.atom_for(feedback.preferred_action)
                } else {
                    0
                };
                guard.xdnd_messages.push(XdndV5Message::Status {
                    target_window: surface.raw_id(),
                    accepted: feedback.accepted,
                    wants_position: feedback.accepted,
                    rect_x: 0,
                    rect_y: 0,
                    rect_width: 0,
                    rect_height: 0,
                    action_atom,
                });
            }
        }
        Ok(())
    }

    fn finish_incoming_drop(
        &self,
        surface: NativeSurfaceHandle,
        _source_window: Option<u32>,
        accepted: bool,
        action: Option<GdkDragAction>,
    ) -> ToolkitResult<()> {
        let mut guard = lock_mutex(&self.state);
        guard.finished_drops.push((accepted, action));
        match self.protocol {
            DndProtocolKind::WaylandDataDevice => {
                if accepted {
                    guard.wayland_ops.push(WaylandDndWireOp::DataOfferFinish);
                }
            }
            DndProtocolKind::X11XdndV5 => {
                let action_atom = if accepted {
                    self.atoms.atom_for(action)
                } else {
                    0
                };
                guard.xdnd_messages.push(XdndV5Message::Finished {
                    target_window: surface.raw_id(),
                    accepted,
                    action_atom,
                });
            }
        }
        Ok(())
    }

    fn start_outbound_drag(&self, drag: OutboundDragDescriptor) -> ToolkitResult<()> {
        let mut guard = lock_mutex(&self.state);
        match self.protocol {
            DndProtocolKind::WaylandDataDevice => {
                let icon_surface_id = if drag.ghost.is_some() {
                    guard.next_icon_surface_id = guard.next_icon_surface_id.saturating_add(1);
                    Some(guard.next_icon_surface_id)
                } else {
                    None
                };
                guard
                    .wayland_ops
                    .push(WaylandDndWireOp::DataDeviceStartDrag {
                        source_surface_id: drag.surface.raw_id(),
                        icon_surface_id,
                        serial: drag.serial,
                        mimes: drag.mimes.clone(),
                        dnd_actions: gdk_actions_to_wayland(drag.allowed_actions),
                    });
            }
            DndProtocolKind::X11XdndV5 => {
                guard.xdnd_messages.push(XdndV5Message::Enter {
                    source_window: drag.surface.raw_id(),
                    version: XDND_PROTOCOL_VERSION,
                    more_than_three_types: drag.mimes.len() > XDND_INLINE_TARGET_SLOTS,
                    inline_type_atoms: [0; XDND_INLINE_TARGET_SLOTS],
                });
            }
        }
        guard.active_outbound = Some(drag);
        Ok(())
    }

    fn cancel_outbound_drag(&self, drag_id: u64) -> ToolkitResult<bool> {
        let mut guard = lock_mutex(&self.state);
        let Some(active) = guard.active_outbound.as_ref() else {
            return Ok(false);
        };
        if active.drag_id != drag_id {
            return Ok(false);
        }
        let removed = guard.active_outbound.take().expect("checked active drag");
        guard.cancelled_drag_ids.push(drag_id);
        match self.protocol {
            DndProtocolKind::WaylandDataDevice => {
                guard.wayland_ops.push(WaylandDndWireOp::DataSourceCancel {
                    drag_id,
                    serial: removed.serial,
                });
            }
            DndProtocolKind::X11XdndV5 => {
                guard.xdnd_messages.push(XdndV5Message::Leave {
                    source_window: removed.surface.raw_id(),
                });
            }
        }
        Ok(true)
    }
}

#[derive(Clone, Debug)]
struct ActiveIncomingDrag {
    protocol: DndProtocolKind,
    serial: u32,
    source_window: Option<u32>,
    x: f64,
    y: f64,
    mimes: Vec<String>,
    allowed_actions: GdkDragActions,
    preferred_action: GdkDragAction,
    accepted_mime: String,
}

#[derive(Clone, Debug)]
struct ActiveOutboundDrag {
    drag_id: u64,
    portal_key: Option<XdgTransferKey>,
}

struct BridgeState {
    incoming: Option<ActiveIncomingDrag>,
    incoming_revoked_mid_drag: bool,
    outbound: Option<ActiveOutboundDrag>,
    mime_drop_handler: Option<IncomingMimeDropHandler>,
    policy_sub_id: Option<u64>,
}

struct BridgeInner {
    surface: NativeSurfaceHandle,
    session: TransferSession,
    portal: TransferPortal,
    xdg_portal: Arc<dyn XdgPortalTransport>,
    backend: Arc<dyn SurfaceDndBackend>,
    button_serial: AtomicU32,
    next_drag_id: AtomicU64,
    incoming_revocations: AtomicU64,
    outbound_revocations: AtomicU64,
    state: Mutex<BridgeState>,
}

/// Native wl_surface / XDND v5 drag-and-drop bridge bound to one viewer surface and TransferSession.
/// Subscribes to live policy changes to cancel active drags and revoke portal keys immediately.
#[derive(Clone)]
pub struct SurfaceDndBridge(Arc<BridgeInner>);

impl SurfaceDndBridge {
    pub fn new(
        surface: NativeSurfaceHandle,
        session: TransferSession,
        portal: TransferPortal,
        xdg_portal: Arc<dyn XdgPortalTransport>,
        backend: Arc<dyn SurfaceDndBackend>,
    ) -> ToolkitResult<Self> {
        if surface.protocol() != backend.protocol() {
            return Err(err(
                ErrorDomain::Native,
                ErrorKind::InvalidArgument,
                "dnd bridge: surface handle protocol does not match backend protocol",
            ));
        }
        let bridge = Self(Arc::new(BridgeInner {
            surface,
            session: session.clone(),
            portal,
            xdg_portal,
            backend,
            button_serial: AtomicU32::new(0),
            next_drag_id: AtomicU64::new(0),
            incoming_revocations: AtomicU64::new(0),
            outbound_revocations: AtomicU64::new(0),
            state: Mutex::new(BridgeState {
                incoming: None,
                incoming_revoked_mid_drag: false,
                outbound: None,
                mime_drop_handler: None,
                policy_sub_id: None,
            }),
        }));

        let weak = Arc::downgrade(&bridge.0);
        let sub_id = session.subscribe_policy(move |ev: PolicyChangeEvent| {
            if let Some(inner) = weak.upgrade() {
                SurfaceDndBridge(inner).on_policy_changed(ev);
            }
        });
        lock_mutex(&bridge.0.state).policy_sub_id = Some(sub_id);
        Ok(bridge)
    }

    pub fn surface(&self) -> NativeSurfaceHandle {
        self.0.surface
    }

    pub fn protocol(&self) -> DndProtocolKind {
        self.0.surface.protocol()
    }

    pub fn session(&self) -> &TransferSession {
        &self.0.session
    }

    pub fn portal(&self) -> &TransferPortal {
        &self.0.portal
    }

    pub fn xdg_portal(&self) -> &Arc<dyn XdgPortalTransport> {
        &self.0.xdg_portal
    }

    pub fn backend(&self) -> &Arc<dyn SurfaceDndBackend> {
        &self.0.backend
    }

    pub fn record_button_press_serial(&self, serial: u32) {
        self.0.button_serial.store(serial, Ordering::Release);
    }

    pub fn button_press_serial(&self) -> u32 {
        self.0.button_serial.load(Ordering::Acquire)
    }

    pub fn set_mime_drop_handler(&self, handler: Option<IncomingMimeDropHandler>) {
        lock_mutex(&self.0.state).mime_drop_handler = handler;
    }

    pub fn has_active_incoming_drag(&self) -> bool {
        lock_mutex(&self.0.state).incoming.is_some()
    }

    pub fn active_outbound_drag_id(&self) -> Option<u64> {
        lock_mutex(&self.0.state)
            .outbound
            .as_ref()
            .map(|d| d.drag_id)
    }

    pub fn incoming_revocation_count(&self) -> u64 {
        self.0.incoming_revocations.load(Ordering::Acquire)
    }

    pub fn outbound_revocation_count(&self) -> u64 {
        self.0.outbound_revocations.load(Ordering::Acquire)
    }

    /// Negotiates cursor feedback on incoming Host -> Peer drag enter without reading payload data.
    pub fn on_drag_enter(&self, enter: IncomingDragEnter) -> ToolkitResult<DndDropFeedback> {
        if enter.protocol != self.0.surface.protocol() {
            return Err(err(
                ErrorDomain::Native,
                ErrorKind::InvalidArgument,
                "dnd bridge: incoming drag protocol does not match bound surface",
            ));
        }

        if !self
            .0
            .session
            .allows(ShareChannel::DragAndDrop, TransferDirection::HostToGuest)
        {
            let mut guard = lock_mutex(&self.0.state);
            guard.incoming = None;
            guard.incoming_revoked_mid_drag = false;
            drop(guard);
            let rejected = DndDropFeedback::rejected();
            self.0.backend.send_incoming_feedback(
                self.0.surface,
                enter.serial,
                enter.source_window,
                &rejected,
            )?;
            return Ok(rejected);
        }

        let files_allowed = self
            .0
            .session
            .allows(ShareChannel::Files, TransferDirection::HostToGuest);
        let chosen_mime = select_incoming_mime(&enter.mimes, files_allowed);
        let preferred_action = negotiate_action(enter.allowed_actions, enter.preferred_action);

        let feedback = match (chosen_mime, preferred_action) {
            (Some(mime), Some(action)) => {
                let active = ActiveIncomingDrag {
                    protocol: enter.protocol,
                    serial: enter.serial,
                    source_window: enter.source_window,
                    x: enter.x,
                    y: enter.y,
                    mimes: enter.mimes,
                    allowed_actions: enter.allowed_actions,
                    preferred_action: action,
                    accepted_mime: mime.clone(),
                };
                let mut guard = lock_mutex(&self.0.state);
                guard.incoming = Some(active);
                guard.incoming_revoked_mid_drag = false;
                DndDropFeedback {
                    accepted: true,
                    preferred_action: Some(action),
                    accepted_mime: Some(mime),
                }
            }
            _ => {
                let mut guard = lock_mutex(&self.0.state);
                guard.incoming = None;
                guard.incoming_revoked_mid_drag = false;
                DndDropFeedback::rejected()
            }
        };

        self.0.backend.send_incoming_feedback(
            self.0.surface,
            enter.serial,
            enter.source_window,
            &feedback,
        )?;
        Ok(feedback)
    }

    /// Updates cursor negotiation feedback as the host pointer moves across the viewer surface.
    pub fn on_drag_motion(&self, motion: IncomingDragMotion) -> ToolkitResult<DndDropFeedback> {
        let allowed = self
            .0
            .session
            .allows(ShareChannel::DragAndDrop, TransferDirection::HostToGuest);
        let files_allowed = self
            .0
            .session
            .allows(ShareChannel::Files, TransferDirection::HostToGuest);

        let (serial, source_window, feedback) = {
            let mut guard = lock_mutex(&self.0.state);
            if !allowed {
                let prior = guard.incoming.take();
                let (serial, src) = prior.map_or((0, None), |d| (d.serial, d.source_window));
                (serial, src, DndDropFeedback::rejected())
            } else if let Some(active) = guard.incoming.as_mut() {
                active.x = motion.x;
                active.y = motion.y;
                let chosen_mime = select_incoming_mime(&active.mimes, files_allowed);
                let next_action = negotiate_action(
                    active.allowed_actions,
                    motion.suggested_action.or(Some(active.preferred_action)),
                );
                match (chosen_mime, next_action) {
                    (Some(mime), Some(action)) => {
                        active.accepted_mime = mime.clone();
                        active.preferred_action = action;
                        (
                            active.serial,
                            active.source_window,
                            DndDropFeedback {
                                accepted: true,
                                preferred_action: Some(action),
                                accepted_mime: Some(mime),
                            },
                        )
                    }
                    _ => {
                        let serial = active.serial;
                        let src = active.source_window;
                        guard.incoming = None;
                        (serial, src, DndDropFeedback::rejected())
                    }
                }
            } else {
                (0, None, DndDropFeedback::rejected())
            }
        };

        self.0.backend.send_incoming_feedback(
            self.0.surface,
            serial,
            source_window,
            &feedback,
        )?;
        Ok(feedback)
    }

    /// Clears active incoming drag hover state when the host pointer leaves the surface.
    pub fn on_drag_leave(&self) -> bool {
        let mut guard = lock_mutex(&self.0.state);
        guard.incoming_revoked_mid_drag = false;
        guard.incoming.take().is_some()
    }

    /// Completes an incoming Host -> Peer drop lazily without eager file disk reads.
    pub fn on_drag_drop(&self, open_stream: DropStreamOpener) -> ToolkitResult<IncomingDropOutcome> {
        let (active, was_revoked, handler) = {
            let mut guard = lock_mutex(&self.0.state);
            let active = guard.incoming.take();
            let was_revoked = guard.incoming_revoked_mid_drag;
            guard.incoming_revoked_mid_drag = false;
            (active, was_revoked, guard.mime_drop_handler.clone())
        };

        if !self
            .0
            .session
            .allows(ShareChannel::DragAndDrop, TransferDirection::HostToGuest)
        {
            let source_window = active.as_ref().and_then(|d| d.source_window);
            let _ = self
                .0
                .backend
                .finish_incoming_drop(self.0.surface, source_window, false, None);
            return Err(err(
                ErrorDomain::Io,
                ErrorKind::PermissionDenied,
                "dnd bridge: HostToGuest drag-and-drop denied by policy",
            ));
        }

        let Some(drag) = active else {
            let _ = self
                .0
                .backend
                .finish_incoming_drop(self.0.surface, None, false, None);
            return if was_revoked {
                Err(err(
                    ErrorDomain::Io,
                    ErrorKind::PermissionDenied,
                    "dnd bridge: incoming drag was revoked by policy",
                ))
            } else {
                Err(err(
                    ErrorDomain::Native,
                    ErrorKind::InvalidArgument,
                    "dnd bridge: drop received with no active incoming drag",
                ))
            };
        };

        let result = if is_file_offer_mime(&drag.accepted_mime) {
            self.complete_file_drop(&drag, &open_stream)
        } else {
            self.complete_mime_drop(&drag, open_stream, handler)
        };

        match result {
            Ok(outcome) => {
                self.0.backend.finish_incoming_drop(
                    self.0.surface,
                    drag.source_window,
                    true,
                    Some(drag.preferred_action),
                )?;
                Ok(outcome)
            }
            Err(error) => {
                let _ = self.0.backend.finish_incoming_drop(
                    self.0.surface,
                    drag.source_window,
                    false,
                    None,
                );
                Err(error)
            }
        }
    }

    /// Starts an outbound Peer -> Host drag gated by policy and a non-zero button-press serial.
    pub fn start_outbound_drag(
        &self,
        request: OutboundDragRequest,
    ) -> ToolkitResult<OutboundDragResult> {
        self.0
            .session
            .check_allowed(ShareChannel::DragAndDrop, TransferDirection::GuestToHost)?;

        let serial = match request.trigger_serial {
            Some(s) => s,
            None => self.0.button_serial.load(Ordering::Acquire),
        };
        if serial == 0 {
            return Err(err(
                ErrorDomain::Native,
                ErrorKind::InvalidArgument,
                "dnd bridge: outbound drag requires a non-zero button-press serial",
            ));
        }
        if request.allowed_actions.bits() == 0 {
            return Err(err(
                ErrorDomain::Native,
                ErrorKind::InvalidArgument,
                "dnd bridge: outbound drag requires at least one allowed action",
            ));
        }
        if let Some(ghost) = &request.ghost {
            ghost.validate()?;
        }

        let (advertised_mimes, portal_offer, open_stream) = match request.payload {
            OutboundDragPayload::FileManifest { manifest, source } => {
                let offer = self.0.portal.advertise_peer_manifest(&manifest, source)?;
                let mimes = PortalFileOffer::advertised_mimes();
                let stream = build_gated_portal_stream(
                    self.0.session.clone(),
                    self.0.portal.clone(),
                    offer.clone(),
                );
                (mimes, Some(offer), stream)
            }
            OutboundDragPayload::MimeOffers { mimes, open_stream } => {
                if mimes.is_empty() {
                    return Err(err(
                        ErrorDomain::Io,
                        ErrorKind::InvalidArgument,
                        "dnd bridge: outbound MIME drag requires at least one MIME type",
                    ));
                }
                let gated = build_gated_mime_stream(self.0.session.clone(), open_stream);
                (mimes, None, gated)
            }
        };

        let previous_outbound = lock_mutex(&self.0.state).outbound.take();
        if let Some(prev) = previous_outbound {
            let _ = self.0.backend.cancel_outbound_drag(prev.drag_id);
        }

        let drag_id = self.0.next_drag_id.fetch_add(1, Ordering::AcqRel) + 1;
        let has_ghost = request.ghost.is_some();
        let descriptor = OutboundDragDescriptor {
            drag_id,
            surface: self.0.surface,
            serial,
            allowed_actions: request.allowed_actions,
            mimes: advertised_mimes.clone(),
            ghost: request.ghost,
            open_stream,
        };

        if let Err(error) = self.0.backend.start_outbound_drag(descriptor) {
            if portal_offer.is_some() {
                self.0.portal.revoke_active();
            }
            return Err(error);
        }

        self.0.button_serial.store(serial, Ordering::Release);
        lock_mutex(&self.0.state).outbound = Some(ActiveOutboundDrag {
            drag_id,
            portal_key: portal_offer.as_ref().map(|o| o.xdg_portal_key.clone()),
        });

        Ok(OutboundDragResult {
            drag_id,
            protocol: self.0.surface.protocol(),
            serial,
            allowed_actions: request.allowed_actions,
            advertised_mimes,
            portal_offer,
            has_ghost,
        })
    }

    /// Marks an outbound drag finished without revoking any already-dropped portal file offer.
    pub fn complete_outbound_drag(&self, drag_id: u64) -> bool {
        let mut guard = lock_mutex(&self.0.state);
        if guard.outbound.as_ref().is_some_and(|d| d.drag_id == drag_id) {
            guard.outbound = None;
            true
        } else {
            false
        }
    }

    /// Cancels the active outbound drag on the backend and revokes its portal offer if present.
    pub fn cancel_outbound_drag(&self) -> ToolkitResult<bool> {
        let active = lock_mutex(&self.0.state).outbound.take();
        let Some(drag) = active else {
            return Ok(false);
        };
        let cancelled = self.0.backend.cancel_outbound_drag(drag.drag_id)?;
        if let Some(key) = drag.portal_key
            && self.0.portal.active_portal_key().as_ref() == Some(&key)
        {
            self.0.portal.revoke_active();
        }
        Ok(cancelled)
    }

    fn complete_file_drop(
        &self,
        drag: &ActiveIncomingDrag,
        open_stream: &DropStreamOpener,
    ) -> ToolkitResult<IncomingDropOutcome> {
        self.0
            .session
            .check_allowed(ShareChannel::Files, TransferDirection::HostToGuest)?;
        let mut stream = (open_stream)(&drag.accepted_mime)?;
        let payload = read_bounded(stream.as_mut(), MAX_FILE_OFFER_METADATA_BYTES)?;
        let (reader, handle) = export_host_file_offer_to_session(
            &self.0.session,
            &drag.accepted_mime,
            &payload,
            Some(self.0.xdg_portal.as_ref()),
        )?;
        Ok(IncomingDropOutcome::FilesExported {
            mime: drag.accepted_mime.clone(),
            action: drag.preferred_action,
            reader,
            handle,
        })
    }

    fn complete_mime_drop(
        &self,
        drag: &ActiveIncomingDrag,
        open_stream: DropStreamOpener,
        handler: Option<IncomingMimeDropHandler>,
    ) -> ToolkitResult<IncomingDropOutcome> {
        let epoch = self.0.session.next_epoch();
        if let Some(cb) = handler {
            let drop_event = IncomingMimeDrop {
                protocol: drag.protocol,
                epoch,
                x: drag.x,
                y: drag.y,
                action: drag.preferred_action,
                mime: drag.accepted_mime.clone(),
                offered_mimes: drag.mimes.clone(),
                open_stream,
            };
            cb(drop_event)?;
            Ok(IncomingDropOutcome::MimeDelivered {
                mime: drag.accepted_mime.clone(),
                action: drag.preferred_action,
                epoch,
                delivered_to_handler: true,
                forwarded_to_peer_clipboard: false,
            })
        } else {
            let offer = ClipboardOffer::new(epoch, drag.mimes.clone());
            self.0.session.peer().advertise_host_clipboard(offer)?;
            Ok(IncomingDropOutcome::MimeDelivered {
                mime: drag.accepted_mime.clone(),
                action: drag.preferred_action,
                epoch,
                delivered_to_handler: false,
                forwarded_to_peer_clipboard: true,
            })
        }
    }

    fn on_policy_changed(&self, ev: PolicyChangeEvent) {
        if ev.revocation.drag_and_drop_host_to_guest {
            let cancelled = {
                let mut guard = lock_mutex(&self.0.state);
                let taken = guard.incoming.take();
                if taken.is_some() {
                    guard.incoming_revoked_mid_drag = true;
                }
                taken
            };
            if let Some(drag) = cancelled {
                self.0.incoming_revocations.fetch_add(1, Ordering::Relaxed);
                let _ = self.0.backend.send_incoming_feedback(
                    self.0.surface,
                    drag.serial,
                    drag.source_window,
                    &DndDropFeedback::rejected(),
                );
            }
        } else if ev.revocation.files_host_to_guest {
            let updated = {
                let mut guard = lock_mutex(&self.0.state);
                if let Some(active) = guard.incoming.as_mut()
                    && is_file_offer_mime(&active.accepted_mime)
                {
                    let serial = active.serial;
                    let src = active.source_window;
                    if let Some(alt_mime) = select_incoming_mime(&active.mimes, false) {
                        active.accepted_mime = alt_mime.clone();
                        let fb = DndDropFeedback {
                            accepted: true,
                            preferred_action: Some(active.preferred_action),
                            accepted_mime: Some(alt_mime),
                        };
                        Some((serial, src, fb))
                    } else {
                        guard.incoming = None;
                        guard.incoming_revoked_mid_drag = true;
                        Some((serial, src, DndDropFeedback::rejected()))
                    }
                } else {
                    None
                }
            };
            if let Some((serial, src, fb)) = updated {
                let _ = self
                    .0
                    .backend
                    .send_incoming_feedback(self.0.surface, serial, src, &fb);
            }
        }

        let revoke_outbound = ev.revocation.drag_and_drop_guest_to_host;
        let revoke_files_outbound = ev.revocation.files_guest_to_host;
        if revoke_outbound || revoke_files_outbound {
            let active = {
                let mut guard = lock_mutex(&self.0.state);
                match &guard.outbound {
                    Some(d) if revoke_outbound || d.portal_key.is_some() => guard.outbound.take(),
                    _ => None,
                }
            };
            if let Some(drag) = active {
                self.0.outbound_revocations.fetch_add(1, Ordering::Relaxed);
                let _ = self.0.backend.cancel_outbound_drag(drag.drag_id);
                if drag.portal_key.is_some() {
                    self.0.portal.revoke_active();
                }
            } else if revoke_outbound && self.0.portal.active_portal_key().is_some() {
                self.0.portal.revoke_active();
            }
        }
    }
}

impl Drop for BridgeInner {
    fn drop(&mut self) {
        let (sub_id, outbound) = {
            let mut guard = lock_mutex(&self.state);
            guard.incoming = None;
            (guard.policy_sub_id.take(), guard.outbound.take())
        };
        if let Some(id) = sub_id {
            self.session.unsubscribe_policy(id);
        }
        if let Some(drag) = outbound {
            let _ = self.backend.cancel_outbound_drag(drag.drag_id);
            if let Some(key) = drag.portal_key
                && self.portal.active_portal_key().as_ref() == Some(&key)
            {
                self.portal.revoke_active();
            }
        }
    }
}

fn is_file_offer_mime(mime: &str) -> bool {
    matches!(
        mime,
        MIME_TEXT_URI_LIST | MIME_GNOME_COPIED_FILES | MIME_XDG_FILE_TRANSFER
    )
}

fn select_incoming_mime(mimes: &[String], files_allowed: bool) -> Option<String> {
    if files_allowed {
        for file_mime in [
            MIME_XDG_FILE_TRANSFER,
            MIME_TEXT_URI_LIST,
            MIME_GNOME_COPIED_FILES,
        ] {
            if let Some(found) = mimes.iter().find(|m| m.as_str() == file_mime) {
                return Some(found.clone());
            }
        }
    }
    for preferred in PREFERRED_NON_FILE_MIMES {
        if let Some(found) = mimes.iter().find(|m| m.as_str() == preferred) {
            return Some(found.clone());
        }
    }
    mimes.iter().find(|m| !is_file_offer_mime(m)).cloned()
}

fn negotiate_action(
    allowed: GdkDragActions,
    suggested: Option<GdkDragAction>,
) -> Option<GdkDragAction> {
    if let Some(action) = suggested
        && allowed.contains(action)
    {
        return Some(action);
    }
    ACTION_FALLBACK_ORDER
        .into_iter()
        .find(|&action| allowed.contains(action))
}

fn read_bounded(input: &mut dyn Read, max_bytes: usize) -> ToolkitResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0u8; STREAM_CHUNK_BYTES];
    loop {
        let n = input.read(&mut chunk).map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Io,
                ErrorKind::Io,
                format!("dnd bridge: read stream: {e}"),
            )
        })?;
        if n == 0 {
            break;
        }
        let next = out.len().saturating_add(n);
        if next > max_bytes {
            return Err(err(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "dnd bridge: drop metadata exceeds limit",
            ));
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

fn build_gated_portal_stream(
    session: TransferSession,
    portal: TransferPortal,
    offer: PortalFileOffer,
) -> HostStreamOpen {
    Arc::new(move |mime: &str| {
        session.check_allowed(ShareChannel::DragAndDrop, TransferDirection::GuestToHost)?;
        session.check_allowed(ShareChannel::Files, TransferDirection::GuestToHost)?;
        if portal.active_portal_key().as_ref() != Some(&offer.xdg_portal_key) {
            return Err(err(
                ErrorDomain::Io,
                ErrorKind::PermissionDenied,
                "dnd bridge: outbound portal offer revoked",
            ));
        }
        let bytes = offer.payload_for_mime(mime).ok_or_else(|| {
            err(
                ErrorDomain::Io,
                ErrorKind::Unsupported,
                "dnd bridge: requested MIME not in outbound portal offer",
            )
        })?;
        Ok(Box::new(Cursor::new(bytes)) as Box<dyn Read + Send>)
    })
}

fn build_gated_mime_stream(session: TransferSession, inner: HostStreamOpen) -> HostStreamOpen {
    Arc::new(move |mime: &str| {
        session.check_allowed(ShareChannel::DragAndDrop, TransferDirection::GuestToHost)?;
        (inner)(mime)
    })
}
