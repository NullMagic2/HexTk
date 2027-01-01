//! Module: hex_toolkit.level_bar
//! Purpose: Native continuous and discrete level meters with threshold styling.

use crate::box_layout::BoxOrientation;
use crate::container::{CssBoxExtents, draw_css_style_box};
use crate::css::{CssComputedStyle, CssNode, CssSiblingPosition};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::theme::{AccentColor, ThemeColor};
use crate::signal::{HandlerId, Signal};
use crate::widget::{WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const LEVEL_BAR_OFFSET_LOW: &str = "low";
pub const LEVEL_BAR_OFFSET_HIGH: &str = "high";
pub const LEVEL_BAR_OFFSET_FULL: &str = "full";
pub const LEVEL_BAR_DEFAULT_LOW: f64 = 0.25;
pub const LEVEL_BAR_DEFAULT_HIGH: f64 = 0.75;
pub const LEVEL_BAR_DEFAULT_FULL: f64 = 1.0;

#[inline]
fn level_err(kind: ErrorKind, detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, kind, detail) }
fn finite(v: f64) -> Result<(), ToolkitError> { if v.is_finite() { Ok(()) } else { Err(level_err(ErrorKind::InvalidArgument, "non-finite level bar value")) } }
fn bound(v: f64) -> Result<(), ToolkitError> { finite(v)?; if v < 0.0 { Err(level_err(ErrorKind::InvalidArgument, "negative level bar bound")) } else { Ok(()) } }
fn rounded(v: f64) -> i64 { i64::from(v.round() as i32) }

const THICKNESS: i32 = 15;
const GAP: i32 = 3;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LevelBarMode { #[default] Continuous, Discrete }

#[derive(Clone, Debug, PartialEq)]
pub struct LevelBarOffset { pub name: Option<Arc<str>>, pub value: f64 }

fn ensure_offset(offsets: &mut Vec<LevelBarOffset>, name: Option<Arc<str>>, value: f64) {
    if let Some(i) = offsets.iter().position(|o| o.name.as_deref() == name.as_deref()) { offsets.remove(i); }
    let pos = offsets.partition_point(|o| o.value < value);
    offsets.insert(pos, LevelBarOffset { name, value });
}

#[derive(Clone)]
struct State {
    value: f64, minimum: f64, maximum: f64, mode: LevelBarMode,
    orientation: BoxOrientation, inverted: bool, direction: WidgetLayoutDirection,
    offsets: Vec<LevelBarOffset>,
}

impl State {
    fn effective_inverted(&self) -> bool {
        self.inverted ^ (self.orientation == BoxOrientation::Horizontal && self.direction == WidgetLayoutDirection::RightToLeft)
    }
    fn value_class(&self) -> Option<Arc<str>> {
        self.offsets.iter().find(|o| self.value <= o.value)?.name.clone()
    }
    fn num_blocks(&self) -> usize {
        match self.mode { LevelBarMode::Continuous => 1, LevelBarMode::Discrete => (rounded(self.maximum) - rounded(self.minimum)).max(1) as usize }
    }
    fn num_nodes(&self) -> usize { match self.mode { LevelBarMode::Continuous => 2, LevelBarMode::Discrete => self.num_blocks() } }
    fn filled(&self, length: i32) -> i32 {
        let value = self.value;
        match self.mode {
            LevelBarMode::Continuous if self.maximum > self.minimum => {
                let fraction = ((value - self.minimum) / (self.maximum - self.minimum)).clamp(0.0, 1.0);
                (fraction * f64::from(length)).round() as i32
            }
            LevelBarMode::Continuous => 0,
            LevelBarMode::Discrete => {
                let count = self.num_blocks() as i64;
                let filled = (rounded(value) - rounded(self.minimum)).clamp(0, count);
                // At most one visible segment per logical pixel.
                (filled * count.min(i64::from(length)) / count) as i32
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Invalidate { Draw, Resize }

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    offset_changed: Signal<(Option<Arc<str>>, Option<f64>, f64)>,
    class_error: RefCell<Option<ToolkitError>>,
    revision: Cell<u64>,
    palette: Cell<Option<(ThemeColor, ThemeColor, ThemeColor)>>,
    accent: Cell<Option<AccentColor>>,
    colors: RefCell<Vec<(String, AccentColor)>>,
}

#[derive(Clone)]
pub struct LevelBar { inner: Rc<Inner> }

crate::impl_rc_handle!(LevelBar => Inner, inner);
pub type WeakLevelBar = crate::handle::WeakHandle<LevelBar>;

impl Default for LevelBar { fn default() -> Self { Self::new() } }
impl WidgetObject for LevelBar { fn widget_state(&self) -> WidgetState { self.widget() } }

impl LevelBar {
    pub fn new() -> Self {
        let off = |name, value| LevelBarOffset { name: Some(Arc::from(name)), value };
        let bar = Self {
            inner: Rc::new_cyclic(|weak| {
                let widget = WidgetState::with_builtin_class(Rc::new(LevelBarWidgetClass(weak.clone())), "GtkLevelBar", "levelbar");
                let direction = widget.direction();
                Inner {
                    widget,
                    state: RefCell::new(State {
                        value: 0.0, minimum: 0.0, maximum: LEVEL_BAR_DEFAULT_FULL,
                        mode: LevelBarMode::Continuous, orientation: BoxOrientation::Horizontal,
                        inverted: false, direction,
                        offsets: vec![off(LEVEL_BAR_OFFSET_LOW, LEVEL_BAR_DEFAULT_LOW), off(LEVEL_BAR_OFFSET_HIGH, LEVEL_BAR_DEFAULT_HIGH), off(LEVEL_BAR_OFFSET_FULL, LEVEL_BAR_DEFAULT_FULL)],
                    }),
                    offset_changed: Signal::new(), class_error: RefCell::new(None), revision: Cell::new(0),
                    palette: Cell::default(), accent: Cell::default(), colors: RefCell::default(),
                }
            }),
        };
        let w = bar.downgrade();
        bar.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new)).expect("fresh level bar body capture");
        let w = bar.downgrade();
        bar.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(b)) = (c, w.upgrade()) { b.inner.offset_changed.disconnect_all(); }
        }).expect("fresh level bar is live");
        bar.sync_node_classes().expect("fresh level bar node classes");
        bar.widget().style_class().set_accessible_role(crate::accessibility::AccessibleRole::LEVEL_BAR);
        bar
    }

    pub fn new_for_interval(min: f64, max: f64) -> Result<Self, ToolkitError> {
        bound(min)?; bound(max)?;
        let b = Self::new();
        b.set_min_value(min)?;
        b.set_max_value(max)?;
        Ok(b)
    }

    fn sync_node_classes(&self) -> Result<(), ToolkitError> {
        let se = |_| level_err(ErrorKind::Style, "level bar style error");
        let ctx = self.widget().get_style_context().map_err(se)?;
        let (a, r) = match self.orientation() { BoxOrientation::Horizontal => ("horizontal", "vertical"), BoxOrientation::Vertical => ("vertical", "horizontal") };
        ctx.remove_class(r); ctx.add_class(a).map_err(se)?;
        let (a, r) = match self.mode() { LevelBarMode::Continuous => ("continuous", "discrete"), LevelBarMode::Discrete => ("discrete", "continuous") };
        ctx.remove_class(r); ctx.add_class(a).map_err(se)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakLevelBar { crate::handle::RcHandle::downgrade(self) }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn value(&self) -> f64 { self.inner.state.borrow().value }
    pub fn min_value(&self) -> f64 { self.inner.state.borrow().minimum }
    pub fn max_value(&self) -> f64 { self.inner.state.borrow().maximum }
    pub fn mode(&self) -> LevelBarMode { self.inner.state.borrow().mode }
    pub fn orientation(&self) -> BoxOrientation { self.inner.state.borrow().orientation }
    pub fn inverted(&self) -> bool { self.inner.state.borrow().inverted }
    pub fn direction(&self) -> WidgetLayoutDirection { self.inner.state.borrow().direction }
    pub fn offsets(&self) -> Vec<LevelBarOffset> { self.inner.state.borrow().offsets.clone() }
    pub fn effective_inverted(&self) -> bool { self.inner.state.borrow().effective_inverted() }
    pub fn value_class(&self) -> Option<Arc<str>> { self.inner.state.borrow().value_class() }
    pub fn num_blocks(&self) -> usize { self.inner.state.borrow().num_blocks() }
    pub fn num_nodes(&self) -> usize { self.inner.state.borrow().num_nodes() }
    pub fn revision(&self) -> u64 { self.inner.revision.get() }
    pub fn mode_class(&self) -> &'static str { match self.mode() { LevelBarMode::Continuous => "continuous", LevelBarMode::Discrete => "discrete" } }
    pub fn get_offset_value(&self, name: Option<&str>) -> Option<f64> {
        self.inner.state.borrow().offsets.iter().find(|o| o.name.as_deref() == name).map(|o| o.value)
    }
    pub fn disconnect_offset_changed(&self, h: HandlerId) -> bool { self.inner.offset_changed.disconnect(h) }

    fn update(&self, inv: Invalidate, props: &[&'static str], apply: impl FnOnce(&mut State)) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        apply(&mut self.inner.state.borrow_mut());
        if matches!(inv, Invalidate::Resize) { w.queue_resize()?; }
        w.queue_draw()?;
        self.changed(props);
        Ok(())
    }

    fn changed(&self, props: &[&'static str]) {
        self.inner.revision.set(self.inner.revision.get().wrapping_add(1));
        for p in props { self.inner.widget.notify_property(p); }
    }

    /// Override the theme accent. Pass None to follow the theme again.
    pub fn set_accent(&self, accent: Option<AccentColor>) -> Result<(), ToolkitError> {
        if self.inner.accent.replace(accent) != accent { self.inner.widget.queue_draw()?; }
        Ok(())
    }

    /// Color the filled portion when the named offset is active.
    pub fn set_offset_color(&self, name: &str, color: Option<AccentColor>) -> Result<(), ToolkitError> {
        let mut colors = self.inner.colors.borrow_mut();
        let pos = colors.iter().position(|(n, _)| n == name);
        match (pos, color) {
            (Some(i), Some(c)) if colors[i].1 != c => colors[i].1 = c,
            (Some(i), None) => { colors.swap_remove(i); }
            (None, Some(c)) => colors.push((name.to_owned(), c)),
            _ => return Ok(()),
        }
        drop(colors);
        if self.value_class().as_deref() == Some(name) { self.inner.widget.queue_draw()?; }
        Ok(())
    }

    fn accent(&self, st: &State) -> Option<AccentColor> {
        let colors = self.inner.colors.borrow();
        if !colors.is_empty() && let Some(name) = st.value_class()
            && let Some((_, color)) = colors.iter().find(|(n, _)| n == name.as_ref()) {
            return Some(*color);
        }
        self.inner.accent.get()
    }

    pub fn set_value(&self, v: f64) -> Result<(), ToolkitError> {
        finite(v)?;
        let w = &self.inner.widget;
        let mut st = self.inner.state.borrow_mut();
        if st.value == v { return Ok(()); }
        w.ensure_live()?;
        let a = w.allocation();
        let meter = Meter::new(&st, a);
        let old = st.filled(meter.length);
        let color = self.accent(&st);
        let old_class = st.value_class();
        st.value = v;
        let new = st.filled(meter.length);
        let start = if color != self.accent(&st) { 0 } else { old.min(new) };
        let end = old.max(new);
        let class_changed = old_class != st.value_class();
        drop(st);
        if w.is_drawable() && (start < end || class_changed) {
            if self.custom_css()? {
                // Custom sibling selectors can also restyle adjacent blocks.
                w.queue_draw()?;
            } else if start < end {
                let r = meter.damage(start, end);
                w.queue_draw_area(r.x - a.x, r.y - a.y, r.width, r.height)?;
            }
        }
        self.changed(&["value"]);
        Ok(())
    }

    pub fn set_min_value(&self, v: f64) -> Result<(), ToolkitError> {
        bound(v)?;
        let st = self.inner.state.borrow().clone();
        if st.minimum == v { return Ok(()); }
        let raise = st.value < v;
        let props: &[&'static str] = if raise { &["value", "min-value"] } else { &["min-value"] };
        self.update(Invalidate::Resize, props, |s| { s.minimum = v; if raise { s.value = v; } })
    }

    pub fn set_max_value(&self, v: f64) -> Result<(), ToolkitError> {
        bound(v)?;
        let st = self.inner.state.borrow().clone();
        if st.maximum == v { return Ok(()); }
        let lower = st.value > v;
        let mut offsets = st.offsets.clone();
        for o in &st.offsets {
            let adj = if o.value < st.minimum { st.minimum } else { o.value.min(v) };
            if adj != o.value { ensure_offset(&mut offsets, o.name.clone(), adj); }
        }
        let props: &[&'static str] = if lower { &["value", "max-value"] } else { &["max-value"] };
        self.update(Invalidate::Resize, props, |s| { s.maximum = v; if lower { s.value = v; } s.offsets = offsets; })
    }

    pub fn set_mode(&self, m: LevelBarMode) -> Result<(), ToolkitError> {
        if self.mode() == m { return Ok(()); }
        self.update(Invalidate::Resize, &["mode"], |s| s.mode = m)?;
        self.sync_node_classes()
    }
    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        if self.orientation() == o { return Ok(()); }
        self.update(Invalidate::Resize, &["orientation"], |s| s.orientation = o)?;
        self.sync_node_classes()
    }
    pub fn set_inverted(&self, v: bool) -> Result<(), ToolkitError> {
        if self.inverted() == v { return Ok(()); }
        self.update(Invalidate::Draw, &["inverted"], |s| s.inverted = v)
    }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        if self.direction() == d { return Ok(()); }
        self.update(Invalidate::Draw, &[], |s| s.direction = d)
    }

    pub fn add_offset_value(&self, name: Option<&str>, v: f64) -> Result<(), ToolkitError> {
        finite(v)?;
        if v < self.min_value() || v > self.max_value() {
            return Err(level_err(ErrorKind::InvalidArgument, "level bar offset outside interval"));
        }
        let prev = self.get_offset_value(name);
        if prev == Some(v) { return Ok(()); }
        let name: Option<Arc<str>> = name.map(Arc::from);
        self.update(Invalidate::Draw, &[], |s| ensure_offset(&mut s.offsets, name.clone(), v))?;
        self.inner.offset_changed.emit(&(name, prev, v));
        Ok(())
    }

    pub fn remove_offset_value(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        let Some(i) = self.inner.state.borrow().offsets.iter().position(|o| o.name.as_deref() == name) else { return Ok(()); };
        self.update(Invalidate::Draw, &[], |s| { s.offsets.remove(i); })
    }

    fn custom_css(&self) -> Result<bool, ToolkitError> {
        Ok(self.inner.widget.get_style_context()?.may_style_level_bar())
    }

    // Preserve positional and sibling selectors for custom stylesheets. Classic
    // needs no CSS node tree or per-block style resolution.
    fn node_styles(&self, st: &State, ctx: &WidgetDrawContext, a: &mut GdkRectangle) -> Result<Vec<CssComputedStyle>, ToolkitError> {
        let style = self.inner.widget.get_style_context()?;
        let flags = style.get_state();
        let trough = style.capture()?.child("trough", &[], flags)?;
        let t = trough.computed();
        let content = CssBoxExtents::of_style(&t)?.content_box(*a);
        draw_css_style_box(t, ctx, *a)?;
        *a = content;
        let m = Meter::new(st, content);
        let (count, filled) = if m.discrete { (m.count, st.filled(m.length)) } else { (2, 1) };
        let vc = st.value_class();
        let mut active = vec!["filled"];
        active.extend(vc.as_deref());
        let classes = |i| -> &[&str] {
            let logical = if st.effective_inverted() { count - 1 - i } else { i };
            if logical < filled { &active } else { &["empty"] }
        };
        let nodes = (0..count).map(|i| CssNode::new("block", None, classes(i), flags.css_state())).collect::<Result<Vec<_>, _>>()?;
        let mut styles = Vec::with_capacity(nodes.len());
        for i in 0..count {
            let pos = CssSiblingPosition::new(i as u32, count as u32)?;
            let b = trough.clone().child("block", classes(i), flags)?.with_siblings(&nodes, pos, flags)?;
            styles.push(b.computed());
        }
        if st.effective_inverted() { styles.reverse(); }
        Ok(styles)
    }

    fn paint(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let w = &self.inner.widget;
        let st = self.inner.state.borrow();
        let mut a = w.allocation();
        if w.get_style_context()?.has_class("compact") && st.orientation == BoxOrientation::Horizontal {
            a.y += (a.height - 7).max(0) / 2;
            a.height = a.height.min(7);
        }
        let blocks = if self.custom_css()? { self.node_styles(&st,ctx,&mut a)? } else { Vec::new() };
        let m = Meter::new(&st, a);
        if m.length == 0 { return Ok(()); }
        let filled = st.filled(m.length);
        let (fill, track, rim) = if let Some(colors) = self.inner.palette.get() {
            colors
        } else {
            let css = w.get_style_context()?.capture()?.computed();
            if css.background.alpha() > 0.0 {
                let colors = (ThemeColor(css.color.to_pixel()), ThemeColor(css.background.to_pixel()), ThemeColor(css.border.to_pixel()));
                self.inner.palette.set(Some(colors));
                colors
            } else {
                crate::theme::current_theme().level_bar_colors()
            }
        };
        let color = self.accent(&st).map_or(fill, AccentColor::base);
        let fx = crate::effects::current_effect_settings();
        let bevel = fx.effective_gradients().needs_gradient_pass() && w.is_sensitive();
        let color = if w.is_sensitive() { color } else { color.mix(track, 0.60) };
        let radius = if !fx.effective_rounded_corners() { 0.0 } else if m.discrete { 3.0 } else { 7.0 };
        let paint = |r: GdkRectangle, i: i32, lit: bool| -> Result<(), ToolkitError> {
            if r.width <= 0 || r.height <= 0 { return Ok(()); }
            let bounds = PixelRect::new(r.x.into(), r.y.into(), r.width as u32, r.height as u32)?;
            if bounds.intersection(ctx.clip).is_none() { return Ok(()); }
            if let Some(style) = blocks.get(i as usize)
                && (style.background.alpha() > 0.0 || style.background_image.is_some() || style.border_width > 0) {
                return draw_css_style_box(style.clone(),ctx,r);
            }
            // Anchor the gradient to the track so vertical changes do not
            // alter colors in the undamaged part of the fill.
            let (y, h) = if m.discrete { (r.y, r.height) } else { (m.rect.y, m.rect.height) };
            if lit && bevel && ctx.fill_rounded_vertical_gradient(bounds, [radius;4],
                color.mix(ThemeColor::WHITE,0.85).pixel(), color.pixel(), color.mix(ThemeColor::BLACK,0.10).pixel(),
                f64::from(y), f64::from(y) + f64::from(h), 0.28)? {
                ctx.fill_rounded_box(bounds, radius, crate::surface::RgbaPixel::TRANSPARENT, 1, color.mix(ThemeColor::BLACK,0.12).pixel())?;
                return Ok(());
            }
            let fill = if lit { color } else { track }.pixel();
            if !ctx.fill_rounded_box(bounds, radius, fill, u32::from(!lit), rim.pixel())? { ctx.fill(bounds,fill)?; }
            Ok(())
        };
        if m.discrete {
            for i in 0..m.count { paint(m.slice(i,i+1),i,i<filled)?; }
        } else {
            paint(m.rect,1,false)?;
            if filled > 0 { paint(m.slice(0,filled),0,true)?; }
        }
        Ok(())
    }
}

// All coordinates are logical. A unit is a pixel in continuous mode and
// one tile in discrete mode. Drawing and damage share the same boundaries.
struct Meter {
    rect: GdkRectangle,
    horizontal: bool,
    inverted: bool,
    discrete: bool,
    length: i32,
    count: i32,
    gap: i32,
}
impl Meter {
    fn new(st: &State, mut rect: GdkRectangle) -> Self {
        let horizontal = st.orientation == BoxOrientation::Horizontal;
        let (length, origin, cross) = if horizontal { (rect.width, &mut rect.y, &mut rect.height) }
            else { (rect.height, &mut rect.x, &mut rect.width) };
        *origin += (*cross - THICKNESS).max(0) / 2;
        *cross = (*cross).min(THICKNESS);
        let length = length.max(0);
        let discrete = st.mode == LevelBarMode::Discrete;
        let count = if discrete { (st.num_blocks() as i32).min(length) } else { length };
        let gap = if count > 0 { (length / count - 1).min(GAP) } else { 0 };
        Self { rect, horizontal, inverted:st.effective_inverted(), discrete, length, count, gap }
    }
    fn slice(&self, start:i32, end:i32) -> GdkRectangle {
        let edge = |i| i64::from(i) * (i64::from(self.length) + i64::from(self.gap)) / i64::from(self.count);
        let (a, b) = (edge(start) as i32, (edge(end) - i64::from(self.gap)) as i32);
        let pos = if self.inverted { self.length-b } else { a };
        let mut r = self.rect;
        if self.horizontal { r.x+=pos; r.width=b-a; } else { r.y+=pos; r.height=b-a; }
        r
    }
    fn damage(&self, start:i32, end:i32) -> GdkRectangle {
        // Both ends change curvature until the fill reaches its diameter.
        let from = if self.discrete { start } else if start < THICKNESS { 0 } else { start - (THICKNESS + 1) / 2 };
        self.slice(from, end)
    }
}

struct LevelBarWidgetClass(Weak<Inner>);
impl LevelBarWidgetClass {
    fn owner(&self) -> Option<LevelBar> { self.0.upgrade().map(|inner| LevelBar { inner }) }
}

impl WidgetClass for LevelBarWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize {
        let Some(bar) = self.owner() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        let st = bar.inner.state.borrow();
        if (axis == WidgetLayoutAxis::Horizontal) == (st.orientation == BoxOrientation::Horizontal) {
            WidgetAxisSize { minimum: (st.num_blocks() as i32).clamp(THICKNESS,120), natural: 160 }
        } else { WidgetAxisSize { minimum: THICKNESS, natural: THICKNESS } }
    }
    fn style_updated(&self, _: &WidgetState) {
        if let Some(inner) = self.0.upgrade() { inner.palette.set(None); }
    }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(b) = self.owner() && let Err(e) = b.set_direction(w.direction()) { b.inner.class_error.replace(Some(e)); }
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let bar = self.owner().ok_or_else(|| level_err(ErrorKind::Stale, "level bar destroyed"))?;
        bar.paint(&draw.context)?;
        Ok(false)
    }
}
