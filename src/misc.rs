//! Deprecated `Misc` alignment/padding base and vector `Arrow` widget.

use crate::color::ProfiledColor;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::signal::{HandlerId, Signal};
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::VectorFill;
use crate::widget::{WidgetClass, WidgetState};
use crate::widget_layout::{FrameShadowType, WidgetAxisSize, WidgetLayoutDirection};
use crate::widget_object::WidgetObject;
use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const MIN_ARROW_SIZE: i32 = 15;
pub(crate) const DEFAULT_ARROW_SCALING: f64 = 0.7;
const CENTER: f64 = 0.5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArrowType { Up, Down, Left, Right, None }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ArrowMetrics {
    pub scaling: f64,
    pub border: [i32; 4],
}

impl Default for ArrowMetrics {
    fn default() -> Self { Self { scaling: DEFAULT_ARROW_SCALING, border: [0; 4] } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MiscValue { Fraction(f32), Pixels(i32) }

#[derive(Clone, Copy)]
struct MiscState { xalign: f32, yalign: f32, xpad: i32, ypad: i32 }

#[derive(Clone, Copy)]
struct ArrowState { direction: ArrowType, shadow: FrameShadowType, metrics: ArrowMetrics }

struct Inner {
    widget: WidgetState,
    state: Cell<MiscState>,
    arrow: Cell<Option<ArrowState>>,
    changed: Signal<&'static str>,
}

impl Drop for Inner { fn drop(&mut self) { self.widget.destroy(); } }

fn invalid_value() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "misc: invalid value")
}

struct MiscClass(Weak<Inner>);

impl MiscClass {
    fn measure(&self, horizontal: bool) -> WidgetAxisSize {
        let Some(inner) = self.0.upgrade() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        let state = inner.state.get();
        let pad = if horizontal { state.xpad } else { state.ypad };
        let arrow = inner.arrow.get();
        let base = if arrow.is_some() { MIN_ARROW_SIZE } else { 0 };
        let border = arrow.map_or(0, |a| {
            let (i, j) = if horizontal { (1, 3) } else { (0, 2) };
            a.metrics.border[i].saturating_add(a.metrics.border[j])
        });
        let size = base.saturating_add(pad.saturating_mul(2)).saturating_add(border);
        WidgetAxisSize { minimum: size, natural: size }
    }
}

impl WidgetClass for MiscClass {
    fn draw_checked(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(inner) = self.0.upgrade().filter(|i| i.arrow.get().is_some()) else { return Ok(false); };
        let render_err = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let style = draw.widget.get_style_context()
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))))?
            .capture().map_err(render_err)?;
        if let Some(fill) = (Arrow { misc: Misc(inner) }).paint(draw.widget.allocation(), style.computed().color, FlattenOptions::default()).map_err(render_err)? {
            draw.context.paint_vector_fills(&[fill.unclipped()]).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        }
        Ok(false)
    }
    fn get_preferred_width(&self, _w: &WidgetState) -> WidgetAxisSize { self.measure(true) }
    fn get_preferred_height(&self, _w: &WidgetState) -> WidgetAxisSize { self.measure(false) }
    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, _b: i32) -> Result<(), ToolkitError> { w.set_allocation(rect) }
}

#[derive(Clone)]
pub struct Misc(Rc<Inner>);

impl Default for Misc { fn default() -> Self { Self::new() } }
impl WidgetObject for Misc { fn widget_state(&self) -> WidgetState { self.widget() } }

impl Misc {
    pub fn new() -> Self {
        Self(Rc::new_cyclic(|weak| Inner {
            widget: WidgetState::with_builtin_class(Rc::new(MiscClass(weak.clone())), "GtkMisc", "widget"),
            state: Cell::new(MiscState { xalign: 0.5, yalign: 0.5, xpad: 0, ypad: 0 }),
            arrow: Cell::new(None),
            changed: Signal::new(),
        }))
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn get_alignment(&self) -> (f32, f32) { let s = self.0.state.get(); (s.xalign, s.yalign) }
    pub fn get_padding(&self) -> (i32, i32) { let s = self.0.state.get(); (s.xpad, s.ypad) }

    fn notify(&self, properties: &[&'static str]) {
        let _freeze = self.widget().freeze_notify();
        for p in properties {
            self.widget().notify_property(p);
            self.0.changed.emit(p);
        }
    }

    pub fn set_alignment(&self, xalign: f32, yalign: f32) {
        if self.widget().is_destroyed() { return; }
        let mut s = self.0.state.get();
        let (x, y) = (crate::widget::clamp_unit_f32(xalign), crate::widget::clamp_unit_f32(yalign));
        let mut props = Vec::new();
        if s.xalign != x { s.xalign = x; props.push("xalign"); }
        if s.yalign != y { s.yalign = y; props.push("yalign"); }
        self.0.state.set(s);
        self.notify(&props);
    }

    pub fn set_padding(&self, xpad: i32, ypad: i32) {
        if self.widget().is_destroyed() { return; }
        let mut s = self.0.state.get();
        let (x, y) = (xpad.max(0), ypad.max(0));
        let mut props = Vec::new();
        if s.xpad != x { s.xpad = i32::from(x as u16); props.push("xpad"); }
        if s.ypad != y { s.ypad = i32::from(y as u16); props.push("ypad"); }
        self.0.state.set(s);
        self.notify(&props);
    }

    pub fn get_property(&self, name: &str) -> Result<MiscValue, ToolkitError> {
        let s = self.0.state.get();
        match name {
            "xalign" => Ok(MiscValue::Fraction(s.xalign)),
            "yalign" => Ok(MiscValue::Fraction(s.yalign)),
            "xpad" => Ok(MiscValue::Pixels(s.xpad)),
            "ypad" => Ok(MiscValue::Pixels(s.ypad)),
            _ => Err(invalid_value()),
        }
    }

    pub fn set_property(&self, name: &str, value: MiscValue) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(invalid_value()); }
        let s = self.0.state.get();
        let _freeze = self.widget().freeze_notify();
        let out_of_range = |v: f32| !(0.0..=1.0).contains(&v);
        let (prop, res) = match (name, value) {
            ("xalign", MiscValue::Fraction(v)) if out_of_range(v) => ("xalign", Err(invalid_value())),
            ("yalign", MiscValue::Fraction(v)) if out_of_range(v) => ("yalign", Err(invalid_value())),
            ("xalign", MiscValue::Fraction(v)) => { self.set_alignment(v, s.yalign); ("xalign", Ok(())) }
            ("yalign", MiscValue::Fraction(v)) => { self.set_alignment(s.xalign, v); ("yalign", Ok(())) }
            ("xpad", MiscValue::Pixels(v)) => { self.set_padding(v, s.ypad); ("xpad", Ok(())) }
            ("ypad", MiscValue::Pixels(v)) => { self.set_padding(s.xpad, v); ("ypad", Ok(())) }
            _ => return Err(invalid_value()),
        };
        self.widget().notify_property(prop);
        res
    }

    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect_changed(&self, handler: HandlerId) -> bool { self.0.changed.disconnect(handler) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArrowValue { Direction(ArrowType), Shadow(FrameShadowType) }

#[derive(Clone)]
pub struct Arrow { misc: Misc }

impl WidgetObject for Arrow { fn widget_state(&self) -> WidgetState { self.widget() } }

impl Arrow {
    pub fn new(direction: ArrowType, shadow: FrameShadowType) -> Self {
        let misc = Misc::new();
        misc.widget().set_constructed_type("GtkArrow", "widget");
        misc.0.arrow.set(Some(ArrowState { direction, shadow, metrics: ArrowMetrics::default() }));
        Self { misc }
    }

    pub fn misc(&self) -> Misc { self.misc.clone() }
    pub fn widget(&self) -> WidgetState { self.misc.widget() }
    fn state(&self) -> ArrowState { self.misc.0.arrow.get().expect("arrow state") }
    pub fn arrow_type(&self) -> ArrowType { self.state().direction }
    pub fn shadow_type(&self) -> FrameShadowType { self.state().shadow }

    pub fn set(&self, direction: ArrowType, shadow: FrameShadowType) {
        if self.widget().is_destroyed() { return; }
        let mut a = self.state();
        let mut props = Vec::new();
        if a.direction != direction { a.direction = direction; props.push("arrow-type"); }
        if a.shadow != shadow { a.shadow = shadow; props.push("shadow-type"); }
        self.misc.0.arrow.set(Some(a));
        self.misc.notify(&props);
    }

    pub fn get_property(&self, name: &str) -> Result<ArrowValue, ToolkitError> {
        match name {
            "arrow-type" => Ok(ArrowValue::Direction(self.arrow_type())),
            "shadow-type" => Ok(ArrowValue::Shadow(self.shadow_type())),
            _ => Err(invalid_value()),
        }
    }

    pub fn set_property(&self, name: &str, value: ArrowValue) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(invalid_value()); }
        let _freeze = self.widget().freeze_notify();
        let prop = match (name, value) {
            ("arrow-type", ArrowValue::Direction(v)) => { self.set(v, self.shadow_type()); "arrow-type" }
            ("shadow-type", ArrowValue::Shadow(v)) => { self.set(self.arrow_type(), v); "shadow-type" }
            _ => return Err(invalid_value()),
        };
        self.widget().notify_property(prop);
        Ok(())
    }

    pub fn paint(&self, allocation: GdkRectangle, color: ProfiledColor, flatten: FlattenOptions) -> Result<Option<VectorFill>, ToolkitError> {
        if allocation.width < 0 || allocation.height < 0 { return Err(invalid_value()); }
        let arrow = self.state();
        let s = self.misc.0.state.get();
        let b = arrow.metrics.border.map(i64::from);
        let (left, top) = (i64::from(s.xpad) + b[3], i64::from(s.ypad) + b[0]);
        let width = i64::from(allocation.width) - left - i64::from(s.xpad) - b[1];
        let height = i64::from(allocation.height) - top - i64::from(s.ypad) - b[2];
        if width <= 0 || height <= 0 { return Ok(None); }
        let extent = (width.min(height) as f64 * arrow.metrics.scaling).trunc();
        if extent <= 0.0 { return Ok(None); }
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let xalign = if rtl { 1.0 - s.xalign } else { s.xalign };
        let dir = match (rtl, arrow.direction) {
            (true, ArrowType::Left) => ArrowType::Right,
            (true, ArrowType::Right) => ArrowType::Left,
            (_, d) => d,
        };
        let x = f64::from(allocation.x) + left as f64 + (width as f64 - extent) * f64::from(xalign);
        let y = f64::from(allocation.y) + top as f64 + (height as f64 - extent) * f64::from(s.yalign);
        let points = match dir {
            ArrowType::Up => [(x, y + extent), (x + extent * CENTER, y), (x + extent, y + extent)],
            ArrowType::Down => [(x, y), (x + extent, y), (x + extent * CENTER, y + extent)],
            ArrowType::Left => [(x + extent, y), (x + extent, y + extent), (x, y + extent * CENTER)],
            ArrowType::Right => [(x, y), (x + extent, y + extent * CENTER), (x, y + extent)],
            ArrowType::None => return Ok(None),
        };
        let path_err = |e: &dyn std::fmt::Display| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Io, format!("misc: path: {:?}", e.to_string()));
        let mut path = PathBuilder::new();
        for (i, (px, py)) in points.into_iter().enumerate() {
            let pt = PathPoint::new(px, py).map_err(|e| path_err(&e))?;
            path.push(if i == 0 { PathCommand::Move(pt) } else { PathCommand::Line(pt) }).map_err(|e| path_err(&e))?;
        }
        path.push(PathCommand::Close).map_err(|e| path_err(&e))?;
        let flat = path.snapshot().flatten(flatten).map_err(|e| path_err(&e))?;
        Ok(Some(VectorFill { path: Arc::new(flat), color, rule: PathFillRule::NonZero }))
    }
}
