//! Module: hex_toolkit.level_bar
//! Purpose: Own finite source-derived levels/offsets and actual block geometry.

use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::container::{CssBoxExtents, draw_css_style_box};
use crate::css::{CssComputedStyle, CssNode, CssSiblingPosition};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::layout::RequestedSize;
use crate::signal::{HandlerId, Signal};
use crate::widget::{WidgetChange, WidgetClass, WidgetDraw, WidgetState};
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
fn pixels(v: u64) -> Result<u32, ToolkitError> { u32::try_from(v).map_err(|_| level_err(ErrorKind::Overflow, "level bar arithmetic overflow")) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LevelBarMode { #[default] Continuous, Discrete }

#[derive(Clone, Debug, PartialEq)]
pub struct LevelBarOffset { pub name: Option<Arc<str>>, pub value: f64 }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LevelBarInsets { pub left: u32, pub right: u32, pub top: u32, pub bottom: u32 }
impl LevelBarInsets { fn sums(self) -> (u64, u64) { (u64::from(self.left) + u64::from(self.right), u64::from(self.top) + u64::from(self.bottom)) } }

#[derive(Clone, Copy)]
struct BlockMetrics { min_w: u32, min_h: u32 }
struct LayoutMetrics { blocks: Vec<BlockMetrics>, insets: LevelBarInsets, min_w: u32, min_h: u32 }
struct BlockAlloc { node_index: usize, bounds: PixelRect }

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
        self.offsets.iter().enumerate().find_map(|(i, o)| {
            (self.value <= o.value && (i == 0 || self.offsets[i - 1].value < self.value)).then(|| o.name.clone()).flatten()
        })
    }
    fn num_blocks(&self) -> usize {
        match self.mode { LevelBarMode::Continuous => 1, LevelBarMode::Discrete => (rounded(self.maximum) - rounded(self.minimum)).max(1) as usize }
    }
    fn num_nodes(&self) -> usize { match self.mode { LevelBarMode::Continuous => 2, LevelBarMode::Discrete => self.num_blocks() } }
    fn num_filled(&self) -> usize {
        match self.mode {
            LevelBarMode::Continuous => 1,
            LevelBarMode::Discrete => ((rounded(self.value) - rounded(self.minimum)).max(0) as usize).min(self.num_blocks()),
        }
    }
    fn node_filled(&self, i: usize) -> bool {
        let (c, f) = (self.num_nodes(), self.num_filled());
        if self.effective_inverted() { i >= c - f } else { i < f }
    }
}

#[derive(Clone, Copy)]
enum Invalidate { Draw, Allocate, Resize }

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    offset_changed: Signal<(Option<Arc<str>>, Option<f64>, f64)>,
    class_error: RefCell<Option<ToolkitError>>,
    revision: Cell<u64>,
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
        match inv { Invalidate::Resize => w.queue_resize()?, Invalidate::Allocate => w.queue_allocate()?, Invalidate::Draw => {} }
        w.queue_draw()?;
        apply(&mut self.inner.state.borrow_mut());
        self.inner.revision.set(self.inner.revision.get().wrapping_add(1));
        for p in props { w.notify_property(p); }
        Ok(())
    }

    pub fn set_value(&self, v: f64) -> Result<(), ToolkitError> {
        finite(v)?;
        if self.value() == v { return Ok(()); }
        self.update(Invalidate::Allocate, &["value"], |s| s.value = v)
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
        self.update(Invalidate::Resize, &["inverted"], |s| s.inverted = v)
    }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        if self.direction() == d { return Ok(()); }
        self.update(Invalidate::Allocate, &[], |s| s.direction = d)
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

    fn measure_internal(&self, m: &LayoutMetrics) -> Result<BoxMeasurement, ToolkitError> {
        let st = self.inner.state.borrow();
        let max_b = largest_block(m, &st)?;
        let count = st.num_blocks() as u64;
        let (w, h) = (u64::from(max_b.min_w), u64::from(max_b.min_h));
        let (hx, vx) = match st.orientation { BoxOrientation::Horizontal => (w * count, h), BoxOrientation::Vertical => (w, h * count) };
        let (hi, vi) = m.insets.sums();
        let (hw, vh) = (pixels(hx.max(u64::from(m.min_w)) + hi)?, pixels(vx.max(u64::from(m.min_h)) + vi)?);
        Ok(BoxMeasurement { horizontal: RequestedSize::new(hw, hw)?, vertical: RequestedSize::new(vh, vh)? })
    }

    fn allocate_internal(&self, bounds: PixelRect, m: &LayoutMetrics) -> Result<Vec<BlockAlloc>, ToolkitError> {
        self.measure_internal(m)?;
        let st = self.inner.state.borrow().clone();
        let max_b = largest_block(m, &st)?;
        let (hi, vi) = m.insets.sums();
        let (w, h) = (u64::from(bounds.width()).saturating_sub(hi) as u32, u64::from(bounds.height()).saturating_sub(vi) as u32);
        let off = |o: i64, d: i64| o.checked_add(d).ok_or_else(|| level_err(ErrorKind::Overflow, "level bar arithmetic overflow"));
        let (x, y) = (off(bounds.x(), i64::from(m.insets.left))?, off(bounds.y(), i64::from(m.insets.top))?);
        let trough = PixelRect::new(x, y, w, h)?;
        let horiz = st.orientation == BoxOrientation::Horizontal;
        let inv = st.effective_inverted();
        let mut blocks = Vec::with_capacity(st.num_nodes());
        match st.mode {
            LevelBarMode::Continuous => {
                blocks.push(BlockAlloc { node_index: if inv { 0 } else { 1 }, bounds: trough });
                if st.value != 0.0 {
                    let frac = (st.value - st.minimum) / (st.maximum - st.minimum);
                    if !frac.is_finite() { return Err(level_err(ErrorKind::InvalidGeometry, "undefined level bar fill")); }
                    let fi = if inv { 1 } else { 0 };
                    let (full, min) = if horiz { (w, m.blocks[fi].min_w) } else { (h, m.blocks[fi].min_h) };
                    let scaled = (f64::from(full) * frac).floor();
                    if scaled < f64::from(i32::MIN) || scaled > f64::from(i32::MAX) {
                        return Err(level_err(ErrorKind::InvalidArgument, "level bar numeric domain"));
                    }
                    let main = (scaled as i32).max(min as i32) as u32;
                    let shift = if inv { i64::from(full) - i64::from(main) } else { 0 };
                    let r = if horiz { PixelRect::new(off(x, shift)?, y, main, h)? } else { PixelRect::new(x, off(y, shift)?, w, main)? };
                    blocks.push(BlockAlloc { node_index: fi, bounds: r });
                }
            }
            LevelBarMode::Discrete => {
                let count = st.num_blocks();
                let (bw, bh) = if horiz { (max_b.min_w.max(w / count as u32), h) } else { (w, max_b.min_h.max(h / count as u32)) };
                for i in 0..count {
                    let r = if horiz { PixelRect::new(off(x, i64::from(bw) * i as i64)?, y, bw, bh)? }
                            else { PixelRect::new(x, off(y, i64::from(bh) * i as i64)?, bw, bh)? };
                    blocks.push(BlockAlloc { node_index: i, bounds: r });
                }
            }
        }
        Ok(blocks)
    }

    fn node_styles(&self) -> Result<(CssComputedStyle, Vec<CssComputedStyle>), ToolkitError> {
        let se = || level_err(ErrorKind::Style, "level bar style error");
        let w = self.widget();
        w.ensure_computed_style().map_err(|_| se())?;
        let ctx = w.get_style_context().map_err(|_| se())?;
        let flags = ctx.get_state();
        let trough = ctx.capture().and_then(|c| c.child("trough", &[], flags)).map_err(|_| se())?.computed();
        let st = self.inner.state.borrow().clone();
        let vc = st.value_class();
        let classes: Vec<Vec<&str>> = (0..st.num_nodes()).map(|i| {
            if st.node_filled(i) { let mut c = vec!["filled"]; c.extend(vc.as_deref()); c } else { vec!["empty"] }
        }).collect();
        let nodes = classes.iter().map(|c| CssNode::new("block", None, c, flags.css_state())).collect::<Result<Vec<_>, _>>().map_err(|_| se())?;
        let count = u32::try_from(nodes.len()).map_err(|_| se())?;
        let mut blocks = Vec::with_capacity(nodes.len());
        for (i, cls) in classes.iter().enumerate() {
            let pos = CssSiblingPosition::new(i as u32, count).map_err(|_| se())?;
            let b = ctx.capture().and_then(|c| c.child("trough", &[], flags))
                .and_then(|c| c.child("block", cls, flags))
                .and_then(|c| c.with_siblings(&nodes, pos, flags)).map_err(|_| se())?;
            blocks.push(b.computed());
        }
        Ok((trough, blocks))
    }

    fn css_metrics(&self, trough_s: &CssComputedStyle, blocks_s: &[CssComputedStyle]) -> Result<LayoutMetrics, ToolkitError> {
        let se = || level_err(ErrorKind::Style, "level bar style error");
        let oe = || level_err(ErrorKind::Overflow, "level bar arithmetic overflow");
        let u = |v: i32| u32::try_from(v).map_err(|_| se());
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        let mut blocks = Vec::with_capacity(blocks_s.len());
        for s in blocks_s {
            let b = CssBoxExtents::of_style(s).map_err(|_| se())?;
            let w = b.request(WidgetLayoutAxis::Horizontal, zero).map_err(|_| oe())?;
            let h = b.request(WidgetLayoutAxis::Vertical, zero).map_err(|_| oe())?;
            blocks.push(BlockMetrics { min_w: u(w.minimum)?, min_h: u(h.minimum)? });
        }
        let t = CssBoxExtents::of_style(trough_s).map_err(|_| se())?;
        Ok(LayoutMetrics {
            blocks,
            insets: LevelBarInsets { left: u(t.left)?, right: u(t.right)?, top: u(t.top)?, bottom: u(t.bottom)? },
            min_w: u(t.min_width)?, min_h: u(t.min_height)?,
        })
    }

    fn class_geometry(&self, a: GdkRectangle) -> Result<(CssComputedStyle, Vec<CssComputedStyle>, Vec<BlockAlloc>), ToolkitError> {
        let (ts, bs) = self.node_styles()?;
        let m = self.css_metrics(&ts, &bs)?;
        let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), a.width.max(0) as u32, a.height.max(0) as u32)?;
        let blocks = self.allocate_internal(bounds, &m)?;
        Ok((ts, bs, blocks))
    }
}

fn largest_block(m: &LayoutMetrics, st: &State) -> Result<BlockMetrics, ToolkitError> {
    if m.blocks.len() != st.num_nodes() { return Err(level_err(ErrorKind::InvalidGeometry, "invalid level bar metrics")); }
    Ok(m.blocks.iter().fold(BlockMetrics { min_w: 0, min_h: 0 }, |acc, b| BlockMetrics { min_w: acc.min_w.max(b.min_w), min_h: acc.min_h.max(b.min_h) }))
}

struct LevelBarWidgetClass(Weak<Inner>);
impl LevelBarWidgetClass {
    fn owner(&self) -> Option<LevelBar> { self.0.upgrade().map(|inner| LevelBar { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        let Some(bar) = self.owner() else { return zero; };
        let res = bar.node_styles().and_then(|(t, b)| bar.css_metrics(&t, &b)).and_then(|m| bar.measure_internal(&m));
        match res {
            Ok(m) => {
                let s = match axis { WidgetLayoutAxis::Horizontal => m.horizontal, WidgetLayoutAxis::Vertical => m.vertical };
                WidgetAxisSize { minimum: i32::try_from(s.minimum()).unwrap_or(i32::MAX), natural: i32::try_from(s.natural()).unwrap_or(i32::MAX) }
            }
            Err(e) => { bar.inner.class_error.replace(Some(e)); zero }
        }
    }
}

impl WidgetClass for LevelBarWidgetClass {
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let bar = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        w.set_allocation(a)?;
        if let Err(e) = bar.class_geometry(a) {
            bar.inner.class_error.replace(Some(e));
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        }
        Ok(())
    }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(b) = self.owner() { if let Err(e) = b.set_direction(w.direction()) { b.inner.class_error.replace(Some(e)); } }
        let _ = w.queue_resize();
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let bar = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let alloc = draw.widget.allocation();
        let de = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let (ts, bs, blocks) = bar.class_geometry(alloc).map_err(de)?;
        draw_css_style_box(ts, &draw.context, alloc)?;
        let n = |v: i64| i32::try_from(v).map_err(|_| level_err(ErrorKind::Overflow, "level bar arithmetic overflow"));
        for blk in &blocks {
            let st = bs.get(blk.node_index).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))?;
            let r = GdkRectangle { x: n(blk.bounds.x()).map_err(de)?, y: n(blk.bounds.y()).map_err(de)?, width: n(i64::from(blk.bounds.width())).map_err(de)?, height: n(i64::from(blk.bounds.height())).map_err(de)? };
            draw_css_style_box(st.clone(), &draw.context, r)?;
        }
        Ok(false)
    }
}
