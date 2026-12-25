//! GTK3 ButtonBox grouping and measured per-child allocations.

use crate::box_layout::{BOX_PADDING_EDGES, BoxOrientation};
use crate::container::{CssBoxExtents, draw_css_box};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::style_context::StyleContext;
use crate::widget::{WidgetClass, WidgetError, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxBaselinePosition, WidgetBoxChildId};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines,
    WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode, opposite_axis,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

pub(crate) const DEFAULT_BUTTON_MIN_WIDTH: i32 = 85;
pub(crate) const DEFAULT_BUTTON_MIN_HEIGHT: i32 = 27;
pub(crate) const DEFAULT_BUTTON_INTERNAL_XPAD: i32 = 4;
const LAYOUT_STYLE_PROPERTY: &str = "layout-style";
const STYLE_PROPS: [&str; 4] = ["child-min-width", "child-min-height", "child-internal-pad-x", "child-internal-pad-y"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonBoxStyle { Spread, Edge, Start, End, Center, Expand }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ButtonBoxMetrics { pub minimum_width: i32, pub minimum_height: i32, pub internal_xpad: i32, pub internal_ypad: i32 }
impl Default for ButtonBoxMetrics {
    fn default() -> Self {
        Self { minimum_width: DEFAULT_BUTTON_MIN_WIDTH, minimum_height: DEFAULT_BUTTON_MIN_HEIGHT, internal_xpad: DEFAULT_BUTTON_INTERNAL_XPAD, internal_ypad: 0 }
    }
}

fn to_i32(v: i64) -> Result<i32, ToolkitError> {
    i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "button box: overflow"))
}

#[derive(Clone, Copy, Default)]
struct ChildPolicy { secondary: bool, non_homogeneous: bool }

struct Inner {
    body: WidgetBox,
    style: Cell<ButtonBoxStyle>,
    style_context: StyleContext,
    policies: RefCell<BTreeMap<WidgetBoxChildId, ChildPolicy>>,
    error: RefCell<Option<ToolkitError>>,
}

struct ButtonBoxClass(Weak<Inner>);
impl ButtonBoxClass {
    fn run<T>(&self, op: impl FnOnce(&ButtonBox) -> Result<T, ToolkitError>) -> Option<T> {
        let owner = ButtonBox(self.0.upgrade()?);
        op(&owner).map_err(|e| owner.0.error.replace(Some(e))).ok()
    }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let nb = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };
        self.run(|owner| {
            let ex = CssBoxExtents::of(&owner.widget())?;
            let fs = ex.content_constraint(opposite_axis(axis), for_size);
            let (size, bl) = if owner.get_layout() == ButtonBoxStyle::Expand {
                let m = owner.0.body.measure_widgets(axis, fs)?;
                (m.size, m.baselines.unwrap_or(nb))
            } else {
                let layout = owner.measure_children()?;
                let (s, b) = owner.request(&layout, axis == WidgetLayoutAxis::Horizontal)?;
                let bl = if axis == WidgetLayoutAxis::Vertical { WidgetBaselines { minimum: b, natural: b } } else { nb };
                (WidgetAxisSize { minimum: s, natural: s }, bl)
            };
            Ok((ex.request(axis, size)?, WidgetBaselines { minimum: ex.outer_baseline(bl.minimum), natural: ex.outer_baseline(bl.natural) }))
        }).unwrap_or((WidgetAxisSize { minimum: -1, natural: -1 }, nb))
    }
}

impl WidgetClass for ButtonBoxClass {
    fn can_draw_directly(&self) -> bool { true }
    fn draw_checked(&self, d: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        draw_css_box(&d.widget, &d.context, d.widget.allocation())?;
        crate::container::draw_container_children(d)
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { crate::container::adjust_container_size_request(w, a, r) }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { crate::container::adjust_container_size_allocation(w, a, al) }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> { crate::container::adjust_container_baseline_request(w, b) }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> { crate::container::adjust_container_baseline_allocation(w, b) }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(o) = self.0.upgrade().map(ButtonBox) { o.0.body.reverse_css_children(w.direction()); }
        let _ = w.queue_resize();
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { self.run(|o| o.0.body.request_mode_widgets()).unwrap_or(WidgetRequestMode::ConstantSize) }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1).0 }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1).0 }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h).0 }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn size_allocate(&self, w: &WidgetState, r: GdkRectangle, b: i32) -> Result<(), ToolkitError> {
        w.set_allocation(r)?;
        self.run(|o| { let ex = CssBoxExtents::of(w)?; o.allocate(ex.content_box(r), ex.content_baseline(b)) }).map(drop)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
    }
}

struct MeasuredChild { id: WidgetBoxChildId, widget: WidgetState, width: i64, height: i64, baseline: i32, secondary: bool }
struct Layout { horizontal: bool, spacing: i64, baseline_position: WidgetBoxBaselinePosition, children: Vec<MeasuredChild>, baseline: i64, baseline_height: i64 }

#[derive(Clone)]
pub struct ButtonBox(Rc<Inner>);

impl WidgetObject for ButtonBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.add(child.clone()).map(drop).map_err(ToolkitError::class) }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let t = child.widget_state();
        let id = self.0.body.snapshot().children.iter().find(|e| e.widget.shares_state_with(&t)).map(|e| e.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
}

impl ButtonBox {
    pub fn new(orientation: BoxOrientation) -> Self {
        let owner = Self(Rc::new_cyclic(|weak| {
            let widget = WidgetState::with_builtin_class(Rc::new(ButtonBoxClass(weak.clone())), "GtkButtonBox", "buttonbox");
            let body = WidgetBox::with_widget(widget, orientation, 0);
            let style_context = body.widget().get_style_context().expect("fresh button box style");
            Inner { body, style: Cell::new(ButtonBoxStyle::Edge), style_context, policies: RefCell::new(BTreeMap::new()), error: RefCell::new(None) }
        }));
        let d = ButtonBoxMetrics::default();
        let sc = owner.widget().style_class();
        for (name, val) in STYLE_PROPS.into_iter().zip([d.minimum_width, d.minimum_height, d.internal_xpad, d.internal_ypad]) {
            if sc.find_style_property(name).is_none() {
                sc.install_style_property(crate::style_values::StylePropertySpec { name: name.to_owned(), default: crate::style_values::StyleValue::Number(f64::from(val)) })
                    .expect("fresh button box style property");
            }
        }
        owner
    }
    pub fn horizontal() -> Self { Self::new(BoxOrientation::Horizontal) }
    pub fn vertical() -> Self { Self::new(BoxOrientation::Vertical) }
    pub fn new_hbutton_box() -> Self { let o = Self::horizontal(); o.widget().set_constructed_type("GtkHButtonBox", "buttonbox"); o }
    pub fn new_vbutton_box() -> Self { let o = Self::vertical(); o.widget().set_constructed_type("GtkVButtonBox", "buttonbox"); o }
    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn border_width(&self) -> u16 { self.widget().container_border_width() }
    pub fn set_border_width(&self, w: u16) { self.widget().set_container_border_width(w); }
    pub fn body(&self) -> WidgetBox { self.0.body.clone() }
    pub fn style_context(&self) -> StyleContext { self.0.style_context.clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }

    fn child_widget(&self, id: WidgetBoxChildId) -> Result<WidgetState, ToolkitError> {
        self.0.body.snapshot().children.into_iter().find(|e| e.id == id).map(|e| e.widget)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "button box: missing child"))
    }
    pub fn add(&self, child: OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> { self.0.body.pack_start(child, true, true, 0) }
    pub fn remove(&self, child: WidgetBoxChildId) -> Result<(), ToolkitError> { self.0.body.remove(child)?; self.0.policies.borrow_mut().remove(&child); Ok(()) }
    pub fn get_layout(&self) -> ButtonBoxStyle { self.0.style.get() }
    pub fn get_property(&self, name: &str) -> Result<ButtonBoxStyle, ToolkitError> {
        if name != LAYOUT_STYLE_PROPERTY { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "button box: invalid value")); }
        Ok(self.get_layout())
    }
    pub fn set_property(&self, name: &str, v: ButtonBoxStyle) -> Result<(), ToolkitError> {
        if name != LAYOUT_STYLE_PROPERTY { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "button box: invalid value")); }
        let _f = self.widget().freeze_property_notify();
        self.set_layout(v)
    }

    pub fn set_layout(&self, style: ButtonBoxStyle) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_layout() == style { return Ok(()); }
        self.0.style.set(style);
        let expand = style == ButtonBoxStyle::Expand;
        if expand {
            self.0.style_context.add_class("linked").map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::Style, format!("button box: style: {e:?}")))?;
            self.0.body.set_spacing(0);
        } else { self.0.style_context.remove_class("linked"); }
        self.0.body.set_homogeneous(expand)?;
        self.widget().notify_property(LAYOUT_STYLE_PROPERTY);
        Ok(self.widget().queue_resize()?)
    }

    fn policy(&self, child: WidgetBoxChildId) -> Result<ChildPolicy, ToolkitError> {
        self.child_widget(child)?;
        Ok(self.0.policies.borrow().get(&child).copied().unwrap_or_default())
    }
    pub fn get_child_secondary(&self, c: WidgetBoxChildId) -> Result<bool, ToolkitError> { Ok(self.policy(c)?.secondary) }
    pub fn get_child_non_homogeneous(&self, c: WidgetBoxChildId) -> Result<bool, ToolkitError> { Ok(self.policy(c)?.non_homogeneous) }

    fn set_child_policy(&self, child: WidgetBoxChildId, prop: &'static str, upd: impl FnOnce(&mut ChildPolicy)) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let w = self.child_widget(child)?;
        let children = self.0.body.snapshot().children;
        let pol = {
            let mut p = self.0.policies.borrow_mut();
            p.retain(|id, _| children.iter().any(|e| e.id == *id));
            let entry = p.entry(child).or_default();
            upd(entry);
            *entry
        };
        w.child_notify(prop)?;
        if prop == "secondary" && self.get_layout() == ButtonBoxStyle::Expand {
            let last = to_i32(children.len().saturating_sub(1) as i64)?;
            self.0.body.reorder_child(child, if pol.secondary { 0 } else { last })?;
        }
        if self.widget().is_visible() && w.is_visible() { w.queue_resize()?; }
        Ok(())
    }
    pub fn set_child_secondary(&self, c: WidgetBoxChildId, s: bool) -> Result<(), ToolkitError> { self.set_child_policy(c, "secondary", |p| p.secondary = s) }
    pub fn set_child_non_homogeneous(&self, c: WidgetBoxChildId, v: bool) -> Result<(), ToolkitError> { self.set_child_policy(c, "non-homogeneous", |p| p.non_homogeneous = v) }

    pub fn metrics(&self) -> Result<ButtonBoxMetrics, ToolkitError> {
        let vals = self.widget().style_get(&STYLE_PROPS).map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidProperty, format!("button box: style property: {e:?}")))?;
        let num = |i: usize| match vals.get(i) {
            Some(crate::style_values::StyleValue::Number(v)) if v.is_finite() && *v >= 0.0 && *v <= f64::from(i32::MAX) => Ok(*v as i32),
            _ => Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "button box: invalid value")),
        };
        Ok(ButtonBoxMetrics { minimum_width: num(0)?, minimum_height: num(1)?, internal_xpad: num(2)?, internal_ypad: num(3)? })
    }

    fn measure_children(&self) -> Result<Layout, ToolkitError> {
        let snap = self.0.body.snapshot();
        let m = self.metrics()?;
        let horiz = snap.orientation == BoxOrientation::Horizontal;
        let (xp, yp) = (i64::from(m.internal_xpad) * i64::from(BOX_PADDING_EDGES), i64::from(m.internal_ypad) * i64::from(BOX_PADDING_EDGES));
        let (mut children, mut sw, mut sh, mut max_a, mut max_b, mut has_bl) = (Vec::new(), 0, 0, 0, 0, false);
        for e in snap.children.iter().filter(|e| e.visible) {
            let (min, bl) = e.widget.preferred_minimum_and_baseline()?;
            let (w, h) = (i64::from(min.width) + xp, i64::from(min.height) + yp);
            let bl = if horiz && e.layout.vertical == WidgetAlignment::Baseline && bl >= 0 {
                let bl = bl.checked_add(m.internal_ypad).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "button box: overflow"))?;
                has_bl = true; max_a = max_a.max(i64::from(bl)); max_b = max_b.max(h - i64::from(bl)); bl
            } else { NO_WIDGET_BASELINE };
            sw += w; sh += h;
            children.push(MeasuredChild { id: e.id, widget: e.widget.clone(), width: w, height: h, baseline: bl, secondary: self.policy(e.id)?.secondary });
        }
        let n = (children.len() as i64).max(1);
        let (aw, ah) = (sw / n, sh / n);
        let grouped = |s: i64, avg: i64, nh: bool| snap.homogeneous || (!nh && s * 2 < avg * 3);
        let (mut w, mut h, mut above, mut below) = (i64::from(m.minimum_width), i64::from(m.minimum_height), 0i64, 0i64);
        let mut groups = Vec::with_capacity(children.len());
        for c in &children {
            let nh = self.policy(c.id)?.non_homogeneous;
            let (gw, gh) = (grouped(c.width, aw, nh), grouped(c.height, ah, nh));
            if gw { w = w.max(c.width); }
            if gh && c.baseline >= 0 { above = above.max(i64::from(c.baseline)); below = below.max(c.height - i64::from(c.baseline)); }
            else if gh { h = h.max(c.height); }
            groups.push((gw, gh));
        }
        h = h.max(above + below);
        for (c, (gw, gh)) in children.iter_mut().zip(groups) {
            if gw { c.width = w; }
            if gh { c.height = h; if c.baseline >= 0 { c.baseline = to_i32(above)?; } }
        }
        Ok(Layout { horizontal: horiz, spacing: i64::from(snap.spacing), baseline_position: snap.baseline_position, children, baseline: if has_bl { max_a } else { -1 }, baseline_height: max_a + max_b })
    }

    fn request(&self, l: &Layout, horiz: bool) -> Result<(i32, i32), ToolkitError> {
        if l.children.is_empty() { return Ok((0, NO_WIDGET_BASELINE)); }
        let (mut sum, mut cross, mut above, mut below) = (0i64, 0i64, 0i64, 0i64);
        for c in &l.children {
            let (ms, cs) = if l.horizontal { (c.width, c.height) } else { (c.height, c.width) };
            sum += ms;
            if l.horizontal && c.baseline >= 0 { above = above.max(i64::from(c.baseline)); below = below.max(c.height - i64::from(c.baseline)); }
            else { cross = cross.max(cs); }
        }
        cross = cross.max(above + below);
        let mut bl = l.baseline;
        if bl >= 0 {
            bl += match l.baseline_position {
                WidgetBoxBaselinePosition::Top => 0,
                WidgetBoxBaselinePosition::Center => (cross - (above + below)) / 2,
                WidgetBoxBaselinePosition::Bottom => cross - (above + below),
            };
        }
        let n = l.children.len() as i64;
        let gaps = if self.get_layout() == ButtonBoxStyle::Spread { n + 1 } else { n - 1 };
        Ok((to_i32(if horiz == l.horizontal { sum + gaps * l.spacing } else { cross })?, to_i32(bl)?))
    }

    pub fn allocate(&self, alloc: GdkRectangle, baseline: i32) -> Result<Vec<(WidgetBoxChildId, GdkRectangle)>, ToolkitError> {
        if alloc.width < 0 || alloc.height < 0 || baseline < -1 {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "button box: invalid value"));
        }
        if self.get_layout() == ButtonBoxStyle::Expand {
            self.0.body.allocate_widgets(alloc, baseline)?;
            return Ok(self.0.body.snapshot().children.into_iter().filter(|c| c.visible).map(|c| (c.id, c.widget.allocation())).collect());
        }
        let l = self.measure_children()?;
        if l.children.is_empty() { return Ok(Vec::new()); }
        let horiz = l.horizontal;
        let (mo, co, ms, cs) = if horiz { (alloc.x, alloc.y, alloc.width, alloc.height) } else { (alloc.y, alloc.x, alloc.height, alloc.width) };
        let (mo, co, ms, cs) = (i64::from(mo), i64::from(co), i64::from(ms), i64::from(cs));
        let me = |c: &MeasuredChild| if horiz { c.width } else { c.height };
        let n = l.children.len() as i64;
        let secs = l.children.iter().filter(|c| c.secondary).count() as i64;
        let prims = n - secs;
        let psum: i64 = l.children.iter().filter(|c| !c.secondary).map(me).sum();
        let ssum: i64 = l.children.iter().filter(|c| c.secondary).map(me).sum();
        let (total, sp) = (psum + ssum, l.spacing);
        let (gap, mut primary, mut secondary) = match self.get_layout() {
            ButtonBoxStyle::Spread => { let g = (ms - total) / (n + 1); (g, mo + g, mo + g + psum + prims * g) }
            ButtonBoxStyle::Edge if n >= 2 => { let g = (ms - total) / (n - 1); (g, mo, mo + psum + prims * g) }
            ButtonBoxStyle::Edge => { let p = mo + (ms - total) / 2; (ms, p, p) }
            ButtonBoxStyle::Start => (sp, mo, mo + ms - ssum - sp * (secs - 1)),
            ButtonBoxStyle::End => (sp, mo + ms - psum - sp * (prims - 1), mo),
            ButtonBoxStyle::Center => (sp, mo + (ms - psum - sp * (prims - 1)) / 2 + (ssum + secs * sp) / 2, mo),
            ButtonBoxStyle::Expand => unreachable!(),
        };
        let rbl = if l.baseline < 0 { -1 } else {
            match l.baseline_position {
                WidgetBoxBaselinePosition::Top => l.baseline,
                WidgetBoxBaselinePosition::Center => l.baseline + (i64::from(alloc.height) - l.baseline_height) / 2,
                WidgetBoxBaselinePosition::Bottom => i64::from(alloc.height) - (l.baseline_height - l.baseline),
            }
        };
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let mut res = Vec::with_capacity(l.children.len());
        for c in &l.children {
            let (cm, cc) = (me(c), if horiz { c.height } else { c.width });
            let cur = if c.secondary { &mut secondary } else { &mut primary };
            let mut pos = *cur;
            *cur += cm + gap;
            if horiz && rtl { pos = mo + ms - (pos + cm - mo); }
            let cpos = if horiz && c.baseline >= 0 && rbl >= 0 { co + rbl - i64::from(c.baseline) } else { co + (cs - cc) / 2 };
            let (x, y) = if horiz { (pos, cpos) } else { (cpos, pos) };
            let rect = GdkRectangle { x: to_i32(x)?, y: to_i32(y)?, width: to_i32(c.width)?, height: to_i32(c.height)? };
            c.widget.size_allocate_with_baseline(rect, if horiz { c.baseline } else { -1 })?;
            res.push((c.id, rect));
        }
        Ok(res)
    }
}
