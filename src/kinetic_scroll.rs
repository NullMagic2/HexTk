//! Module: hex_toolkit.kinetic_scroll
//! Purpose: Evolve fractional kinetic scrolling axes for both widgets and the compositor thread.
//! Created: 2026-10-06
//! Architecture: Caller monotonic time advances Send+Sync axis motion with no clocks, widgets,
//! callbacks, or host I/O. Implements exponential velocity decay inside bounds and critically
//! damped spring return when overshooting either edge.

#![deny(unsafe_code)]

/// Exponential friction factor (1/s) during free deceleration inside scroll bounds.
pub const DECELERATION_FRICTION: f64 = 4.0;
/// Critically damped spring friction factor (1/s) during edge overshoot return.
pub const OVERSHOOT_FRICTION: f64 = 20.0;
/// Maximum overshoot excursion in logical pixels before clamping.
pub const OVERSHOOT_DISTANCE: f64 = 100.0;

const MIN_VELOCITY_EPSILON: f64 = 1.0;
const MIN_STEP_EPSILON: f64 = 1.0;
const MIN_OVERSHOOT_EPSILON: f64 = 0.1;

/// Active physical phase of a single kinetic scrolling axis.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KineticPhase {
    /// Exponential velocity decay inside the normal scroll range.
    Decelerating,
    /// Critically damped spring return toward the nearest scroll bound.
    Overshooting,
    /// Settled or explicitly stopped; later ticks are no-ops.
    Finished,
}

/// Pure Send+Sync 1D kinetic scrolling integrator driven by explicit elapsed seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KineticAxis {
    phase: KineticPhase,
    lower: f64,
    upper: f64,
    c1: f64,
    c2: f64,
    equilibrium: f64,
    time: f64,
    pub position: f64,
    pub velocity: f64,
}

impl KineticAxis {
    pub fn new(lower: f64, upper: f64, position: f64, velocity: f64) -> Self {
        let upper = upper.max(lower);
        let mut axis = Self {
            phase: KineticPhase::Decelerating,
            lower,
            upper,
            c1: position + velocity / DECELERATION_FRICTION,
            c2: -velocity / DECELERATION_FRICTION,
            equilibrium: 0.0,
            time: 0.0,
            position,
            velocity,
        };
        if position < lower {
            axis.overshoot(lower, position, velocity);
        } else if position > upper {
            axis.overshoot(upper, position, velocity);
        } else if velocity.abs() < MIN_VELOCITY_EPSILON {
            axis.phase = KineticPhase::Finished;
            axis.velocity = 0.0;
        }
        axis
    }

    pub const fn phase(&self) -> KineticPhase {
        self.phase
    }

    pub const fn position(&self) -> f64 {
        self.position
    }

    pub const fn velocity(&self) -> f64 {
        self.velocity
    }

    pub const fn is_finished(&self) -> bool {
        matches!(self.phase, KineticPhase::Finished)
    }

    fn overshoot(&mut self, eq: f64, pos: f64, vel: f64) {
        self.phase = KineticPhase::Overshooting;
        self.equilibrium = eq;
        self.c1 = pos - eq;
        self.c2 = vel + OVERSHOOT_FRICTION / 2.0 * self.c1;
        self.time = 0.0;
    }

    /// Advances the axis by delta_seconds; returns true while motion remains active.
    pub fn tick(&mut self, delta_seconds: f64) -> bool {
        if !delta_seconds.is_finite() || delta_seconds < 0.0 {
            return !self.is_finished();
        }
        match self.phase {
            KineticPhase::Decelerating => {
                let (old_pos, old_t) = (self.position, self.time);
                self.time += delta_seconds;
                let exp = (-DECELERATION_FRICTION * self.time).exp();
                self.position = self.c1 + self.c2 * exp;
                self.velocity = -DECELERATION_FRICTION * self.c2 * exp;
                if self.position < self.lower {
                    self.overshoot(self.lower, self.position, self.velocity);
                } else if self.position > self.upper {
                    self.overshoot(self.upper, self.position, self.velocity);
                } else if self.velocity.abs() < MIN_VELOCITY_EPSILON
                    || (old_t != 0.0
                        && delta_seconds > 0.0
                        && (self.position - old_pos).abs() < MIN_STEP_EPSILON)
                {
                    self.phase = KineticPhase::Finished;
                    self.position = self.position.round();
                    self.velocity = 0.0;
                }
            }
            KineticPhase::Overshooting => {
                self.time += delta_seconds;
                let exp = (-OVERSHOOT_FRICTION / 2.0 * self.time).exp();
                let mut disp = exp * (self.c1 + self.c2 * self.time);
                let lim = OVERSHOOT_DISTANCE / 2.0;
                if disp.abs() > lim {
                    disp = disp.clamp(-lim, lim);
                    self.overshoot(self.equilibrium, self.equilibrium + disp, 0.0);
                } else {
                    self.velocity = self.c2 * exp - OVERSHOOT_FRICTION / 2.0 * disp;
                }
                self.position = self.equilibrium + disp;
                if disp.abs() < MIN_OVERSHOOT_EPSILON {
                    self.phase = KineticPhase::Finished;
                    self.position = self.equilibrium;
                    self.velocity = 0.0;
                }
            }
            KineticPhase::Finished => {}
        }
        !self.is_finished()
    }
}

/// Two-axis kinetic scroll state evaluated directly on the compositor thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KineticScroll2D {
    pub x: Option<KineticAxis>,
    pub y: Option<KineticAxis>,
}

impl KineticScroll2D {
    pub fn new(x: Option<KineticAxis>, y: Option<KineticAxis>) -> Self {
        Self { x, y }
    }

    pub fn vertical(lower: f64, upper: f64, position: f64, velocity: f64) -> Self {
        Self {
            x: None,
            y: Some(KineticAxis::new(lower, upper, position, velocity)),
        }
    }

    pub fn horizontal(lower: f64, upper: f64, position: f64, velocity: f64) -> Self {
        Self {
            x: Some(KineticAxis::new(lower, upper, position, velocity)),
            y: None,
        }
    }

    /// Advances both active axes by delta_seconds; returns true while either axis is moving.
    pub fn tick(&mut self, delta_seconds: f64) -> bool {
        let mut active = false;
        if let Some(axis) = &mut self.x {
            active |= axis.tick(delta_seconds);
        }
        if let Some(axis) = &mut self.y {
            active |= axis.tick(delta_seconds);
        }
        active
    }

    pub fn offset(&self) -> [f32; 2] {
        [
            self.x.map_or(0.0, |a| a.position as f32),
            self.y.map_or(0.0, |a| a.position as f32),
        ]
    }

    pub fn is_finished(&self) -> bool {
        self.x.is_none_or(|a| a.is_finished()) && self.y.is_none_or(|a| a.is_finished())
    }
}
