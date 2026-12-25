//! Module: hex_toolkit.scroll_event
//! Purpose: Normalize explicit local scroll events and own recent sequence history.
//! Created: 2026-10-06
//! Architecture: A weak WidgetState gates eligibility; local signals deliver normalized caller
//! scroll streams. Native devices, clocks, propagation and Adjustment mutation are external.
//! Provenance: GTK 3.24.52 gtkeventcontrollerscroll.c/.h (Carlos Garnacho, Red Hat, GTK
//! contributors, LGPL-2.0-or-later); independent Rust. Axis masking follows the source; velocity
//! is logical delta units/second over a 150 ms window. The handled consumer signal is a toolkit
//! extension (GTK3 returns void).

use crate::signal::{HandledSignal, Signal};
use crate::widget::WeakWidgetState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;


/// Checked source flag bits. Use union or bitwise-or to combine named constants.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ScrollEventFlags(u8);

impl ScrollEventFlags {



    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

}

impl std::ops::BitOr for ScrollEventFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

/// Caller-normalized wheel direction; Up/Left are negative deltas, each event one step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScrollDirection {
    #[allow(dead_code)]
    Up,
    #[allow(dead_code)]
    Down,
    #[allow(dead_code)]
    Left,
    #[allow(dead_code)]
    Right,
}

/// Explicit input metadata, without raw native source/key/button interpretation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollInput {
    #[allow(dead_code)]
    /// Continuous deltas. sequence_capable marks touchpad/trackpoint begin/end
    /// capability; a stop may carry final deltas.
    Smooth {
        dx: f64,
        dy: f64,
        sequence_capable: bool,
        stop: bool,
    },
    #[allow(dead_code)]
    /// One normalized wheel step. It does not begin/end a smooth sequence.
    Discrete(ScrollDirection),
}

/// Caller event in one monotonic timeline; equal timestamps are admitted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollEvent {
    pub input: ScrollInput,
    pub timestamp_ns: u64,
}

/// Smooth sequence lifecycle, independent of caller/native gesture ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScrollEventPhase {
    #[allow(dead_code)]
    Idle,
    #[allow(dead_code)]
    Active,
}

/// Masked/coalesced delta delivered to scroll handlers, with the original caller event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollDelta {
    pub event: ScrollEvent,
    pub dx: f64,
    pub dy: f64,
}

/// Recent-history velocity in logical units per second, clamped to the kinetic domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollVelocity {
    pub timestamp_ns: u64,
    pub velocity_x: f64,
    pub velocity_y: f64,
}


/// Callback stages of one handled event, in dispatch order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScrollStage {
    #[allow(dead_code)]
    Begin,
    #[allow(dead_code)]
    Scroll,
    #[allow(dead_code)]
    End,
    #[allow(dead_code)]
    Decelerate,
}

/// Why later stages were suppressed: a reset or nested handle inside a stage, lost interactivity
/// (destroyed, hidden, insensitive or detached ancestry), or a callback panic unwinding handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScrollSuppression {
    #[allow(dead_code)]
    Reset,
    #[allow(dead_code)]
    Reentered,
    #[allow(dead_code)]
    Ineligible,
    #[allow(dead_code)]
    Panicked,
}

/// Outcome of the last outermost or nested handle: the last stage whose callbacks completed and
/// the stage that did not run, with its cause. State committed before a suppressed stage stays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ScrollDispatchReport {
    pub timestamp_ns: u64,
    pub completed: Option<ScrollStage>,
    pub suppressed: Option<(ScrollStage, ScrollSuppression)>,
}

#[derive(Clone, Copy)]
struct HistorySample {
    #[allow(dead_code)]
    dx: f64,
    #[allow(dead_code)]
    dy: f64,
    #[allow(dead_code)]
    timestamp_ns: u64,
}

struct State {
    #[allow(dead_code)]
    flags: ScrollEventFlags,
    #[allow(dead_code)]
    phase: ScrollEventPhase,
    #[allow(dead_code)]
    timestamp: Option<u64>,
    #[allow(dead_code)]
    remainder: [f64; 2],
    #[allow(dead_code)]
    history: Vec<HistorySample>,
    #[allow(dead_code)]
    expired: u64,
    #[allow(dead_code)]
    capacity_dropped: u64,
}


#[doc(hidden)]
pub struct Inner {
    #[allow(dead_code)]
    widget: WeakWidgetState,
    #[allow(dead_code)]
    state: RefCell<State>,
    #[allow(dead_code)]
    dispatches: Cell<u64>,
    #[allow(dead_code)]
    resets: Cell<u64>,
    #[allow(dead_code)]
    report: Cell<Option<ScrollDispatchReport>>,
    begin: Signal<()>,
    scroll: Signal<ScrollDelta>,
    consumer: HandledSignal<ScrollDelta>,
    end: Signal<()>,
    decelerate: Signal<ScrollVelocity>,
}

/// Controller owns callbacks/history, not the widget; use weak self-captures. Dropping it
/// releases state without native work or sequence-end dispatch.
#[derive(Clone)]
pub(crate) struct ScrollEventController {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(ScrollEventController => Inner, inner);
pub(crate) type WeakScrollEventController = crate::handle::WeakHandle<ScrollEventController>;

impl ScrollEventController {











    crate::signal_methods! {
        pub connect connect_scroll(&ScrollDelta) => [inner.scroll];
    /// Optional application consumer chain stopping at the first true return; it does not
    /// change the controller's handled result or native propagation.
        pub connect_ret connect_consumer(&ScrollDelta, bool) => [inner.consumer];
    }


    crate::signal_methods! {
        pub connect connect_decelerate(&ScrollVelocity) => [inner.decelerate];
        pub disconnect disconnect_begin => [inner.begin];
        pub disconnect disconnect_scroll => [inner.scroll];
        pub disconnect disconnect_consumer => [inner.consumer];
        pub disconnect disconnect_end => [inner.end];
        pub disconnect disconnect_decelerate => [inner.decelerate];
    }
}





