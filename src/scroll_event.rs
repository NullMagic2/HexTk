//! Module: hex_toolkit.scroll_event
//! Purpose: Normalize explicit local scroll events and own recent sequence history.
//! Created: 2026-10-06
//! Architecture: A weak WidgetState gates eligibility; local signals deliver normalized caller
//! scroll streams. Native devices, clocks, propagation and Adjustment mutation are external.
//! Provenance: GTK 3.24.52 gtkeventcontrollerscroll.c/.h (Carlos Garnacho, Red Hat, GTK
//! contributors, LGPL-2.0-or-later); independent Rust. Axis masking follows the source; velocity
//! is logical delta units/second over a 150 ms window. The handled consumer signal is a toolkit
//! extension (GTK3 returns void).

use crate::frame_pacing::NANOSECONDS_PER_SECOND;
use crate::kinetic_scroll::MAX_KINETIC_VELOCITY;
use crate::signal::{HandledSignal, HandlerId, Signal};
use crate::widget::{WeakWidgetState, WidgetError, WidgetState};
use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};

/// Velocity cap shares the kinetic model's admitted logical units/second domain.
pub const MAX_SCROLL_EVENT_VELOCITY: f64 = MAX_KINETIC_VELOCITY;
/// Source recent history capture window, in explicit caller nanoseconds.
pub const SCROLL_EVENT_HISTORY_WINDOW_NS: u64 = 150_000_000;
const VERTICAL_BIT: u8 = 1 << 0;
const HORIZONTAL_BIT: u8 = 1 << 1;
const DISCRETE_BIT: u8 = 1 << 2;
const KINETIC_BIT: u8 = 1 << 3;
const VALID_FLAG_BITS: u8 = VERTICAL_BIT | HORIZONTAL_BIT | DISCRETE_BIT | KINETIC_BIT;

/// Checked source flag bits. Use union or bitwise-or to combine named constants.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScrollEventFlags(u8);

impl ScrollEventFlags {
    pub const NONE: Self = Self(0);
    pub const VERTICAL: Self = Self(VERTICAL_BIT);
    pub const HORIZONTAL: Self = Self(HORIZONTAL_BIT);
    /// Accumulate smooth deltas and emit whole signed steps.
    pub const DISCRETE: Self = Self(DISCRETE_BIT);
    /// Produce recent-history deceleration on a smooth sequence stop.
    pub const KINETIC: Self = Self(KINETIC_BIT);
    pub const BOTH_AXES: Self = Self(VERTICAL_BIT | HORIZONTAL_BIT);

    /// Reject unknown external flag bits.
    pub fn from_bits(bits: u8) -> Result<Self, ScrollEventError> {
        if bits & !VALID_FLAG_BITS != 0 {
            Err(ScrollEventError::InvalidFlags)
        } else {
            Ok(Self(bits))
        }
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Test whether every bit of a named flag is enabled.
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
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
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Explicit input metadata, without raw native source/key/button interpretation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollInput {
    /// Continuous deltas. sequence_capable marks touchpad/trackpoint begin/end
    /// capability; a stop may carry final deltas.
    Smooth {
        dx: f64,
        dy: f64,
        sequence_capable: bool,
        stop: bool,
    },
    /// One normalized wheel step. It does not begin/end a smooth sequence.
    Discrete(ScrollDirection),
}

/// Caller event in one monotonic timeline; equal timestamps are admitted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollEvent {
    pub input: ScrollInput,
    pub timestamp_ns: u64,
}

/// Smooth sequence lifecycle, independent of caller/native gesture ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollEventPhase {
    Idle,
    Active,
}

/// Masked/coalesced delta delivered to scroll handlers, with the original caller event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollDelta {
    pub event: ScrollEvent,
    pub dx: f64,
    pub dy: f64,
}

/// Recent-history velocity in logical units per second, clamped to the kinetic domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollVelocity {
    pub timestamp_ns: u64,
    pub velocity_x: f64,
    pub velocity_y: f64,
}

/// Rejection before any state change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollEventError {
    InvalidFlags,
    /// A smooth delta is not finite.
    InvalidDelta,
    /// Event timestamp precedes the last accepted caller event.
    TimeWentBackwards,
    /// No concrete base owner remains.
    TargetDropped,
    Widget(WidgetError),
}

impl fmt::Display for ScrollEventError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "scroll event rejected: {self:?}")
    }
}

impl std::error::Error for ScrollEventError {}

impl From<WidgetError> for ScrollEventError {
    fn from(error: WidgetError) -> Self {
        Self::Widget(error)
    }
}

#[derive(Clone, Copy)]
struct HistorySample {
    dx: f64,
    dy: f64,
    timestamp_ns: u64,
}

struct State {
    flags: ScrollEventFlags,
    phase: ScrollEventPhase,
    timestamp: Option<u64>,
    remainder: [f64; 2],
    history: Vec<HistorySample>,
}

impl State {
    fn push(&mut self, sample: HistorySample) {
        let cutoff = sample
            .timestamp_ns
            .saturating_sub(SCROLL_EVENT_HISTORY_WINDOW_NS);
        self.history.retain(|item| item.timestamp_ns >= cutoff);
        self.history.push(sample);
    }

    fn velocity(&self, timestamp_ns: u64) -> ScrollVelocity {
        let (x, y) = self
            .history
            .iter()
            .fold((0.0, 0.0), |(x, y), sample| (x + sample.dx, y + sample.dy));
        let span = match (self.history.first(), self.history.last()) {
            (Some(first), Some(last)) => last.timestamp_ns - first.timestamp_ns,
            _ => 0,
        };
        let factor = if span == 0 {
            0.0
        } else {
            NANOSECONDS_PER_SECOND as f64 / span as f64
        };
        let cap = |value: f64| {
            (value * factor).clamp(-MAX_SCROLL_EVENT_VELOCITY, MAX_SCROLL_EVENT_VELOCITY)
        };
        ScrollVelocity {
            timestamp_ns,
            velocity_x: cap(x),
            velocity_y: cap(y),
        }
    }
}

struct Inner {
    widget: WeakWidgetState,
    state: RefCell<State>,
    begin: Signal<()>,
    scroll: Signal<ScrollDelta>,
    consumer: HandledSignal<ScrollDelta>,
    end: Signal<()>,
    decelerate: Signal<ScrollVelocity>,
}

/// Controller owns callbacks/history, not the widget; use weak self-captures. Dropping it
/// releases state without native work or sequence-end dispatch.
#[derive(Clone)]
pub struct ScrollEventController {
    inner: Rc<Inner>,
}

#[derive(Clone)]
pub struct WeakScrollEventController {
    inner: Weak<Inner>,
}

impl WeakScrollEventController {
    pub fn upgrade(&self) -> Option<ScrollEventController> {
        self.inner
            .upgrade()
            .map(|inner| ScrollEventController { inner })
    }
}

impl ScrollEventController {
    /// Attach weakly to one live base state; handling additionally requires interactivity.
    pub fn new(widget: &WidgetState, flags: ScrollEventFlags) -> Result<Self, ScrollEventError> {
        if widget.is_destroyed() {
            return Err(WidgetError::Destroyed.into());
        }
        let state = State {
            flags,
            phase: ScrollEventPhase::Idle,
            timestamp: None,
            remainder: [0.0; 2],
            history: Vec::new(),
        };
        Ok(Self {
            inner: Rc::new(Inner {
                widget: widget.downgrade(),
                state: RefCell::new(state),
                begin: Signal::new(),
                scroll: Signal::new(),
                consumer: HandledSignal::new(),
                end: Signal::new(),
                decelerate: Signal::new(),
            }),
        })
    }

    pub fn downgrade(&self) -> WeakScrollEventController {
        WeakScrollEventController {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn widget(&self) -> Option<WidgetState> {
        self.inner.widget.upgrade()
    }

    pub fn flags(&self) -> ScrollEventFlags {
        self.inner.state.borrow().flags
    }

    pub fn phase(&self) -> ScrollEventPhase {
        self.inner.state.borrow().phase
    }

    /// Replace flags without clearing fractions or history, as GTK does.
    pub fn set_flags(&self, flags: ScrollEventFlags) {
        self.inner.state.borrow_mut().flags = flags;
    }

    /// Cancel sequence/fractions/history without end/deceleration callbacks. The last
    /// timestamp is kept so time cannot go backwards.
    pub fn reset(&self) {
        let mut state = self.inner.state.borrow_mut();
        state.phase = ScrollEventPhase::Idle;
        state.remainder = [0.0; 2];
        state.history.clear();
    }

    /// Run begin, scroll/consumer, end and decelerate stages; state commits before each
    /// stage's callbacks. Returns whether an axis is enabled; disabled events change nothing.
    pub fn handle(&self, event: ScrollEvent) -> Result<bool, ScrollEventError> {
        if let ScrollInput::Smooth { dx, dy, .. } = event.input {
            if !dx.is_finite() || !dy.is_finite() {
                return Err(ScrollEventError::InvalidDelta);
            }
        }
        let widget = self.widget().ok_or(ScrollEventError::TargetDropped)?;
        widget.ensure_interactive()?;
        let flags = {
            let state = self.inner.state.borrow();
            if state
                .timestamp
                .is_some_and(|last| event.timestamp_ns < last)
            {
                return Err(ScrollEventError::TimeWentBackwards);
            }
            state.flags
        };
        if flags.0 & ScrollEventFlags::BOTH_AXES.0 == 0 {
            return Ok(false);
        }
        let (smooth, capable, stop, mut dx, mut dy) = normalized(event.input);
        let begins = {
            let mut state = self.inner.state.borrow_mut();
            state.timestamp = Some(event.timestamp_ns);
            let begins = smooth && capable && state.phase == ScrollEventPhase::Idle;
            if begins {
                state.phase = ScrollEventPhase::Active;
                state.history.clear();
            }
            begins
        };
        if begins {
            self.inner.begin.emit(&());
        }
        if !flags.contains(ScrollEventFlags::HORIZONTAL) {
            dx = 0.0;
        }
        if !flags.contains(ScrollEventFlags::VERTICAL) {
            dy = 0.0;
        }
        {
            let mut state = self.inner.state.borrow_mut();
            if smooth && flags.contains(ScrollEventFlags::DISCRETE) {
                (dx, state.remainder[0]) = discrete_step(state.remainder[0], dx);
                (dy, state.remainder[1]) = discrete_step(state.remainder[1], dy);
            }
            if smooth && flags.contains(ScrollEventFlags::KINETIC) {
                let timestamp_ns = event.timestamp_ns;
                state.push(HistorySample {
                    dx,
                    dy,
                    timestamp_ns,
                });
            }
        }
        if dx != 0.0 || dy != 0.0 {
            let delta = ScrollDelta { event, dx, dy };
            self.inner.scroll.emit(&delta);
            self.inner.consumer.emit_handled(&delta);
        }
        let velocity = {
            let mut state = self.inner.state.borrow_mut();
            if !(smooth && stop && state.phase == ScrollEventPhase::Active) {
                return Ok(true);
            }
            state.phase = ScrollEventPhase::Idle;
            let velocity = flags
                .contains(ScrollEventFlags::KINETIC)
                .then(|| state.velocity(event.timestamp_ns));
            if velocity.is_some() {
                state.history.clear();
            }
            velocity
        };
        self.inner.end.emit(&());
        if let Some(velocity) = velocity {
            self.inner.decelerate.emit(&velocity);
        }
        Ok(true)
    }

    pub fn connect_begin(&self, callback: impl Fn() + 'static) -> HandlerId {
        self.inner.begin.connect(move |_| callback())
    }

    pub fn connect_scroll(&self, callback: impl Fn(&ScrollDelta) + 'static) -> HandlerId {
        self.inner.scroll.connect(callback)
    }

    /// Optional application consumer chain stopping at the first true return; it does not
    /// change the controller's handled result or native propagation.
    pub fn connect_consumer(&self, callback: impl Fn(&ScrollDelta) -> bool + 'static) -> HandlerId {
        self.inner.consumer.connect(callback)
    }

    pub fn connect_end(&self, callback: impl Fn() + 'static) -> HandlerId {
        self.inner.end.connect(move |_| callback())
    }

    pub fn connect_decelerate(&self, callback: impl Fn(&ScrollVelocity) + 'static) -> HandlerId {
        self.inner.decelerate.connect(callback)
    }

    pub fn disconnect_begin(&self, id: HandlerId) -> bool {
        self.inner.begin.disconnect(id)
    }

    pub fn disconnect_scroll(&self, id: HandlerId) -> bool {
        self.inner.scroll.disconnect(id)
    }

    pub fn disconnect_consumer(&self, id: HandlerId) -> bool {
        self.inner.consumer.disconnect(id)
    }

    pub fn disconnect_end(&self, id: HandlerId) -> bool {
        self.inner.end.disconnect(id)
    }

    pub fn disconnect_decelerate(&self, id: HandlerId) -> bool {
        self.inner.decelerate.disconnect(id)
    }
}

/// Returns (smooth, sequence_capable, stop, dx, dy).
fn normalized(input: ScrollInput) -> (bool, bool, bool, f64, f64) {
    match input {
        ScrollInput::Smooth {
            dx,
            dy,
            sequence_capable,
            stop,
        } => (true, sequence_capable, stop, dx, dy),
        ScrollInput::Discrete(direction) => {
            let (dx, dy) = match direction {
                ScrollDirection::Up => (0.0, -1.0),
                ScrollDirection::Down => (0.0, 1.0),
                ScrollDirection::Left => (-1.0, 0.0),
                ScrollDirection::Right => (1.0, 0.0),
            };
            (false, false, false, dx, dy)
        }
    }
}

/// Split an accumulated smooth delta into whole steps and the remaining fraction.
fn discrete_step(remainder: f64, delta: f64) -> (f64, f64) {
    let sum = remainder + delta;
    let steps = sum.trunc();
    (steps, sum - steps)
}
