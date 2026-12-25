//! Module: hex_toolkit.x11_input
//! Purpose: Adapt explicit decoded X11 events into local input routing.
//! Created: 2026-10-05
//! Architecture: Explicit window tokens and caller coordinate/eligibility/key policy
//! feed per-window InputRouters with weak targets. Structural events remain separate
//! observations. Socket reads, native focus, key-symbol/IME inference and an automatic
//! event loop are outside this adapter.

#![deny(unsafe_code)]

use crate::geometry::PixelRect;
use crate::identity::OwnerId;
use crate::input::{
    InputRouter, InputTargetId,
};
use crate::scroll_event::WeakScrollEventController;
use crate::x11::X11Window;
use std::cell::RefCell;
use std::collections::BTreeMap;

#[allow(dead_code)]
const CORE_WHEEL_UP: u8 = 4;
#[allow(dead_code)]
const CORE_WHEEL_DOWN: u8 = 5;
#[allow(dead_code)]
const CORE_WHEEL_LEFT: u8 = 6;
#[allow(dead_code)]
const CORE_WHEEL_RIGHT: u8 = 7;
#[allow(dead_code)]
const WHEEL_DIRECTION_COUNT: usize = 4;

#[allow(dead_code)]
/// Nonreusable adapter registration identity, distinct from an X11 resource ID.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct X11InputWindowId {
    owner: OwnerId,
    sequence: u64,
}

#[allow(dead_code)]
/// Nonreused adapter scroll admission, distinct from a pointer activation target.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct X11ScrollTargetId {
    owner: OwnerId,
    sequence: u64,
}

#[allow(dead_code)]
/// Core button-to-discrete-direction policy: None disables a direction, enabled numbers must be
/// nonzero, distinct and differ from the primary button. No device mapping is queried.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct X11WheelButtons {
    buttons: [Option<u8>; WHEEL_DIRECTION_COUNT],
}

impl Default for X11WheelButtons {
    fn default() -> Self {
        Self {
            buttons: [
                Some(CORE_WHEEL_UP),
                Some(CORE_WHEEL_DOWN),
                Some(CORE_WHEEL_LEFT),
                Some(CORE_WHEEL_RIGHT),
            ],
        }
    }
}


#[allow(dead_code)]
/// Explicit policy for synthetic SendEvent input. Accepting it does not establish
/// a trusted sender; the caller selects this policy for its application.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum X11SyntheticInputPolicy {
    /// Ignore synthetic key/button/motion input before invoking the key mapper.
    #[default]
    Reject,
    /// Route synthetic input under the same local eligibility and coordinate checks.
    Accept,
}

#[allow(dead_code)]
/// Caller-owned native eligibility and physical coordinate metadata. Configure,
/// map/unmap and focus observations never guess or automatically update this data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct X11WindowInputMetadata {
    /// Expected selected root ID. Zero is rejected; mismatched input roots are ignored.
    pub root: u32,
    /// Application-provided eligibility. Disabling clears local focus/capture.
    pub eligible: bool,
    /// Half-open event-window pixel bounds for accepting initial pointer presses.
    /// Motion/release outside these bounds cancel an existing local capture.
    pub event_bounds: PixelRect,
    /// Checked translation from event-window x into router physical coordinates.
    pub router_offset_x: i64,
    /// Checked translation from event-window y into router physical coordinates.
    pub router_offset_y: i64,
    /// Explicit button number that maps to the router's single primary button.
    /// Other buttons, including wheel buttons, remain unsupported.
    pub primary_button: u8,
    /// Application policy for synthetic key/button/motion messages.
    pub synthetic_input: X11SyntheticInputPolicy,
}














#[allow(dead_code)]
struct ScrollTarget {
    controller: WeakScrollEventController,
    bounds: PixelRect,
}

#[allow(dead_code)]
struct Window {
    native: X11Window,
    metadata: X11WindowInputMetadata,
    router: InputRouter,
    targets: BTreeMap<InputTargetId, PixelRect>,
    scroll_targets: BTreeMap<X11ScrollTargetId, ScrollTarget>,
    wheel_buttons: Option<X11WheelButtons>,
}


#[allow(dead_code)]
struct State {
    next_sequence: u64,
    windows: BTreeMap<X11InputWindowId, Window>,
}

#[allow(dead_code)]
struct Inner {
    owner: OwnerId,
    state: RefCell<State>,
}





