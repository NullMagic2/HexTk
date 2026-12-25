//! Module: hex_toolkit.grid
//! Purpose: Own GTK-derived grid attachments, insertion/removal and local properties.

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::grid_layout::{GridChildBaselines, GridLayoutDirection};
use crate::grid_measure::{
    GridAxisMeasurement, GridChildMeasureSpec, GridChildMeasurement, GridMeasureContext,
    GridMeasureQuery, GridMeasuredAllocation, GridRequestMode,
};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

pub const MAX_GRID_SPACING: u32 = i16::MAX as u32;

fn lerr(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, kind, msg) }
fn overflow() -> ToolkitError { lerr(ErrorKind::Overflow, "grid: coordinate overflow") }
fn class_err(e: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("grid measure: callback rejected: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GridAxis { Columns, Rows }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GridSide { Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GridBaselinePosition { Top, #[default] Center, Bottom }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridAttachment { left: i32, top: i32, width: u32, height: u32 }

impl GridAttachment {
    pub fn new(left: i32, top: i32, width: u32, height: u32) -> Result<Self, ToolkitError> {
        if width == 0 || height == 0 { return Err(lerr(ErrorKind::InvalidText, "grid: empty span")); }
        if width > i32::MAX as u32 || height > i32::MAX as u32 { return Err(overflow()); }
        i32::try_from(i64::from(left) + i64::from(width)).map_err(|_| overflow())?;
        i32::try_from(i64::from(top) + i64::from(height)).map_err(|_| overflow())?;
        Ok(Self { left, top, width, height })
    }
    pub const fn left(self) -> i32 { self.left }
    pub const fn top(self) -> i32 { self.top }
    pub const fn width(self) -> u32 { self.width }
    pub const fn height(self) -> u32 { self.height }
    pub fn right(self) -> i32 { (i64::from(self.left) + i64::from(self.width)) as i32 }
    pub fn bottom(self) -> i32 { (i64::from(self.top) + i64::from(self.height)) as i32 }
    fn axis(self, axis: GridAxis) -> (i32, u32) {
        match axis { GridAxis::Columns => (self.left, self.width), GridAxis::Rows => (self.top, self.height) }
    }
    fn with_axis(self, axis: GridAxis, start: i32, span: u32) -> Result<Self, ToolkitError> {
        match axis {
            GridAxis::Columns => Self::new(start, self.top, span, self.height),
            GridAxis::Rows => Self::new(self.left, start, self.width, span),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct GridChildId { owner: OwnerId, sequence: u64 }

#[derive(Clone)]
pub struct GridChildSnapshot {
    pub id: GridChildId,
    pub widget: WidgetState,
    pub object: OwnedWidget,
    pub attachment: GridAttachment,
}

#[derive(Clone)]
pub struct GridSnapshot {
    pub children: Vec<GridChildSnapshot>,
    pub row_spacing: u32,
    pub column_spacing: u32,
    pub row_homogeneous: bool,
    pub column_homogeneous: bool,
    pub baseline_row: i32,
    pub row_baselines: BTreeMap<i32, GridBaselinePosition>,
    pub orientation: BoxOrientation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GridChangeKind {
    Attached(GridChildId),
    Removed(GridChildId),
    AttachmentChanged(GridChildId),
    LineInserted { axis: GridAxis, position: i32 },
    LineRemoved { axis: GridAxis, position: i32 },
    PropertiesChanged,
    Destroyed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChange { pub kind: GridChangeKind }

crate::define_property_enum! {
    pub enum GridProperty {
        BaselineRow => "baseline-row",
        ColumnHomogeneous => "column-homogeneous",
        ColumnSpacing => "column-spacing",
        RowHomogeneous => "row-homogeneous",
        RowSpacing => "row-spacing",
        Orientation => "orientation",
    }
}

#[doc(hidden)]
pub struct GridInner {
    widget: WidgetState,
    owner: OwnerId,
    next_id: Cell<u64>,
    state: RefCell<GridSnapshot>,
    child_handlers: RefCell<BTreeMap<GridChildId, HandlerId>>,
    changed: Signal<GridChange>,
    orientation_style: crate::widget::WidgetOrientationStyle,
    style_error: RefCell<Option<ToolkitError>>,
}

impl Drop for GridInner {
    fn drop(&mut self) {
        let handlers = self.child_handlers.get_mut();
        for child in &self.state.get_mut().children {
            if let Some(h) = handlers.remove(&child.id) { child.widget.disconnect_changed(h); }
            child.widget.release_container_parent(self.owner);
        }
    }
}

#[derive(Clone)]
pub struct Grid { inner: Rc<GridInner> }

crate::impl_rc_handle!(Grid => GridInner, inner);
pub type WeakGrid = crate::handle::WeakHandle<Grid>;

struct GridWidgetClass(RefCell<Weak<GridInner>>);

impl GridWidgetClass {
    fn owner(&self) -> Option<Grid> { self.0.borrow().upgrade().map(|inner| Grid { inner }) }
    fn measure(&self, axis: GridAxis, constraint: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let bl = |v: Option<u32>| v.map_or(NO_WIDGET_BASELINE, |v| v as i32);
        match self.owner().and_then(|g| g.measure_widgets(axis, constraint).ok()) {
            Some(r) => (
                WidgetAxisSize { minimum: r.size.minimum() as i32, natural: r.size.natural() as i32 },
                WidgetBaselines { minimum: bl(r.minimum_baseline), natural: bl(r.natural_baseline) },
            ),
            None => (
                WidgetAxisSize { minimum: 0, natural: 0 },
                WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE },
            ),
        }
    }
}

impl WidgetClass for GridWidgetClass {
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { crate::container::draw_container_children(draw) }
    fn can_draw_directly(&self) -> bool { true }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn get_request_mode(&self, _: &WidgetState) -> GridRequestMode {
        self.owner().and_then(|g| g.widget_measure_context().ok()).map_or(GridRequestMode::ConstantSize, |c| c.request_mode())
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(GridAxis::Columns, -1).0 }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(GridAxis::Rows, -1).0 }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(GridAxis::Columns, h).0 }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(GridAxis::Rows, w).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) {
        self.measure(GridAxis::Rows, w)
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        let err = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request");
        self.owner().ok_or_else(err)?.allocate_widgets(alloc, baseline).map(drop).map_err(|_| err())
    }
}

impl Default for Grid { fn default() -> Self { Self::new() } }

impl Grid {
    pub fn new() -> Self {
        let class = Rc::new(GridWidgetClass(RefCell::new(Weak::new())));
        let widget = WidgetState::with_builtin_class(class.clone(), "GtkGrid", "grid");
        let grid = Self {
            inner: Rc::new(GridInner {
                widget,
                owner: OwnerId::new(),
                next_id: Cell::new(0),
                state: RefCell::new(GridSnapshot {
                    children: Vec::new(),
                    row_spacing: 0, column_spacing: 0,
                    row_homogeneous: false, column_homogeneous: false,
                    baseline_row: 0,
                    row_baselines: BTreeMap::new(),
                    orientation: BoxOrientation::Horizontal,
                }),
                child_handlers: RefCell::new(BTreeMap::new()),
                changed: Signal::new(),
                orientation_style: crate::widget::WidgetOrientationStyle::new(),
                style_error: RefCell::new(None),
            }),
        };
        *class.0.borrow_mut() = Rc::downgrade(&grid.inner);
        grid.retain_orientation_style();
        let body = grid.downgrade();
        grid.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = grid.downgrade();
        grid.inner.widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(g) = weak.upgrade() { g.destroy_children(); } }
        }).expect("new grid widget is live");
        grid
    }

    fn widget_measure_context(&self) -> Result<GridMeasureContext, ToolkitError> {
        let snap = self.snapshot();
        let specs = snap.children.iter().map(|c| {
            let w = &c.widget;
            Ok(GridChildMeasureSpec {
                id: c.id,
                mode: w.request_mode().map_err(class_err)?,
                horizontal_expand: w.compute_expand(WidgetLayoutAxis::Horizontal).map_err(class_err)?,
                vertical_expand: w.compute_expand(WidgetLayoutAxis::Vertical).map_err(class_err)?,
                direction: w.direction(),
            })
        }).collect::<Result<Vec<_>, ToolkitError>>()?;
        let dir = match self.widget().direction() {
            WidgetLayoutDirection::LeftToRight => GridLayoutDirection::LeftToRight,
            WidgetLayoutDirection::RightToLeft => GridLayoutDirection::RightToLeft,
        };
        GridMeasureContext::new(self, &specs, dir)
    }

    fn measure_widget_child(ctx: &GridMeasureContext, q: &GridMeasureQuery) -> Result<GridChildMeasurement, ToolkitError> {
        let w = ctx.child_widget(q.id)?;
        let constraint = q.for_size.map_or(-1, |v| v as i32);
        let (size, baselines) = match q.axis {
            GridAxis::Columns => (crate::container::bordered_content_axis(&w, WidgetLayoutAxis::Horizontal, constraint).map_err(class_err)?, None),
            GridAxis::Rows => {
                let (size, bl) = crate::container::bordered_content_height_and_baseline(&w, constraint).map_err(class_err)?;
                let baselines = match (bl.minimum, bl.natural) {
                    (NO_WIDGET_BASELINE, NO_WIDGET_BASELINE) => None,
                    (min, nat) if min >= 0 && nat >= 0 => Some(GridChildBaselines { minimum: min as u32, natural: nat as u32 }),
                    _ => return Err(lerr(ErrorKind::Unsupported, "grid measure: unsupported baseline")),
                };
                (size, baselines)
            }
        };
        Ok(GridChildMeasurement { size: crate::layout::RequestedSize::new(size.minimum as u32, size.natural as u32)?, baselines })
    }

    pub fn measure_widgets(&self, axis: GridAxis, for_size: i32) -> Result<GridAxisMeasurement, ToolkitError> {
        if for_size < -1 { return Err(lerr(ErrorKind::InvalidArgument, "grid measure: negative constraint")); }
        let ctx = self.widget_measure_context()?;
        let bl = u32::try_from(self.widget().allocated_baseline()).ok();
        ctx.measure(axis, u32::try_from(for_size).ok(), bl, &mut |q| Self::measure_widget_child(&ctx, q))
    }

    pub fn allocate_widgets(&self, bounds: GdkRectangle, baseline: i32) -> Result<GridMeasuredAllocation, ToolkitError> {
        if bounds.width < 0 || bounds.height < 0 || baseline < NO_WIDGET_BASELINE {
            return Err(lerr(ErrorKind::InvalidArgument, "grid measure: negative constraint"));
        }
        let ovf = || lerr(ErrorKind::Overflow, "grid measure: arithmetic overflow");
        let rect = PixelRect::new(i64::from(bounds.x), i64::from(bounds.y), bounds.width as u32, bounds.height as u32).map_err(|_| ovf())?;
        let ctx = self.widget_measure_context()?;
        let layout = ctx.allocate(rect, u32::try_from(baseline).ok(), &mut |q| Self::measure_widget_child(&ctx, q))?;
        for c in &layout.allocation.children {
            let w = ctx.child_widget(c.id)?;
            let alloc = GdkRectangle {
                x: i32::try_from(c.rect.x()).map_err(|_| ovf())?,
                y: i32::try_from(c.rect.y()).map_err(|_| ovf())?,
                width: c.rect.width() as i32,
                height: c.rect.height() as i32,
            };
            let bl = match c.baseline { Some(b) => i32::try_from(b).map_err(|_| ovf())?, None => NO_WIDGET_BASELINE };
            w.size_allocate_with_baseline(alloc, bl).map_err(class_err)?;
        }
        Ok(layout)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn border_width(&self) -> u16 { self.widget().container_border_width() }
    pub fn set_border_width(&self, width: u16) { self.widget().set_container_border_width(width); }
    pub fn downgrade(&self) -> WeakGrid { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> GridSnapshot { self.inner.state.borrow().clone() }
    pub fn orientation(&self) -> BoxOrientation { self.inner.state.borrow().orientation }
    pub fn row_spacing(&self) -> u32 { self.inner.state.borrow().row_spacing }
    pub fn column_spacing(&self) -> u32 { self.inner.state.borrow().column_spacing }
    pub fn row_homogeneous(&self) -> bool { self.inner.state.borrow().row_homogeneous }
    pub fn column_homogeneous(&self) -> bool { self.inner.state.borrow().column_homogeneous }
    pub fn baseline_row(&self) -> i32 { self.inner.state.borrow().baseline_row }

    pub fn get_child_at(&self, left: i32, top: i32) -> Option<GridChildSnapshot> {
        self.inner.state.borrow().children.iter().find(|c| {
            left >= c.attachment.left() && left < c.attachment.right() && top >= c.attachment.top() && top < c.attachment.bottom()
        }).cloned()
    }

    fn live(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_live() }

    fn child_position(&self, id: GridChildId) -> Result<usize, ToolkitError> {
        if id.owner != self.inner.owner { return Err(lerr(ErrorKind::ForeignChild, "grid: foreign child")); }
        self.inner.state.borrow().children.iter().position(|c| c.id == id)
            .ok_or_else(|| lerr(ErrorKind::NotFound, "grid: missing child"))
    }

    fn emit_changed(&self, kind: GridChangeKind) { self.inner.changed.emit(&GridChange { kind }); }

    fn set_value<V: PartialEq>(&self, prop: GridProperty, val: V, field: fn(&mut GridSnapshot) -> &mut V) {
        if self.inner.widget.is_destroyed() { return; }
        let changed = {
            let mut s = self.inner.state.borrow_mut();
            let slot = field(&mut s);
            let ch = *slot != val;
            *slot = val;
            ch
        };
        if !changed { return; }
        if prop == GridProperty::Orientation { self.retain_orientation_style(); }
        else if self.widget().is_visible() { let _ = self.widget().queue_resize(); }
        self.emit_changed(GridChangeKind::PropertiesChanged);
        self.widget().notify_property(prop.name());
    }

    pub fn set_orientation(&self, o: BoxOrientation) { self.set_value(GridProperty::Orientation, o, |s| &mut s.orientation); }
    pub fn set_baseline_row(&self, r: i32) { self.set_value(GridProperty::BaselineRow, r, |s| &mut s.baseline_row); }
    pub fn set_row_spacing(&self, sp: u32) { self.set_spacing(GridAxis::Rows, sp); }
    pub fn set_column_spacing(&self, sp: u32) { self.set_spacing(GridAxis::Columns, sp); }
    pub fn set_row_homogeneous(&self, h: bool) { self.set_homogeneous(GridAxis::Rows, h); }
    pub fn set_column_homogeneous(&self, h: bool) { self.set_homogeneous(GridAxis::Columns, h); }

    pub fn set_spacing(&self, axis: GridAxis, spacing: u32) {
        let sp = spacing.min(MAX_GRID_SPACING);
        match axis {
            GridAxis::Columns => self.set_value(GridProperty::ColumnSpacing, sp, |s| &mut s.column_spacing),
            GridAxis::Rows => self.set_value(GridProperty::RowSpacing, sp, |s| &mut s.row_spacing),
        }
    }

    pub fn set_homogeneous(&self, axis: GridAxis, h: bool) {
        match axis {
            GridAxis::Columns => self.set_value(GridProperty::ColumnHomogeneous, h, |s| &mut s.column_homogeneous),
            GridAxis::Rows => self.set_value(GridProperty::RowHomogeneous, h, |s| &mut s.row_homogeneous),
        }
    }

    pub fn row_baseline_position(&self, row: i32) -> GridBaselinePosition {
        self.inner.state.borrow().row_baselines.get(&row).copied().unwrap_or_default()
    }

    pub fn set_row_baseline_position(&self, row: i32, policy: GridBaselinePosition) {
        if self.inner.widget.is_destroyed() || self.row_baseline_position(row) == policy { return; }
        self.inner.state.borrow_mut().row_baselines.insert(row, policy);
        let _ = self.widget().queue_resize();
        self.emit_changed(GridChangeKind::PropertiesChanged);
    }

    fn retain_orientation_style(&self) {
        let o = self.orientation();
        if let Err(e) = self.inner.orientation_style.synchronize(&self.widget(), o, || self.orientation() == o) {
            self.inner.style_error.replace(Some(e));
        }
    }

    pub fn attach(&self, widget: WidgetState, att: GridAttachment) -> Result<GridChildId, ToolkitError> {
        self.live()?;
        self.attach_object(widget.capture_owning_body()?, att)
    }

    pub fn attach_object(&self, object: OwnedWidget, attachment: GridAttachment) -> Result<GridChildId, ToolkitError> {
        self.live()?;
        let widget = object.widget_state();
        let trans = widget.prepare_parent_transition(Some(&self.widget()))?;
        widget.claim_container_parent(self.inner.owner, &self.inner.widget)?;
        let seq = self.inner.next_id.get() + 1;
        self.inner.next_id.set(seq);
        let id = GridChildId { owner: self.inner.owner, sequence: seq };
        let weak = self.downgrade();
        let handler = match widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(g) = weak.upgrade() { g.remove_destroyed_child(id); } }
        }) {
            Ok(h) => h,
            Err(e) => { widget.release_container_parent(self.inner.owner); return Err(e); }
        };
        self.inner.child_handlers.borrow_mut().insert(id, handler);
        self.inner.state.borrow_mut().children.insert(0, GridChildSnapshot { id, widget, object, attachment });
        trans.publish_now()?;
        self.widget().queue_resize()?;
        self.emit_changed(GridChangeKind::Attached(id));
        Ok(id)
    }

    pub fn attach_next_to(&self, widget: WidgetState, sibling: Option<GridChildId>, side: GridSide, w: u32, h: u32) -> Result<GridChildId, ToolkitError> {
        self.live()?;
        self.attach_object_next_to(widget.capture_owning_body()?, sibling, side, w, h)
    }

    pub fn attach_object_next_to(&self, object: OwnedWidget, sibling: Option<GridChildId>, side: GridSide, w: u32, h: u32) -> Result<GridChildId, ToolkitError> {
        let checked = GridAttachment::new(0, 0, w, h)?;
        let (left, top) = if let Some(sib) = sibling {
            let c = self.child(sib)?.attachment;
            match side {
                GridSide::Left => (subtract(c.left, w)?, c.top),
                GridSide::Right => (c.right(), c.top),
                GridSide::Top => (c.left, subtract(c.top, h)?),
                GridSide::Bottom => (c.left, c.bottom()),
            }
        } else {
            let s = self.inner.state.borrow();
            match side {
                GridSide::Left => (subtract(edge(&s, GridAxis::Columns, checked.height, false), w)?, 0),
                GridSide::Right => (edge(&s, GridAxis::Columns, checked.height, true), 0),
                GridSide::Top => (0, subtract(edge(&s, GridAxis::Rows, checked.width, false), h)?),
                GridSide::Bottom => (0, edge(&s, GridAxis::Rows, checked.width, true)),
            }
        };
        self.attach_object(object, GridAttachment::new(left, top, w, h)?)
    }

    pub fn child(&self, id: GridChildId) -> Result<GridChildSnapshot, ToolkitError> {
        let idx = self.child_position(id)?;
        Ok(self.inner.state.borrow().children[idx].clone())
    }

    fn detach(&self, id: GridChildId) -> Option<GridChildSnapshot> {
        let idx = self.child_position(id).ok()?;
        let child = self.inner.state.borrow_mut().children.remove(idx);
        child.widget.release_container_parent(self.inner.owner);
        if let Some(h) = self.inner.child_handlers.borrow_mut().remove(&id) { child.widget.disconnect_changed(h); }
        Some(child)
    }

    pub fn remove(&self, id: GridChildId) -> Result<(), ToolkitError> {
        self.live()?;
        let child = self.child(id)?;
        let trans = child.widget.prepare_parent_transition(None)?;
        self.detach(id);
        trans.publish_now()?;
        if child.widget.is_visible() && self.widget().is_visible() { self.widget().queue_resize()?; }
        self.emit_changed(GridChangeKind::Removed(id));
        Ok(())
    }

    fn remove_destroyed_child(&self, id: GridChildId) {
        if self.detach(id).is_some() {
            let _ = self.widget().queue_resize();
            self.emit_changed(GridChangeKind::Removed(id));
        }
    }

    pub fn set_attachment(&self, id: GridChildId, att: GridAttachment) -> Result<(), ToolkitError> {
        self.live()?;
        if self.set_child_attachment(id, att)? {
            let _ = self.widget().queue_resize();
            self.emit_changed(GridChangeKind::AttachmentChanged(id));
        }
        Ok(())
    }

    pub fn child_property(&self, id: GridChildId, name: &str) -> Result<i32, ToolkitError> {
        let c = self.child(id)?.attachment;
        match name {
            "left-attach" => Ok(c.left),
            "top-attach" => Ok(c.top),
            "width" => Ok(c.width as i32),
            "height" => Ok(c.height as i32),
            _ => Err(lerr(ErrorKind::InvalidProperty, "grid: wrong property")),
        }
    }

    pub fn set_child_property(&self, id: GridChildId, name: &str, value: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let c = self.child(id)?.attachment;
        let span = || u32::try_from(value).map_err(|_| lerr(ErrorKind::InvalidText, "grid: empty span"));
        let att = match name {
            "left-attach" => GridAttachment::new(value, c.top, c.width, c.height)?,
            "top-attach" => GridAttachment::new(c.left, value, c.width, c.height)?,
            "width" => GridAttachment::new(c.left, c.top, span()?, c.height)?,
            "height" => GridAttachment::new(c.left, c.top, c.width, span()?)?,
            _ => return Err(lerr(ErrorKind::InvalidProperty, "grid: wrong property")),
        };
        let widget = self.child(id)?.widget;
        if self.set_child_attachment(id, att)? {
            if widget.is_visible() && self.widget().is_visible() { widget.queue_resize()?; }
            self.emit_changed(GridChangeKind::AttachmentChanged(id));
        }
        widget.child_notify(name)
    }

    fn set_child_attachment(&self, id: GridChildId, att: GridAttachment) -> Result<bool, ToolkitError> {
        let idx = self.child_position(id)?;
        let mut s = self.inner.state.borrow_mut();
        let cur = &mut s.children[idx].attachment;
        let changed = *cur != att;
        *cur = att;
        Ok(changed)
    }

    fn child_ids(&self) -> Vec<GridChildId> { self.inner.state.borrow().children.iter().map(|c| c.id).collect() }

    pub fn insert_line(&self, axis: GridAxis, position: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let (start_name, span_name) = child_property_names(axis);
        for id in self.child_ids() {
            let Ok(c) = self.child(id) else { continue };
            let (start, span) = c.attachment.axis(axis);
            let (att, prop) = if start >= position {
                (c.attachment.with_axis(axis, start.checked_add(1).ok_or_else(overflow)?, span)?, start_name)
            } else if i64::from(start) + i64::from(span) > i64::from(position) {
                (c.attachment.with_axis(axis, start, span.checked_add(1).ok_or_else(overflow)?)?, span_name)
            } else { continue };
            self.set_child_attachment(id, att)?;
            c.widget.child_notify(prop)?;
        }
        if axis == GridAxis::Rows {
            let mut s = self.inner.state.borrow_mut();
            let mut baselines = BTreeMap::new();
            for (&row, &policy) in &s.row_baselines {
                let row = if row >= position { row.checked_add(1).ok_or_else(overflow)? } else { row };
                baselines.insert(row, policy);
            }
            s.row_baselines = baselines;
        }
        self.emit_changed(GridChangeKind::LineInserted { axis, position });
        Ok(())
    }

    pub fn remove_line(&self, axis: GridAxis, position: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let (start_name, span_name) = child_property_names(axis);
        for id in self.child_ids() {
            let Ok(c) = self.child(id) else { continue };
            let (start, span) = c.attachment.axis(axis);
            let overlaps = start <= position && i64::from(start) + i64::from(span) > i64::from(position);
            let span = span - u32::from(overlaps);
            if span == 0 { self.remove(id)?; continue; }
            let start = if start > position { start.checked_sub(1).ok_or_else(overflow)? } else { start };
            let att = c.attachment.with_axis(axis, start, span)?;
            c.widget.freeze_child_notify();
            let res = (|| -> Result<(), ToolkitError> {
                self.set_child_attachment(id, att)?;
                if c.widget.is_visible() && self.widget().is_visible() { c.widget.queue_resize()?; }
                c.widget.child_notify(span_name)?;
                c.widget.child_notify(start_name)
            })();
            let thawed = c.widget.thaw_child_notify();
            res?;
            thawed?;
        }
        self.emit_changed(GridChangeKind::LineRemoved { axis, position });
        Ok(())
    }

    pub fn insert_next_to(&self, sibling: GridChildId, side: GridSide) -> Result<(), ToolkitError> {
        let c = self.child(sibling)?.attachment;
        match side {
            GridSide::Left => self.insert_line(GridAxis::Columns, c.left),
            GridSide::Right => self.insert_line(GridAxis::Columns, c.right()),
            GridSide::Top => self.insert_line(GridAxis::Rows, c.top),
            GridSide::Bottom => self.insert_line(GridAxis::Rows, c.bottom()),
        }
    }
    pub fn insert_row(&self, p: i32) -> Result<(), ToolkitError> { self.insert_line(GridAxis::Rows, p) }
    pub fn insert_column(&self, p: i32) -> Result<(), ToolkitError> { self.insert_line(GridAxis::Columns, p) }
    pub fn remove_row(&self, p: i32) -> Result<(), ToolkitError> { self.remove_line(GridAxis::Rows, p) }
    pub fn remove_column(&self, p: i32) -> Result<(), ToolkitError> { self.remove_line(GridAxis::Columns, p) }

    crate::signal_methods! {
        pub connect connect_changed(&GridChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    fn destroy_children(&self) {
        let children = std::mem::take(&mut self.inner.state.borrow_mut().children);
        for c in &children {
            c.widget.release_container_parent(self.inner.owner);
            if let Some(h) = self.inner.child_handlers.borrow_mut().remove(&c.id) { c.widget.disconnect_changed(h); }
        }
        for c in &children { c.widget.destroy(); }
        self.emit_changed(GridChangeKind::Destroyed);
    }
}

fn child_property_names(axis: GridAxis) -> (&'static str, &'static str) {
    match axis { GridAxis::Rows => ("top-attach", "height"), GridAxis::Columns => ("left-attach", "width") }
}

fn subtract(start: i32, span: u32) -> Result<i32, ToolkitError> {
    i32::try_from(i64::from(start) - i64::from(span)).map_err(|_| overflow())
}

fn edge(snap: &GridSnapshot, axis: GridAxis, opp_span: u32, maximum: bool) -> i32 {
    let opp = match axis { GridAxis::Columns => GridAxis::Rows, GridAxis::Rows => GridAxis::Columns };
    let it = snap.children.iter().filter_map(|c| {
        let (os, op) = c.attachment.axis(opp);
        let touches = i64::from(os) <= i64::from(opp_span) && i64::from(os) + i64::from(op) >= 0;
        let (start, span) = c.attachment.axis(axis);
        touches.then(|| if maximum { (i64::from(start) + i64::from(span)) as i32 } else { start })
    });
    (if maximum { it.max() } else { it.min() }).unwrap_or(0)
}

impl WidgetObject for Grid {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let side = match self.orientation() { BoxOrientation::Horizontal => GridSide::Right, BoxOrientation::Vertical => GridSide::Bottom };
        self.attach_object_next_to(child.clone(), None, side, 1, 1).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let id = self.inner.state.borrow().children.iter()
            .find(|e| e.widget.shares_state_with(&child.widget_state()))
            .map(|e| e.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.inner.state.borrow().children.iter().map(|c| c.object.clone()).collect())
    }
}
