//! Module: hex_toolkit::cell_area
//! Purpose: Own reusable renderer areas, row-size contexts, focus, editing and cell views.

use crate::box_layout::BoxOrientation;
use crate::cell_renderer::{
    CellActivation, CellEditable, CellLayout, CellPaint, CellRenderContext, CellRenderer,
    CellRendererClass, CellRendererFlags, CellRendererId, CellRendererMode, CellRendererPixbuf,
    CellRendererText, CellRequestMode, CellRequisition, CellValue,
};
use crate::color::{GdkRgba, ProfiledColor, RgbProfile};
use crate::column_store::{ColumnIter, ColumnModel, ColumnSignalKind};
use crate::css_paint::CssBoxPainter;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::GdkEvent;
use crate::gdk_values::GdkColor;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::layout::{RequestedSize, distribute_natural_allocation};
use crate::signal::{HandlerId, Signal};
use crate::tree_path::TreePath;
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorFill};
use crate::widget::{WidgetClass, WidgetDraw, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

fn area_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Model, kind, msg)
}

fn failure(error: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(
        ErrorDomain::Model,
        ErrorKind::InvalidArgument,
        format!("cell area: source: {:?}", format!("{error:?}")),
    )
}

pub struct CellAreaSource {
    area: Option<CellArea>,
    layout: Option<CellLayout>,
}

impl From<CellArea> for CellAreaSource {
    fn from(area: CellArea) -> Self { Self { area: Some(area), layout: None } }
}
impl From<&CellArea> for CellAreaSource {
    fn from(area: &CellArea) -> Self { area.clone().into() }
}
impl From<Option<CellArea>> for CellAreaSource {
    fn from(area: Option<CellArea>) -> Self { Self { area, layout: None } }
}
impl From<CellLayout> for CellAreaSource {
    fn from(layout: CellLayout) -> Self { Self { area: None, layout: Some(layout) } }
}
impl From<&CellLayout> for CellAreaSource {
    fn from(layout: &CellLayout) -> Self { layout.clone().into() }
}

impl CellAreaSource {
    pub fn resolve(self) -> Result<CellArea, ToolkitError> {
        if let Some(area) = self.area { return Ok(area); }
        let layout = self.layout.unwrap_or_default();
        let area = match layout.get_area() {
            Some(area) => area,
            None => CellAreaBox::with_layout(layout.clone())?.area(),
        };
        if !area.layout().shares_layout_with(&layout) {
            return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
        }
        Ok(area)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CellFocusDirection { TabForward, TabBackward, Up, Down, Left, Right }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CellPackType { Start, End }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellAreaPacking {
    pub expand: bool,
    pub align: bool,
    pub fixed_size: bool,
    pub pack_type: CellPackType,
}

impl Default for CellAreaPacking {
    fn default() -> Self {
        Self { expand: false, align: false, fixed_size: true, pack_type: CellPackType::Start }
    }
}

#[derive(Clone)]
pub struct CellAreaAllocation {
    pub renderer: CellRenderer,
    pub cell: PixelRect,
    pub background: PixelRect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CellAreaLeadingSummary {
    pub leading_icon: Option<crate::cell_renderer::CellLeadingIconMetrics>,
    pub first_content_inset: u32,
}

#[derive(Clone)]
pub struct CellAreaApply {
    pub model: ColumnModel,
    pub iter: ColumnIter,
    pub is_expander: bool,
    pub is_expanded: bool,
    pub path: String,
    stopped: Rc<Cell<bool>>,
}

impl CellAreaApply {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

#[derive(Clone)]
pub struct CellAreaAddEditable {
    pub renderer: Option<CellRenderer>,
    pub editor: CellEditable,
    pub cell: PixelRect,
    pub path: Option<String>,
}

#[derive(Clone)]
pub(crate) struct CellAreaEditableChange {
    pub renderer: CellRenderer,
    pub editor: CellEditable,
}

struct AreaEdit {
    renderer: CellRenderer,
    editor: CellEditable,
    removed: HandlerId,
}

impl AreaEdit {
    fn change(&self) -> CellAreaEditableChange {
        CellAreaEditableChange { renderer: self.renderer.clone(), editor: self.editor.clone() }
    }
}

struct AreaState {
    orientation: BoxOrientation,
    spacing: i32,
    packing: Vec<(CellRendererId, CellAreaPacking)>,
    focus: Option<CellRenderer>,
    last_focus: Option<CellRendererId>,
    current_path: Option<String>,
    editing: Option<AreaEdit>,
    edited_cell: Option<CellRenderer>,
    contexts: Vec<Weak<ContextInner>>,
    group_flags: Vec<(Vec<CellRendererId>, bool)>,
}

#[doc(hidden)]
pub struct AreaInner {
    layout: CellLayout,
    state: RefCell<AreaState>,
    apply: Signal<CellAreaApply>,
    apply_after: Signal<CellAreaApply>,
    add_editable: Signal<CellAreaAddEditable>,
    add_editable_after: Signal<CellAreaAddEditable>,
    remove_editable: Signal<CellAreaEditableChange>,
    rtl: Cell<bool>,
}

impl Drop for AreaInner {
    fn drop(&mut self) {
        if let Some(edit) = self.state.get_mut().editing.take() {
            edit.editor.disconnect_remove_widget(edit.removed);
            edit.editor.set_editing_canceled(true);
            edit.renderer.stop_editing(true);
        }
    }
}

#[derive(Clone)]
pub struct CellArea(Rc<AreaInner>);

impl PartialEq for CellArea {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl Eq for CellArea {}

crate::impl_rc_handle!(CellArea => AreaInner);
pub type WeakCellArea = crate::handle::WeakHandle<CellArea>;

impl fmt::Debug for CellArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellArea").field("cells", &self.0.layout.entries().len()).finish_non_exhaustive()
    }
}

impl CellArea {
    fn with_layout(layout: CellLayout) -> Result<Self, ToolkitError> {
        let area = Self(Rc::new(AreaInner {
            layout,
            state: RefCell::new(AreaState {
                orientation: BoxOrientation::Horizontal, spacing: 0, packing: Vec::new(),
                focus: None, last_focus: None, current_path: None, editing: None,
                edited_cell: None, contexts: Vec::new(), group_flags: Vec::new(),
            }),
            apply: Signal::new(),
            apply_after: Signal::new(),
            add_editable: Signal::new(),
            add_editable_after: Signal::new(),
            remove_editable: Signal::new(),
            rtl: Cell::new(false),
        }));
        area.0.layout.bind_area(area.downgrade())?;
        Ok(area)
    }

    pub fn downgrade(&self) -> WeakCellArea { crate::handle::RcHandle::downgrade(self) }
    pub fn layout(&self) -> CellLayout { self.0.layout.clone() }
    pub fn orientation(&self) -> BoxOrientation { self.0.state.borrow().orientation }
    pub fn get_spacing(&self) -> i32 { self.0.state.borrow().spacing }
    pub fn get_focus_cell(&self) -> Option<CellRenderer> { self.0.state.borrow().focus.clone() }
    pub fn create_context(&self) -> CellAreaContext { CellAreaContext::new(self) }
    pub fn get_edit_widget(&self) -> Option<CellEditable> {
        self.0.state.borrow().editing.as_ref().map(|e| e.editor.clone())
    }

    pub fn set_orientation(&self, value: BoxOrientation) {
        if self.orientation() != value {
            self.0.state.borrow_mut().orientation = value;
            self.reset_contexts();
        }
    }

    pub fn set_spacing(&self, value: i32) {
        if self.get_spacing() != value {
            self.0.state.borrow_mut().spacing = value;
            self.reset_contexts();
        }
    }

    pub fn add(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        self.pack(renderer, CellAreaPacking::default())
    }

    pub fn layout_pack_start(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> {
        self.pack(renderer, CellAreaPacking { expand, pack_type: CellPackType::Start, ..Default::default() })
    }

    pub fn layout_pack_end(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> {
        self.pack(renderer, CellAreaPacking { expand, pack_type: CellPackType::End, ..Default::default() })
    }

    fn pack(&self, renderer: &CellRenderer, packing: CellAreaPacking) -> Result<(), ToolkitError> {
        let id = renderer.id();
        if self.has_renderer(renderer) || self.0.state.borrow().packing.iter().any(|e| e.0 == id) {
            return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
        }
        self.0.state.borrow_mut().packing.push((id, packing));
        let res = if packing.pack_type == CellPackType::End {
            self.0.layout.pack_end(renderer, packing.expand)
        } else {
            self.0.layout.pack_start(renderer, packing.expand)
        };
        if res.is_err() && !self.has_renderer(renderer) {
            self.0.state.borrow_mut().packing.retain(|e| e.0 != id);
        }
        res
    }

    pub(crate) fn layout_changed(&self) -> Result<(), ToolkitError> {
        let current: Vec<CellRendererId> = self.0.layout.entries().iter().map(|e| e.renderer.id()).collect();
        let removed = |id: CellRendererId| !current.contains(&id);
        let (removed_focus, removed_edit) = {
            let mut s = self.0.state.borrow_mut();
            s.packing.retain(|e| !removed(e.0));
            if s.last_focus.is_some_and(removed) { s.last_focus = None; }
            (
                s.focus.as_ref().is_some_and(|f| removed(f.id())),
                s.editing.as_ref().is_some_and(|e| removed(e.renderer.id())),
            )
        };
        if removed_edit { self.stop_editing(true)?; }
        if removed_focus { self.set_focus_cell(None); }
        self.reset_contexts();
        Ok(())
    }

    pub fn remove(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        if !self.has_renderer(renderer) {
            return Err(area_err(ErrorKind::ForeignChild, "cell area: foreign renderer"));
        }
        self.0.layout.remove_renderer(renderer)
    }

    fn has_renderer(&self, renderer: &CellRenderer) -> bool {
        self.0.layout.entries().iter().any(|e| e.renderer.id() == renderer.id())
    }

    pub fn foreach(&self, mut callback: impl FnMut(&CellRenderer) -> bool) {
        for cell in self.0.layout.get_cells() {
            if self.has_renderer(&cell) && callback(&cell) { break; }
        }
    }

    fn packing(&self, renderer: &CellRenderer) -> Result<CellAreaPacking, ToolkitError> {
        let entry = self.0.layout.entries().into_iter().find(|e| e.renderer.id() == renderer.id())
            .ok_or_else(|| area_err(ErrorKind::ForeignChild, "cell area: foreign renderer"))?;
        let stored = self.0.state.borrow().packing.iter()
            .find(|s| s.0 == renderer.id()).map(|s| s.1).unwrap_or_default();
        Ok(CellAreaPacking {
            expand: entry.expand,
            pack_type: if entry.pack_end { CellPackType::End } else { CellPackType::Start },
            ..stored
        })
    }

    pub fn apply_attributes(
        &self,
        model: &ColumnModel,
        iter: &ColumnIter,
        is_expander: bool,
        is_expanded: bool,
    ) -> Result<(), ToolkitError> {
        let request = CellAreaApply {
            model: model.clone(),
            iter: *iter,
            is_expander,
            is_expanded,
            path: model.get_string_from_iter(iter)?,
            stopped: Rc::new(Cell::new(false)),
        };
        let (ordinary, after) = (self.0.apply.snapshot_ids(), self.0.apply_after.snapshot_ids());
        let res = self.0.layout.apply_attributes(model, iter, is_expander, is_expanded);
        if res.is_ok() {
            self.0.state.borrow_mut().current_path = Some(request.path.clone());
            self.flag_visible_groups()?;
        }
        for (sig, ids) in [(&self.0.apply, ordinary), (&self.0.apply_after, after)] {
            if !request.stopped.get() {
                sig.emit_in(&request, &ids, |_, ()| request.stopped.get(), || false);
            }
        }
        res
    }

    pub fn set_focus_cell(&self, renderer: Option<&CellRenderer>) {
        if self.get_focus_cell().as_ref().map(CellRenderer::id) != renderer.map(CellRenderer::id) {
            let mut s = self.0.state.borrow_mut();
            if let Some(r) = renderer { s.last_focus = Some(r.id()); }
            s.focus = renderer.cloned();
        }
    }

    pub fn is_activatable(&self) -> bool {
        self.0.layout.get_cells().iter().any(CellRenderer::is_activatable)
    }

    pub fn focus(&self, direction: CellFocusDirection) -> Result<bool, ToolkitError> {
        let current = self.get_focus_cell();
        if current.is_some() && !self.is_activatable() {
            self.set_focus_cell(None);
            return Ok(false);
        }
        let last = self.0.state.borrow().last_focus;
        let horiz = self.orientation() == BoxOrientation::Horizontal;
        let rtl = self.0.rtl.get();
        enum Cycle { None, Next, Previous, Last }
        let fwd = |rev: bool| if rev { Cycle::Previous } else { Cycle::Next };
        let cycle = match direction {
            CellFocusDirection::TabForward => fwd(rtl),
            CellFocusDirection::TabBackward => fwd(!rtl),
            CellFocusDirection::Up if !horiz || last.is_none() => Cycle::Previous,
            CellFocusDirection::Down if !horiz || last.is_none() => Cycle::Next,
            CellFocusDirection::Left if horiz || last.is_none() => fwd(!rtl),
            CellFocusDirection::Right if horiz || last.is_none() => fwd(rtl),
            _ if current.is_none() => Cycle::Last,
            _ => Cycle::None,
        };
        let mut cells: Vec<_> = self.ordered_cells()?.into_iter().map(|(c, _)| c).collect();
        let next = match cycle {
            Cycle::Last => cells.into_iter().find(|c| Some(c.id()) == last),
            Cycle::None => None,
            cycle => {
                if matches!(cycle, Cycle::Previous) { cells.reverse(); }
                let mut found = current.is_none();
                cells.into_iter().find(|cell| {
                    if current.as_ref().is_some_and(|cur| cur.id() == cell.id()) {
                        found = true;
                        false
                    } else {
                        found
                    }
                })
            }
        };
        self.set_focus_cell(next.as_ref());
        Ok(next.is_some())
    }

    pub fn copy_context(&self, context: &CellAreaContext) -> Result<CellAreaContext, ToolkitError> {
        self.validate_context(context)?;
        let copy = CellAreaContext::new(self);
        *copy.0.groups.borrow_mut() = context.0.groups.borrow().clone();
        Ok(copy)
    }

    fn validate_context(&self, context: &CellAreaContext) -> Result<(), ToolkitError> {
        if context.0.area == *self { Ok(()) }
        else { Err(area_err(ErrorKind::ForeignChild, "cell area: foreign context")) }
    }

    pub(crate) fn reset_contexts(&self) {
        let contexts: Vec<_> = self.0.state.borrow().contexts.iter()
            .filter_map(Weak::upgrade).map(CellAreaContext).collect();
        for ctx in contexts { ctx.reset(); }
    }

    pub fn get_request_mode(&self) -> CellRequestMode {
        if self.orientation() == BoxOrientation::Horizontal { CellRequestMode::HeightForWidth }
        else { CellRequestMode::WidthForHeight }
    }

    pub fn get_preferred_width(&self, ctx: &CellAreaContext, host: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        self.measure(ctx, host, BoxOrientation::Horizontal, None)
    }
    pub fn get_preferred_height(&self, ctx: &CellAreaContext, host: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        self.measure(ctx, host, BoxOrientation::Vertical, None)
    }
    pub fn get_preferred_height_for_width(&self, ctx: &CellAreaContext, host: &CellRenderContext, width: u32) -> Result<CellRequisition, ToolkitError> {
        self.measure(ctx, host, BoxOrientation::Vertical, Some(width))
    }
    pub fn get_preferred_width_for_height(&self, ctx: &CellAreaContext, host: &CellRenderContext, height: u32) -> Result<CellRequisition, ToolkitError> {
        self.measure(ctx, host, BoxOrientation::Horizontal, Some(height))
    }

    pub(crate) fn leading_cell_summary(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
    ) -> Result<CellAreaLeadingSummary, ToolkitError> {
        self.validate_context(context)?;
        let edge_pad = if host.direction == WidgetLayoutDirection::RightToLeft {
            host.style.padding.right
        } else {
            host.style.padding.left
        };
        let pad_total = host.style.padding.left.saturating_add(host.style.padding.right);
        let groups = self.cell_groups()?;
        let cached = context.group_requests(self.orientation(), None, &groups);
        for (group_idx, group) in groups.iter().enumerate() {
            for (r, p) in &group.cells {
                if !r.is_effectively_visible() {
                    continue;
                }
                if let Some(mut icon) = r.leading_icon_metrics(host)? {
                    let natural_slot = icon.slot_width.saturating_add(pad_total);
                    let allocated_slot = if p.fixed_size && group.cells.len() == 1 {
                        cached.get(group_idx).map_or(natural_slot, |req| req.natural.max(natural_slot))
                    } else {
                        natural_slot
                    };
                    let (xpad, _) = r.get_padding();
                    let snap = r.snapshot();
                    let inner_w = allocated_slot
                        .saturating_sub(pad_total)
                        .saturating_sub(u32::from(xpad) * 2);
                    let align_pad = (f64::from(inner_w.saturating_sub(icon.graphic_width)) * f64::from(snap.xalign)).round() as u32;
                    icon.slot_width = allocated_slot;
                    icon.graphic_start = edge_pad.saturating_add(u32::from(xpad)).saturating_add(align_pad);
                    icon.center_offset = f64::from(icon.graphic_start) + f64::from(icon.graphic_width) * 0.5;
                    return Ok(CellAreaLeadingSummary {
                        leading_icon: Some(icon),
                        first_content_inset: icon.graphic_start,
                    });
                }
                let (xpad, _) = r.get_padding();
                return Ok(CellAreaLeadingSummary {
                    leading_icon: None,
                    first_content_inset: edge_pad.saturating_add(u32::from(xpad)),
                });
            }
        }
        Ok(CellAreaLeadingSummary { leading_icon: None, first_content_inset: edge_pad })
    }

    fn inner_cell_area(&self, host: &CellRenderContext, rect: PixelRect) -> Result<PixelRect, ToolkitError> {
        let p = host.style.padding;
        let (l, r) = clipped_insets(p.left, p.right, rect.width());
        let (t, b) = clipped_insets(p.top, p.bottom, rect.height());
        PixelRect::new(rect.x() + i64::from(l), rect.y() + i64::from(t), rect.width() - l - r, rect.height() - t - b).map_err(failure)
    }

    fn request_renderer(
        &self,
        renderer: &CellRenderer,
        orientation: BoxOrientation,
        host: &CellRenderContext,
        for_size: Option<u32>,
    ) -> Result<CellRequisition, ToolkitError> {
        let p = host.style.padding;
        let extra = match orientation {
            BoxOrientation::Horizontal => u64::from(p.left) + u64::from(p.right),
            BoxOrientation::Vertical => u64::from(p.top) + u64::from(p.bottom),
        };
        let for_size = for_size.map(|s| u64::from(s).saturating_sub(extra) as u32);
        let res = match (orientation, for_size) {
            (BoxOrientation::Horizontal, None) => renderer.get_preferred_width(host)?,
            (BoxOrientation::Vertical, None) => renderer.get_preferred_height(host)?,
            (BoxOrientation::Horizontal, Some(s)) => renderer.get_preferred_width_for_height(host, s)?,
            (BoxOrientation::Vertical, Some(s)) => renderer.get_preferred_height_for_width(host, s)?,
        };
        checked_request(u64::from(res.minimum) + extra, u64::from(res.natural) + extra)
    }

    crate::signal_methods! {
        pub connect connect_apply_attributes(&CellAreaApply) => [0.apply];
        pub connect connect_apply_attributes_after(&CellAreaApply) => [0.apply_after];
        pub connect connect_add_editable(&CellAreaAddEditable) => [0.add_editable];
        pub connect connect_add_editable_after(&CellAreaAddEditable) => [0.add_editable_after];
        pub(crate) connect connect_remove_editable(&CellAreaEditableChange) => [0.remove_editable];
        pub disconnect disconnect_remove_editable => [0.remove_editable];
    }

    pub fn disconnect_apply_attributes(&self, id: HandlerId) -> bool {
        self.0.apply.disconnect(id) || self.0.apply_after.disconnect(id)
    }
    pub fn disconnect_add_editable(&self, id: HandlerId) -> bool {
        self.0.add_editable.disconnect(id) || self.0.add_editable_after.disconnect(id)
    }

    fn ordered_cells(&self) -> Result<Vec<(CellRenderer, CellAreaPacking)>, ToolkitError> {
        let (mut start, mut end) = (Vec::new(), Vec::new());
        for entry in self.0.layout.entries() {
            let p = self.packing(&entry.renderer)?;
            if p.pack_type == CellPackType::End { end.push((entry.renderer, p)); }
            else { start.push((entry.renderer, p)); }
        }
        end.reverse();
        start.extend(end);
        Ok(start)
    }

    fn cell_groups(&self) -> Result<Vec<BoxCellGroup>, ToolkitError> {
        let mut groups: Vec<BoxCellGroup> = Vec::new();
        let mut prev_fixed = false;
        for (renderer, p) in self.ordered_cells()? {
            let group = match groups.last_mut() {
                Some(g) if !p.align && !p.fixed_size && !prev_fixed => g,
                _ => {
                    groups.push(BoxCellGroup { cells: Vec::new(), aligned: false, expand_cells: 0, flagged: false });
                    groups.last_mut().expect("group pushed")
                }
            };
            group.aligned |= p.align;
            group.expand_cells += usize::from(p.expand);
            group.cells.push((renderer, p));
            prev_fixed = p.fixed_size;
        }
        let mut s = self.0.state.borrow_mut();
        let same = s.group_flags.len() == groups.len()
            && s.group_flags.iter().zip(&groups).all(|((ids, _), g)| *ids == g.signature());
        if same {
            for (g, (_, flagged)) in groups.iter_mut().zip(&s.group_flags) { g.flagged = *flagged; }
        } else {
            s.group_flags = groups.iter().map(|g| (g.signature(), false)).collect();
        }
        Ok(groups)
    }

    fn flag_visible_groups(&self) -> Result<(), ToolkitError> {
        let groups = self.cell_groups()?;
        self.0.state.borrow_mut().group_flags = groups.iter().map(|g| (g.signature(), g.renderers_visible())).collect();
        Ok(())
    }

    fn current_requests(
        &self,
        cells: &[(CellRenderer, CellAreaPacking)],
        host: &CellRenderContext,
        cross: Option<u32>,
    ) -> Result<Vec<CellRequest>, ToolkitError> {
        let mut out = Vec::new();
        for (r, p) in cells {
            if r.is_effectively_visible() {
                out.push((r.clone(), *p, self.request_renderer(r, self.orientation(), host, cross)?));
            }
        }
        Ok(out)
    }

    fn measure(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        axis: BoxOrientation,
        for_size: Option<u32>,
    ) -> Result<CellRequisition, ToolkitError> {
        self.validate_context(context)?;
        self.0.rtl.set(self.orientation() == BoxOrientation::Horizontal && host.direction == WidgetLayoutDirection::RightToLeft);
        let groups = self.cell_groups()?;
        let (main, spacing) = (self.orientation(), self.get_spacing());
        let mut total = CellRequisition::default();
        if axis == main || for_size.is_none() {
            for (idx, group) in groups.iter().enumerate() {
                let mut gr = CellRequisition::default();
                for (r, _) in &group.cells {
                    if !r.is_effectively_visible() { continue; }
                    let req = self.request_renderer(r, axis, host, for_size)?;
                    accumulate_request(&mut total, req, axis == main, spacing)?;
                    accumulate_request(&mut gr, req, axis == main, spacing)?;
                }
                context.record_group(axis, for_size, &groups, idx, gr)?;
            }
            return Ok(total);
        }
        let size = for_size.expect("constrained");
        let selected = context.selected_groups(main, None, &groups);
        let sizes = distribute_requests(
            &selected.iter().map(|(i, r)| (*r, groups[*i].expand_cells != 0)).collect::<Vec<_>>(),
            i64::from(size), spacing, expand_groups(&groups),
        )?;
        for ((idx, _), sz) in selected.into_iter().zip(sizes) {
            let group = &groups[idx];
            let req = if group.cells.len() == 1 {
                if !group.cells[0].0.is_effectively_visible() {
                    CellRequisition::default()
                } else {
                    self.request_renderer(&group.cells[0].0, axis, host, Some(sz))?
                }
            } else {
                let cells = self.current_requests(&group.cells, host, None)?;
                let sub = allocate_main(&cells, i64::from(sz), spacing, group.expand_cells)?;
                let mut acc = CellRequisition::default();
                for ((r, _, _), s) in cells.iter().zip(sub) {
                    accumulate_request(&mut acc, self.request_renderer(r, axis, host, Some(s))?, false, spacing)?;
                }
                acc
            };
            accumulate_request(&mut total, req, false, spacing)?;
            context.record_group(axis, for_size, &groups, idx, req)?;
        }
        Ok(total)
    }

    fn axis_allocations(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        extent: u32,
        cross_size: u32,
    ) -> Result<Vec<AxisAllocation>, ToolkitError> {
        let groups = self.cell_groups()?;
        let alloc = context.get_allocation();
        let (alloc_ext, alloc_cross) = match self.orientation() {
            BoxOrientation::Horizontal => alloc,
            BoxOrientation::Vertical => (alloc.1, alloc.0),
        };
        let spacing = self.get_spacing();
        let mut cells = Vec::new();
        let mut place = |reqs: Vec<CellRequest>, sizes: Vec<u32>, pos: &mut i64| -> Result<(), ToolkitError> {
            for ((renderer, _, _), size) in reqs.into_iter().zip(sizes) {
                cells.push(AxisAllocation { renderer, position: *pos, size });
                *pos = advance(*pos, size, spacing)?;
            }
            Ok(())
        };
        if alloc_ext <= 0 {
            let reqs = self.current_requests(&self.ordered_cells()?, host, Some(cross_size))?;
            let exp = reqs.iter().filter(|(_, p, _)| p.expand).count();
            let sizes = allocate_main(&reqs, i64::from(extent), spacing, exp)?;
            place(reqs, sizes, &mut 0)?;
        } else {
            let selected = context.selected_groups(self.orientation(), u32::try_from(alloc_cross).ok(), &groups);
            let sizes = distribute_requests(
                &selected.iter().map(|(i, r)| (*r, groups[*i].expand_cells != 0)).collect::<Vec<_>>(),
                i64::from(alloc_ext), spacing, expand_groups(&groups),
            )?;
            let (mut spans, mut pos, mut vis_pos) = (Vec::new(), 0_i64, 0_i64);
            for ((idx, _), sz) in selected.into_iter().zip(sizes) {
                let g = &groups[idx];
                if g.aligned { vis_pos = pos; }
                spans.push((g, vis_pos, sz));
                pos = advance(pos, sz, spacing)?;
                if g.visible() { vis_pos = advance(vis_pos, sz, spacing)?; }
            }
            let mut pos = 0_i64;
            for (group, start, sz) in spans {
                if let [(r, p)] = group.cells.as_slice() {
                    if !r.is_effectively_visible() { continue; }
                    if p.align { pos = start; }
                    let s = if p.fixed_size { sz } else {
                        self.request_renderer(r, self.orientation(), host, Some(cross_size))?.natural.min(sz)
                    };
                    place(vec![(r.clone(), *p, CellRequisition::default())], vec![s], &mut pos)?;
                    continue;
                }
                let reqs = self.current_requests(&group.cells, host, Some(cross_size))?;
                if reqs.is_empty() { continue; }
                let avail = if group.aligned {
                    pos = start;
                    i64::from(sz)
                } else {
                    i64::from(sz).checked_add(start - pos)
                        .ok_or_else(|| area_err(ErrorKind::InvalidArgument, "cell area: invalid value"))?
                };
                let exp = reqs.iter().filter(|(_, p, _)| p.expand).count();
                let sizes = allocate_main(&reqs, avail, spacing, exp)?;
                place(reqs, sizes, &mut pos)?;
            }
        }
        if self.orientation() == BoxOrientation::Horizontal && host.direction == WidgetLayoutDirection::RightToLeft {
            for cell in &mut cells {
                cell.position = i64::from(extent).checked_sub(cell.position)
                    .and_then(|v| v.checked_sub(i64::from(cell.size)))
                    .ok_or_else(|| area_err(ErrorKind::InvalidArgument, "cell area: invalid value"))?;
            }
        }
        Ok(cells)
    }

    pub fn allocate(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        bounds: PixelRect,
        background: PixelRect,
    ) -> Result<Vec<CellAreaAllocation>, ToolkitError> {
        self.validate_context(context)?;
        let main = self.orientation();
        let rtl = main == BoxOrientation::Horizontal && host.direction == WidgetLayoutDirection::RightToLeft;
        self.0.rtl.set(rtl);
        if bounds.width() > i32::MAX as u32 || bounds.height() > i32::MAX as u32 {
            return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
        }
        let (ext, cross) = match main {
            BoxOrientation::Horizontal => (bounds.width(), bounds.height()),
            BoxOrientation::Vertical => (bounds.height(), bounds.width()),
        };
        let cells = self.axis_allocations(context, host, ext, cross)?;
        let count = cells.len();
        let mut allocs = Vec::new();
        for (idx, raw) in cells.into_iter().enumerate() {
            let off = |o: i64| o.checked_add(raw.position).ok_or_else(|| area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
            let cell = match main {
                BoxOrientation::Horizontal => PixelRect::new(off(bounds.x())?, bounds.y(), raw.size, bounds.height()),
                BoxOrientation::Vertical => PixelRect::new(bounds.x(), off(bounds.y())?, bounds.width(), raw.size),
            }.map_err(failure)?;
            if cell.x() > bounds.right() || cell.right() < bounds.x() || cell.y() > bounds.bottom() { break; }
            let last = idx + 1 == count;
            let cell = if last && rtl { rect_from_edges(bounds.x(), cell.y(), cell.right(), cell.bottom())? }
            else if last { rect_from_edges(cell.x(), cell.y(), bounds.right(), bounds.bottom())? }
            else { rect_from_edges(cell.x(), cell.y(), cell.right().min(bounds.right()), cell.bottom().min(bounds.bottom()))? };
            allocs.push(CellAreaAllocation {
                renderer: raw.renderer,
                cell,
                background: box_cell_background(main, rtl, idx == 0, last, cell, bounds, background)?,
            });
        }
        Ok(allocs)
    }

    pub fn foreach_alloc(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        bounds: PixelRect,
        background: PixelRect,
        mut callback: impl FnMut(&CellAreaAllocation) -> bool,
    ) -> Result<(), ToolkitError> {
        for cell in &self.allocate(context, host, bounds, background)? {
            if callback(cell) { break; }
        }
        Ok(())
    }

    pub fn get_cell_allocation(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        renderer: &CellRenderer,
        bounds: PixelRect,
    ) -> Result<Option<PixelRect>, ToolkitError> {
        let mut found = None;
        self.foreach_alloc(context, host, bounds, bounds, |c| {
            if c.renderer.id() == renderer.id() { found = Some(c.cell); }
            found.is_some()
        })?;
        Ok(found)
    }

    pub fn get_cell_at_position(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        bounds: PixelRect,
        x: i64,
        y: i64,
    ) -> Result<Option<CellAreaAllocation>, ToolkitError> {
        if x < bounds.x() || x > bounds.right() || y < bounds.y() || y > bounds.bottom() {
            return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
        }
        let mut found = None;
        self.foreach_alloc(context, host, bounds, bounds, |c| {
            let r = c.cell;
            if x >= r.x() && x < r.right() && y >= r.y() && y < r.bottom() { found = Some(c.clone()); }
            found.is_some()
        })?;
        Ok(found)
    }

    pub fn render(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        bounds: PixelRect,
        background: PixelRect,
        flags: CellRendererFlags,
        draw_focus: bool,
    ) -> Result<CellPaint, ToolkitError> {
        let style_ctx = if draw_focus { Some(host.widget.get_style_context().map_err(failure)?) } else { None };
        let paint_focus = draw_focus && host.widget.has_visible_focus()? && self.0.state.borrow().edited_cell.is_none();
        let focused = flags.contains(CellRendererFlags::FOCUSED);
        let focus_all = focused && draw_focus && !self.is_activatable();
        let focus = focused.then(|| self.get_focus_cell()).flatten();
        let cells = self.allocate(context, host, bounds, background)?;
        let mut paint = CellPaint::default();
        let mut focus_bounds: Option<PixelRect> = None;
        for cell in &cells {
            if !self.has_renderer(&cell.renderer) {
                return Err(area_err(ErrorKind::ForeignChild, "cell area: foreign renderer"));
            }
            let inner = self.inner_cell_area(host, cell.cell)?;
            if focus_all || focus.as_ref().is_some_and(|f| f.id() == cell.renderer.id()) {
                let a = cell.renderer.get_aligned_area(host, flags, inner)?;
                focus_bounds = Some(match focus_bounds {
                    Some(p) => rect_from_edges(p.x().min(a.x()), p.y().min(a.y()), p.right().max(a.right()), p.bottom().max(a.bottom()))?,
                    None => a,
                });
            }
            paint.clipped_fills.extend(cell.renderer.render(host, cell.background, inner, flags)?.clipped_fills);
        }
        if let Some(fb) = focus_bounds.filter(|b| paint_focus && !b.is_empty()) {
            let state = CellRenderer::host_state(host, flags);
            let style = match style_ctx.as_ref() {
                Some(ctx) => ctx.computed_for_state(state).map_err(failure)?,
                None => host.widget.get_style_context().map_err(failure)?.computed_for_state(state).map_err(failure)?,
            };
            let clip = VectorClipRect::from_rect(background).map_err(failure)?;
            let mut painter = CssBoxPainter::with_clip_rect(clip, FlattenOptions::default());
            painter.paint_outline(&style, fb).map_err(failure)?;
            paint.clipped_fills.extend(painter.into_fills());
        }
        Ok(paint)
    }

    pub fn activate(
        &self,
        context: &CellAreaContext,
        host: &CellRenderContext,
        bounds: PixelRect,
        flags: CellRendererFlags,
        edit_only: bool,
    ) -> Result<bool, ToolkitError> {
        let eligible = |r: &CellRenderer| {
            let s = r.snapshot();
            s.visible && if edit_only { s.mode == CellRendererMode::Editable } else { s.mode != CellRendererMode::Inert }
        };
        let renderer = match self.get_focus_cell() {
            Some(f) => eligible(&f).then_some(f),
            None => self.0.layout.get_cells().into_iter().find(eligible),
        };
        let Some(renderer) = renderer else { return Ok(false); };
        let Some(cell) = self.get_cell_allocation(context, host, &renderer, bounds)? else { return Ok(false); };
        self.activate_cell(host, &renderer, None, cell, flags)
    }

    pub fn activate_cell(
        &self,
        host: &CellRenderContext,
        renderer: &CellRenderer,
        event: Option<&GdkEvent>,
        cell: PixelRect,
        flags: CellRendererFlags,
    ) -> Result<bool, ToolkitError> {
        if !self.has_renderer(renderer) {
            return Err(area_err(ErrorKind::ForeignChild, "cell area: foreign renderer"));
        }
        if !renderer.get_sensitive() { return Ok(false); }
        let path = self.0.state.borrow().current_path.clone().unwrap_or_default();
        match renderer.snapshot().mode {
            CellRendererMode::Inert => Ok(false),
            CellRendererMode::Activatable => renderer.activate(
                host,
                &CellActivation { event: event.cloned(), path, background_area: cell, cell_area: cell, flags },
            ),
            CellRendererMode::Editable => {
                let inner = self.inner_cell_area(host, cell)?;
                let Some(editor) = renderer.start_editing(
                    host,
                    &CellActivation { event: event.cloned(), path, background_area: inner, cell_area: inner, flags },
                )? else { return Ok(false); };
                self.0.state.borrow_mut().edited_cell = Some(renderer.clone());
                let weak = self.downgrade();
                let removed = editor.connect_remove_widget(move |_| {
                    if let Some(area) = weak.upgrade() { area.finish_editor(); }
                });
                let path = self.0.state.borrow().current_path.clone();
                if let Some(old) = self.0.state.borrow_mut().editing.replace(AreaEdit {
                    renderer: renderer.clone(), editor: editor.clone(), removed,
                }) {
                    old.editor.disconnect_remove_widget(old.removed);
                }
                let evt = CellAreaAddEditable { renderer: self.get_focus_cell(), editor: editor.clone(), cell, path };
                let (ord, aft) = (self.0.add_editable.snapshot_ids(), self.0.add_editable_after.snapshot_ids());
                self.0.add_editable.emit_in(&evt, &ord, |_, ()| false, || false);
                self.0.add_editable_after.emit_in(&evt, &aft, |_, ()| false, || false);
                if !editor.widget().has_container_parent() {
                    self.clear_editor();
                    return Err(area_err(ErrorKind::InvalidArgument, "cell area: editor not adopted"));
                }
                if let Err(err) = editor.start_editing() {
                    self.stop_editing(true)?;
                    return Err(err);
                }
                editor.widget().grab_focus()?;
                Ok(true)
            }
        }
    }

    fn clear_editor(&self) {
        self.0.state.borrow_mut().edited_cell.take();
        if let Some(edit) = self.0.state.borrow_mut().editing.take() {
            edit.editor.disconnect_remove_widget(edit.removed);
        }
    }

    fn finish_editor(&self) {
        if let Some(change) = self.0.state.borrow().editing.as_ref().map(AreaEdit::change) {
            self.0.remove_editable.emit(&change);
            self.clear_editor();
        }
    }

    pub fn stop_editing(&self, canceled: bool) -> Result<(), ToolkitError> {
        if self.0.state.borrow().edited_cell.is_none() { return Ok(()); }
        let Some(change) = self.0.state.borrow().editing.as_ref().map(AreaEdit::change) else {
            self.clear_editor();
            return Ok(());
        };
        change.renderer.stop_editing(canceled);
        if !canceled { change.editor.editing_done(); }
        self.clear_editor();
        self.0.remove_editable.emit(&change);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct ContextSizes {
    min_w: i32,
    nat_w: i32,
    min_h: i32,
    nat_h: i32,
    alloc_w: i32,
    alloc_h: i32,
}

struct BoxCellGroup {
    cells: Vec<(CellRenderer, CellAreaPacking)>,
    aligned: bool,
    expand_cells: usize,
    flagged: bool,
}

impl BoxCellGroup {
    fn visible(&self) -> bool { self.flagged }
    fn renderers_visible(&self) -> bool { self.cells.iter().any(|(c, _)| c.is_effectively_visible()) }
    fn signature(&self) -> Vec<CellRendererId> { self.cells.iter().map(|(c, _)| c.id()).collect() }
}

#[derive(Clone)]
struct GroupCache {
    axis: BoxOrientation,
    for_size: Option<u32>,
    requests: Vec<CellRequisition>,
}

struct ContextInner {
    area: CellArea,
    state: Cell<ContextSizes>,
    groups: RefCell<Vec<GroupCache>>,
    changed: Signal<()>,
}

#[derive(Clone)]
pub struct CellAreaContext(Rc<ContextInner>);

impl PartialEq for CellAreaContext {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl Eq for CellAreaContext {}

impl fmt::Debug for CellAreaContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellAreaContext").field("state", &self.0.state.get()).finish_non_exhaustive()
    }
}

impl CellAreaContext {
    pub fn new(area: &CellArea) -> Self {
        let ctx = Self(Rc::new(ContextInner {
            area: area.clone(),
            state: Cell::new(ContextSizes::default()),
            groups: RefCell::new(Vec::new()),
            changed: Signal::new(),
        }));
        let mut s = area.0.state.borrow_mut();
        s.contexts.retain(|c| c.strong_count() != 0);
        s.contexts.push(Rc::downgrade(&ctx.0));
        ctx
    }

    pub fn get_area(&self) -> CellArea { self.0.area.clone() }
    pub fn get_preferred_width(&self) -> (i32, i32) { let s = self.0.state.get(); (s.min_w, s.nat_w) }
    pub fn get_preferred_height(&self) -> (i32, i32) { let s = self.0.state.get(); (s.min_h, s.nat_h) }
    pub fn get_allocation(&self) -> (i32, i32) { let s = self.0.state.get(); (s.alloc_w, s.alloc_h) }

    pub fn get_preferred_height_for_width(&self, width: u32) -> Result<CellRequisition, ToolkitError> {
        self.group_sum(BoxOrientation::Vertical, Some(width))
    }
    pub fn get_preferred_width_for_height(&self, height: u32) -> Result<CellRequisition, ToolkitError> {
        self.group_sum(BoxOrientation::Horizontal, Some(height))
    }

    pub fn allocate(&self, width: i32, height: i32) {
        let mut s = self.0.state.get();
        s.alloc_w = width;
        s.alloc_h = height;
        self.0.state.set(s);
    }

    pub fn reset(&self) {
        let before = self.0.state.get();
        self.0.state.set(ContextSizes::default());
        self.0.groups.borrow_mut().clear();
        self.notify_if_changed(before);
    }

    fn notify_if_changed(&self, before: ContextSizes) {
        let a = self.0.state.get();
        if (before.min_w, before.nat_w, before.min_h, before.nat_h) != (a.min_w, a.nat_w, a.min_h, a.nat_h) {
            self.0.changed.emit(&());
        }
    }

    fn push(&self, axis: BoxOrientation, minimum: i32, natural: i32) {
        let before = self.0.state.get();
        let mut after = before;
        match axis {
            BoxOrientation::Horizontal => { after.min_w = after.min_w.max(minimum); after.nat_w = after.nat_w.max(natural); }
            BoxOrientation::Vertical => { after.min_h = after.min_h.max(minimum); after.nat_h = after.nat_h.max(natural); }
        }
        self.0.state.set(after);
        self.notify_if_changed(before);
    }

    fn group_requests(&self, axis: BoxOrientation, for_size: Option<u32>, groups: &[BoxCellGroup]) -> Vec<CellRequisition> {
        let caches = self.0.groups.borrow();
        caches.iter().find(|e| e.axis == axis && e.for_size == for_size)
            .or_else(|| caches.iter().find(|e| e.axis == axis && e.for_size.is_none()))
            .filter(|e| e.requests.len() == groups.len())
            .map_or_else(|| vec![CellRequisition::default(); groups.len()], |e| e.requests.clone())
    }

    fn group_sum(&self, axis: BoxOrientation, for_size: Option<u32>) -> Result<CellRequisition, ToolkitError> {
        let groups = self.0.area.cell_groups()?;
        let reqs = self.group_requests(axis, for_size, &groups);
        sum_groups(&groups, &reqs, axis == self.0.area.orientation(), self.0.area.get_spacing())
    }

    fn record_group(
        &self,
        axis: BoxOrientation,
        for_size: Option<u32>,
        groups: &[BoxCellGroup],
        index: usize,
        request: CellRequisition,
    ) -> Result<(), ToolkitError> {
        let grew = {
            let mut caches = self.0.groups.borrow_mut();
            let slot = caches.iter().position(|e| e.axis == axis && e.for_size == for_size).unwrap_or_else(|| {
                caches.push(GroupCache { axis, for_size, requests: vec![CellRequisition::default(); groups.len()] });
                caches.len() - 1
            });
            let reqs = &mut caches[slot].requests;
            reqs.resize(groups.len(), CellRequisition::default());
            let prev = reqs[index];
            reqs[index] = CellRequisition { minimum: prev.minimum.max(request.minimum), natural: prev.natural.max(request.natural) };
            prev != reqs[index]
        };
        if for_size.is_none() && grew {
            let summed = self.group_sum(axis, None)?;
            self.push(axis, summed.minimum as i32, summed.natural as i32);
        }
        Ok(())
    }

    fn selected_groups(&self, axis: BoxOrientation, for_size: Option<u32>, groups: &[BoxCellGroup]) -> Vec<(usize, CellRequisition)> {
        let last = last_visible_aligned(groups);
        self.group_requests(axis, for_size, groups).into_iter().enumerate()
            .filter(|(i, r)| r.natural != 0 && (last.is_some_and(|l| *i <= l) || groups[*i].visible()))
            .collect()
    }

    fn connect_changed(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    fn disconnect_changed(&self, id: HandlerId) -> bool { self.0.changed.disconnect(id) }
}

#[derive(Clone)]
pub struct CellAreaBox(CellArea);

impl CellAreaBox {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_layout(CellLayout::new()) }
    pub fn with_layout(layout: CellLayout) -> Result<Self, ToolkitError> { Ok(Self(CellArea::with_layout(layout)?)) }
    pub fn area(&self) -> CellArea { self.0.clone() }
    pub fn get_spacing(&self) -> i32 { self.0.get_spacing() }
    pub fn set_spacing(&self, spacing: i32) { self.0.set_spacing(spacing) }

    pub fn pack_start(&self, r: &CellRenderer, expand: bool, align: bool, fixed: bool) -> Result<(), ToolkitError> {
        self.0.pack(r, CellAreaPacking { expand, align, fixed_size: fixed, pack_type: CellPackType::Start })
    }
    pub fn pack_end(&self, r: &CellRenderer, expand: bool, align: bool, fixed: bool) -> Result<(), ToolkitError> {
        self.0.pack(r, CellAreaPacking { expand, align, fixed_size: fixed, pack_type: CellPackType::End })
    }
}

struct AxisAllocation { renderer: CellRenderer, position: i64, size: u32 }
type CellRequest = (CellRenderer, CellAreaPacking, CellRequisition);

fn checked_request(minimum: u64, natural: u64) -> Result<CellRequisition, ToolkitError> {
    if minimum > natural || natural > i32::MAX as u64 {
        return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value"));
    }
    Ok(CellRequisition { minimum: minimum as u32, natural: natural as u32 })
}

fn checked_signed_request(min: i64, nat: i64) -> Result<CellRequisition, ToolkitError> {
    checked_request(min.max(0) as u64, nat.max(min).max(0) as u64)
}

fn clipped_insets(first: u32, last: u32, extent: u32) -> (u32, u32) {
    if u64::from(first) + u64::from(last) > u64::from(extent) { (extent / 2, extent.div_ceil(2)) } else { (first, last) }
}

fn advance(position: i64, size: u32, spacing: i32) -> Result<i64, ToolkitError> {
    position.checked_add(i64::from(size)).and_then(|v| v.checked_add(i64::from(spacing)))
        .ok_or_else(|| area_err(ErrorKind::InvalidArgument, "cell area: invalid value"))
}

fn expand_groups(groups: &[BoxCellGroup]) -> usize { groups.iter().filter(|g| g.expand_cells != 0).count() }
fn last_visible_aligned(groups: &[BoxCellGroup]) -> Option<usize> { groups.iter().rposition(|g| g.aligned && g.visible()) }

fn accumulate_request(total: &mut CellRequisition, req: CellRequisition, sum: bool, spacing: i32) -> Result<(), ToolkitError> {
    if sum {
        let gap = if total.minimum > 0 { i64::from(spacing) } else { 0 };
        *total = checked_signed_request(
            i64::from(total.minimum) + gap + i64::from(req.minimum),
            i64::from(total.natural) + gap + i64::from(req.natural),
        )?;
    } else {
        total.minimum = total.minimum.max(req.minimum);
        total.natural = total.natural.max(req.natural);
    }
    Ok(())
}

fn sum_groups(groups: &[BoxCellGroup], reqs: &[CellRequisition], main: bool, spacing: i32) -> Result<CellRequisition, ToolkitError> {
    let last = last_visible_aligned(groups);
    let mut total = CellRequisition::default();
    for (idx, req) in reqs.iter().enumerate() {
        if main {
            if last.is_none_or(|l| idx > l) && !groups[idx].visible() { continue; }
            let gap = if total.minimum > 0 && req.natural > 0 { i64::from(spacing) } else { 0 };
            total = checked_signed_request(
                i64::from(total.minimum) + gap + i64::from(req.minimum),
                i64::from(total.natural) + gap + i64::from(req.natural),
            )?;
        } else {
            total.minimum = total.minimum.max(req.minimum);
            total.natural = total.natural.max(req.natural);
        }
    }
    Ok(total)
}

fn distribute_requests(cells: &[(CellRequisition, bool)], extent: i64, spacing: i32, expand_count: usize) -> Result<Vec<u32>, ToolkitError> {
    let gaps = i64::from(spacing) * cells.len().saturating_sub(1) as i64;
    let total = cells.iter().map(|(r, _)| i64::from(r.minimum)).sum::<i64>() + gaps;
    let extra = extent.saturating_sub(total).max(0);
    let mut reqs = cells.iter()
        .map(|(r, _)| RequestedSize::new(r.minimum, r.natural).map_err(failure))
        .collect::<Result<Vec<_>, _>>()?;
    let rem = distribute_natural_allocation(u32::try_from(extra).map_err(failure)?, &mut reqs).map_err(failure)?;
    let div = u32::try_from(expand_count).map_err(failure)?;
    let (share, mut rmd) = if div == 0 { (0, 0) } else { (rem / div, rem % div) };
    cells.iter().zip(reqs).map(|((_, exp), req)| {
        let add = if *exp { let b = u32::from(rmd != 0); rmd -= b; share + b } else { 0 };
        req.minimum().checked_add(add).filter(|s| *s <= i32::MAX as u32)
            .ok_or_else(|| area_err(ErrorKind::InvalidArgument, "cell area: invalid value"))
    }).collect()
}

fn allocate_main(cells: &[CellRequest], extent: i64, spacing: i32, expand: usize) -> Result<Vec<u32>, ToolkitError> {
    let reqs: Vec<_> = cells.iter().map(|(_, p, r)| (*r, p.expand)).collect();
    distribute_requests(&reqs, extent, spacing, expand)
}

fn rect_from_edges(x: i64, y: i64, right: i64, bottom: i64) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(x, y, u32::try_from(right - x).map_err(failure)?, u32::try_from(bottom - y).map_err(failure)?).map_err(failure)
}

fn box_cell_background(
    main: BoxOrientation,
    rtl: bool,
    first: bool,
    last: bool,
    cell: PixelRect,
    bounds: PixelRect,
    bg: PixelRect,
) -> Result<PixelRect, ToolkitError> {
    let (mut x, mut y, mut right, mut bottom) = (cell.x(), cell.y(), cell.right(), cell.bottom());
    if main == BoxOrientation::Horizontal {
        if first {
            if rtl {
                let w = i64::from(cell.width()) + i64::from(bg.width()) - i64::from(bounds.width());
                x = bg.right() - w;
                right = bg.right();
            } else { x = bg.x(); }
        }
        if last {
            if rtl { let w = right - x; x = bg.x(); right = x + w; }
            else { right = bg.right(); }
        }
        y = bg.y();
        bottom = bg.bottom();
    } else {
        if first { y = bg.y(); }
        if last { bottom = bg.bottom(); }
        x = bg.x();
        right = bg.right();
    }
    rect_from_edges(x, y, right, bottom)
}

#[derive(Clone)]
pub enum CellViewValue {
    Bool(bool),
    String(Option<String>),
    Color(Option<GdkColor>),
    Rgba(Option<GdkRgba>),
    Model(Option<ColumnModel>),
    Area(CellArea),
    Context(CellAreaContext),
}

struct ViewModel {
    model: ColumnModel,
    handlers: Vec<(ColumnSignalKind, HandlerId)>,
}

impl Drop for ViewModel {
    fn drop(&mut self) {
        for (k, id) in self.handlers.drain(..) { self.model.disconnect(k, id); }
    }
}

struct ViewState {
    model: Option<ViewModel>,
    displayed: Option<ColumnIter>,
    background: GdkRgba,
    background_set: bool,
    draw_sensitive: bool,
    fit_model: bool,
}

struct ViewInner {
    widget: WidgetState,
    measuring: Cell<usize>,
    context_handler: Cell<Option<HandlerId>>,
    area: CellArea,
    context: CellAreaContext,
    state: RefCell<ViewState>,
    render_context: RefCell<Option<CellRenderContext>>,
    widget_error: RefCell<Option<ToolkitError>>,
}

impl Drop for ViewInner {
    fn drop(&mut self) {
        if let Some(h) = self.context_handler.take() { self.context.disconnect_changed(h); }
    }
}

struct MeasureGuard<'a>(&'a Cell<usize>);
impl Drop for MeasureGuard<'_> {
    fn drop(&mut self) { self.0.set(self.0.get() - 1); }
}

/// Displays one row from a column model. The containing control owns interaction.
#[derive(Clone)]
pub struct CellView(Rc<ViewInner>);

// Keep the two lines in one expanding cell so both ellipsize before the metadata.
struct Caption {
    title: CellRenderer,
    subtitle: CellRenderer,
}

impl CellRendererClass for Caption {
    fn get_preferred_width(&self, _: &CellRenderer, ctx: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        let a = self.title.get_preferred_width(ctx)?;
        let b = self.subtitle.get_preferred_width(ctx)?;
        Ok(CellRequisition { minimum: a.minimum.max(b.minimum), natural: a.natural.max(b.natural) })
    }

    fn get_preferred_height(&self, _: &CellRenderer, ctx: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        let a = self.title.get_preferred_height(ctx)?;
        let b = self.subtitle.get_preferred_height(ctx)?;
        Ok(CellRequisition { minimum: a.minimum + b.minimum, natural: a.natural + b.natural })
    }

    fn render(&self, _: &CellRenderer, ctx: &CellRenderContext, a: &CellActivation) -> Result<CellPaint, ToolkitError> {
        let rect = a.cell_area;
        let mid = rect.height() / 2;
        let top = PixelRect::new(rect.x(), rect.y(), rect.width(), mid)?;
        let bottom = PixelRect::new(rect.x(), top.bottom(), rect.width(), rect.height() - mid)?;
        let mut paint = self.title.render(ctx, top, top, a.flags)?;
        let mut secondary = ctx.clone();
        let fg = secondary.style.normal.text;
        secondary.style.normal.text = ProfiledColor::new(fg.channels(), fg.alpha() * 0.74, fg.profile()).map_err(failure)?;
        paint.clipped_fills.extend(self.subtitle.render(&secondary, bottom, bottom, a.flags)?.clipped_fills);
        Ok(paint)
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        match name {
            "text" => self.title.get_property("text").map(Some),
            "subtitle" => self.subtitle.get_property("text").map(Some),
            _ => Ok(None),
        }
    }

    fn set_property(&self, _: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let (line, key) = match name {
            "text" => (&self.title, "text"),
            "subtitle" => (&self.subtitle, "subtitle"),
            _ => return Ok(None),
        };
        line.set_property("text", value)?;
        Ok(Some(vec![key]))
    }
}

fn row_label() -> Result<CellRenderer, ToolkitError> {
    let text = CellRendererText::new().renderer();
    text.set_padding(0, 0)?;
    text.set_property("ellipsize", CellValue::I32(3))?;
    Ok(text)
}

impl WidgetObject for CellView {
    fn widget_state(&self) -> WidgetState { self.widget() }
}

struct CellViewWidgetClass(Weak<ViewInner>);

impl CellViewWidgetClass {
    fn request(&self, axis: BoxOrientation, for_size: i32) -> WidgetAxisSize {
        let unknown = WidgetAxisSize { minimum: -1, natural: -1 };
        let Some(view) = self.0.upgrade().map(CellView) else { return unknown; };
        let res = (|| {
            if for_size < -1 { return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value")); }
            let host = view.render_context()?;
            let size = view.request_axis(&host, axis, u32::try_from(for_size).ok())?;
            Ok(WidgetAxisSize {
                minimum: i32::try_from(size.minimum).map_err(failure)?,
                natural: i32::try_from(size.natural).map_err(failure)?,
            })
        })();
        res.unwrap_or_else(|e| { view.0.widget_error.replace(Some(e)); unknown })
    }
}

impl WidgetClass for CellViewWidgetClass {
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        match self.0.upgrade().map(|v| v.area.get_request_mode()) {
            Some(CellRequestMode::HeightForWidth) => WidgetRequestMode::HeightForWidth,
            Some(CellRequestMode::WidthForHeight) => WidgetRequestMode::WidthForHeight,
            _ => WidgetRequestMode::ConstantSize,
        }
    }
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        self.request(if axis == crate::widget_layout::WidgetLayoutAxis::Horizontal { BoxOrientation::Horizontal } else { BoxOrientation::Vertical }, for_size)
    }

    fn size_allocate(&self, widget: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let view = self.0.upgrade().map(CellView)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        widget.set_allocation(alloc)?;
        let bounds = gdk_bounds(alloc)
            .map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))?;
        if let Err(err) = view.allocate_context(bounds) {
            view.0.widget_error.replace(Some(err));
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        }
        Ok(())
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(view) = self.0.upgrade().map(CellView) else { return Ok(false) };
        match gdk_bounds(view.widget().allocation()).and_then(|bounds| view.paint_row(&draw.context, bounds)) {
            Ok(()) => Ok(true),
            Err(err) => { view.0.widget_error.replace(Some(err)); Ok(false) }
        }
    }
}

fn gdk_bounds(a: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(i64::from(a.x), i64::from(a.y), u32::try_from(a.width).map_err(failure)?, u32::try_from(a.height).map_err(failure)?).map_err(failure)
}

impl CellView {
    /// A themed icon and a single label. Both columns are strings. The first row
    /// is shown initially. The same area can be passed to ComboBox::new_with_area.
    pub fn compact(model: &ColumnModel, text: usize, icon_name: usize) -> Result<Self, ToolkitError> {
        let view = Self::new()?;
        let area = view.area();
        area.set_spacing(8);
        let icon = CellRendererPixbuf::new();
        icon.set_pixel_size(24)?;
        icon.renderer().set_fixed_size(24, 24)?;
        area.layout_pack_start(&icon.renderer(), false)?;
        area.layout().add_attribute(&icon.renderer(), "icon-name", icon_name)?;
        let label = row_label()?;
        area.layout_pack_start(&label, true)?;
        area.layout().add_attribute(&label, "text", text)?;
        view.bind_first(model)
    }

    /// A thumbnail (Arc<ImagePixels>), two text lines and optional trailing text.
    /// Column numbers are zero-based. Supply already decoded pixels.
    pub fn detailed(model: &ColumnModel, title: usize, subtitle: usize, thumbnail: usize, metadata: Option<usize>) -> Result<Self, ToolkitError> {
        let view = Self::new()?;
        let area = view.area();
        area.set_spacing(10);
        let image = CellRendererPixbuf::new();
        image.set_pixel_size(72)?;
        image.renderer().set_padding(8, 6)?;
        area.layout_pack_start(&image.renderer(), false)?;
        area.layout().add_attribute(&image.renderer(), "pixbuf", thumbnail)?;
        let caption = Caption { title: row_label()?, subtitle: row_label()? };
        caption.title.set_property("weight", CellValue::I32(700))?;
        caption.title.set_alignment(0., 1.)?;
        caption.subtitle.set_property("scale", CellValue::F64(0.92))?;
        caption.subtitle.set_alignment(0., 0.)?;
        let text = CellRenderer::new(Rc::new(caption));
        area.layout_pack_start(&text, true)?;
        area.layout().add_attribute(&text, "text", title)?;
        area.layout().add_attribute(&text, "subtitle", subtitle)?;
        if let Some(column) = metadata {
            let value = CellRendererText::new().renderer();
            value.set_alignment(1., 0.5)?;
            value.set_padding(8, 0)?;
            area.layout_pack_end(&value, false)?;
            area.layout().add_attribute(&value, "text", column)?;
        }
        view.bind_first(model)
    }

    fn bind_first(self, model: &ColumnModel) -> Result<Self, ToolkitError> {
        self.set_model(Some(model))?;
        let mut first = ColumnIter::invalid();
        if model.get_iter_first(&mut first)? { self.0.state.borrow_mut().displayed = Some(first); }
        Ok(self)
    }

    /// Show the shared object highlight without changing which row is displayed.
    pub fn set_selected(&self, selected: bool) -> Result<(), ToolkitError> {
        use crate::widget::WidgetStateFlags;
        let w = self.widget();
        if w.get_state_flags().contains(WidgetStateFlags::SELECTED) != selected {
            if selected { w.set_state_flags(WidgetStateFlags::SELECTED, false)?; }
            else { w.unset_state_flags(WidgetStateFlags::SELECTED)?; }
        }
        Ok(())
    }

    pub fn new() -> Result<Self, ToolkitError> {
        Self::new_with_context(&CellAreaBox::new()?.area(), None)
    }

    pub fn new_with_context<'a>(area: &CellArea, context: impl Into<Option<&'a CellAreaContext>>) -> Result<Self, ToolkitError> {
        let ctx = context.into().cloned().unwrap_or_else(|| area.create_context());
        area.validate_context(&ctx)?;
        let view = Self(Rc::new_cyclic(|weak| ViewInner {
            widget: WidgetState::with_builtin_class(Rc::new(CellViewWidgetClass(weak.clone())), "GtkCellView", "cellview"),
            measuring: Cell::new(0),
            context_handler: Cell::new(None),
            area: area.clone(),
            context: ctx.clone(),
            state: RefCell::new(ViewState {
                model: None, displayed: None, background: GdkRgba::new(0.0, 0.0, 0.0, 0.0),
                background_set: false, draw_sensitive: false, fit_model: false,
            }),
            render_context: RefCell::new(None),
            widget_error: RefCell::new(None),
        }));
        let weak = Rc::downgrade(&view.0);
        view.widget().set_owned_body_capture(move || weak.upgrade().map(|i| OwnedWidget::new(CellView(i))))?;
        let weak = Rc::downgrade(&view.0);
        let h = ctx.connect_changed(move |_| {
            if let Some(v) = weak.upgrade() {
                if v.measuring.get() == 0 && !v.widget.is_destroyed() { let _ = v.widget.queue_resize(); }
            }
        });
        view.0.context_handler.set(Some(h));
        Ok(view)
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn area(&self) -> CellArea { self.0.area.clone() }
    pub fn context(&self) -> CellAreaContext { self.0.context.clone() }
    pub fn get_model(&self) -> Option<ColumnModel> { self.0.state.borrow().model.as_ref().map(|m| m.model.clone()) }

    pub fn set_render_context(&self, context: Option<CellRenderContext>) -> Result<(), ToolkitError> {
        if context.is_none() && self.0.render_context.borrow().is_none() { return Ok(()); }
        self.0.render_context.replace(context);
        self.queue_refresh()
    }

    fn render_context(&self) -> Result<CellRenderContext, ToolkitError> {
        match self.0.render_context.borrow().as_ref() {
            Some(source) => Ok(self.host(source)),
            None => CellRenderContext::for_widget(&self.widget()),
        }
    }

    fn writable(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() {
            Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))
        } else { Ok(()) }
    }

    fn queue_refresh(&self) -> Result<(), ToolkitError> {
        self.widget().queue_resize_and_draw()
    }

    pub fn set_model(&self, model: Option<&ColumnModel>) -> Result<(), ToolkitError> {
        self.writable()?;
        match (self.get_model(), model) {
            (None, None) => return Ok(()),
            (Some(current), Some(next)) if current.same_model(next) => return Ok(()),
            _ => {}
        }
        let mut binding = model.map(|m| ViewModel { model: m.clone(), handlers: Vec::new() });
        if let Some(b) = &mut binding {
            for kind in [
                ColumnSignalKind::RowChanged, ColumnSignalKind::RowDeleted,
                ColumnSignalKind::RowHasChildToggled, ColumnSignalKind::RowInserted, ColumnSignalKind::RowsReordered,
            ] {
                let weak = Rc::downgrade(&self.0);
                let id = b.model.connect(kind, move |event| {
                    let Some(inner) = weak.upgrade() else { return };
                    let view = CellView(inner);
                    let (displayed, fit) = {
                        let state = view.0.state.borrow();
                        (state.displayed, state.fit_model)
                    };
                    // Iterators track row identity across insertions and reorders.
                    let affected = displayed.is_some_and(|it| match event.kind {
                        ColumnSignalKind::RowChanged | ColumnSignalKind::RowHasChildToggled => event.iter == Some(it),
                        ColumnSignalKind::RowDeleted => view.get_model().is_some_and(|m| !m.iter_is_valid(&it)),
                        _ => false,
                    });
                    if affected && event.kind == ColumnSignalKind::RowDeleted {
                        view.0.state.borrow_mut().displayed = None;
                    }
                    if affected || (fit && event.kind != ColumnSignalKind::RowsReordered) {
                        view.context().reset();
                        let _ = view.widget().queue_resize();
                        if affected { let _ = view.widget().queue_draw(); }
                    }
                });
                b.handlers.push((kind, id));
            }
        }
        let old = {
            let mut s = self.0.state.borrow_mut();
            s.displayed = None;
            std::mem::replace(&mut s.model, binding)
        };
        drop(old);
        self.context().reset();
        self.queue_refresh()
    }

    pub fn set_displayed_row(&self, path: Option<&TreePath>) -> Result<(), ToolkitError> {
        self.writable()?;
        let model = self.get_model().ok_or_else(|| area_err(ErrorKind::NotFound, "cell area: model missing"))?;
        let iter = match path {
            Some(p) => { let mut it = ColumnIter::invalid(); model.get_iter(&mut it, p)?.then_some(it) }
            None => None,
        };
        if self.0.state.borrow().displayed == iter { return Ok(()); }
        self.0.state.borrow_mut().displayed = iter;
        if !self.0.state.borrow().fit_model {
            self.context().reset();
            self.widget().queue_resize()?;
        }
        self.widget().queue_draw()
    }

    pub fn set_draw_sensitive(&self, value: bool) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.state.borrow().draw_sensitive == value { return Ok(()); }
        self.0.state.borrow_mut().draw_sensitive = value;
        self.widget().notify_property("draw-sensitive");
        self.widget().queue_draw()
    }

    pub fn set_fit_model(&self, value: bool) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.state.borrow().fit_model == value { return Ok(()); }
        self.0.state.borrow_mut().fit_model = value;
        self.widget().notify_property("fit-model");
        self.context().reset();
        self.queue_refresh()
    }

    pub fn set_background_rgba(&self, color: Option<GdkRgba>) -> Result<(), ToolkitError> {
        self.set_background(&[], color)
    }

    fn set_background(&self, written: &[&'static str], color: Option<GdkRgba>) -> Result<(), ToolkitError> {
        self.writable()?;
        let (changed, repaint) = {
            let mut s = self.0.state.borrow_mut();
            let ch = s.background_set != color.is_some();
            let repaint = ch || color.is_some_and(|c| c != s.background);
            s.background_set = color.is_some();
            if let Some(c) = color { s.background = c; }
            (ch, repaint)
        };
        let w = self.widget();
        for name in written { w.notify_property(name); }
        if changed { w.notify_property("background-set"); }
        if repaint { w.queue_draw()?; }
        Ok(())
    }

    fn apply_row(&self, model: &ColumnModel, iter: &ColumnIter) -> Result<(), ToolkitError> {
        self.area().apply_attributes(model, iter, false, false)?;
        if self.0.state.borrow().draw_sensitive {
            for r in self.area().layout().get_cells() { r.set_sensitive(true)?; }
        }
        Ok(())
    }

    fn host(&self, source: &CellRenderContext) -> CellRenderContext {
        let mut h = source.clone();
        h.widget = self.widget();
        h
    }

    fn displayed_iter(&self, model: &ColumnModel) -> Option<ColumnIter> {
        self.0.state.borrow().displayed.filter(|it| model.iter_is_valid(it))
    }

    fn request_axis(&self, host: &CellRenderContext, axis: BoxOrientation, for_size: Option<u32>) -> Result<CellRequisition, ToolkitError> {
        self.0.measuring.set(self.0.measuring.get() + 1);
        let _guard = MeasureGuard(&self.0.measuring);
        self.widget().ensure_computed_style().map_err(failure)?;
        let (area, ctx) = (self.area(), self.context());
        let measure = || match (axis, for_size) {
            (BoxOrientation::Horizontal, None) => area.get_preferred_width(&ctx, host),
            (BoxOrientation::Vertical, None) => area.get_preferred_height(&ctx, host),
            (BoxOrientation::Horizontal, Some(h)) => area.get_preferred_width_for_height(&ctx, host, h),
            (BoxOrientation::Vertical, Some(w)) => area.get_preferred_height_for_width(&ctx, host, w),
        };
        let model = self.get_model();
        if !self.0.state.borrow().fit_model {
            if let Some(m) = &model {
                if let Some(it) = self.displayed_iter(m) { self.apply_row(m, &it)?; }
            }
            return measure();
        }
        let mut req = CellRequisition::default();
        if let Some(m) = &model {
            let mut stack = Vec::new();
            let mut first = ColumnIter::invalid();
            if m.get_iter_first(&mut first)? { stack.push(first); }
            while let Some(it) = stack.pop() {
                self.apply_row(m, &it)?;
                let next = measure()?;
                req.minimum = req.minimum.max(next.minimum);
                req.natural = req.natural.max(next.natural);
                let mut sib = it;
                if m.iter_next(&mut sib)? { stack.push(sib); }
                let mut ch = ColumnIter::invalid();
                if m.iter_children(&mut ch, Some(&it))? { stack.push(ch); }
            }
        }
        if for_size.is_none() {
            let (min, nat) = match axis {
                BoxOrientation::Horizontal => ctx.get_preferred_width(),
                BoxOrientation::Vertical => ctx.get_preferred_height(),
            };
            req = checked_request(min.max(0) as u64, nat.max(0) as u64)?;
        }
        Ok(req)
    }

    pub fn measure(&self, host: &CellRenderContext) -> Result<(CellRequisition, CellRequisition), ToolkitError> {
        let host = self.host(host);
        let w = self.request_axis(&host, BoxOrientation::Horizontal, None)?;
        let h = self.request_axis(&host, BoxOrientation::Vertical, Some(w.minimum))?;
        Ok((w, h))
    }

    fn allocate_context(&self, bounds: PixelRect) -> Result<(), ToolkitError> {
        let (w, h) = (i32::try_from(bounds.width()).map_err(failure)?, i32::try_from(bounds.height()).map_err(failure)?);
        let size = match (self.0.state.borrow().fit_model, self.0.area.orientation()) {
            (true, _) => (w, h),
            (false, BoxOrientation::Horizontal) => (w, -1),
            (false, BoxOrientation::Vertical) => (-1, h),
        };
        let ctx = &self.0.context;
        if ctx.get_allocation() != size { ctx.allocate(size.0, size.1); }
        Ok(())
    }

    pub fn render(&self, source: &CellRenderContext, bounds: PixelRect) -> Result<CellPaint, ToolkitError> {
        self.render_row(&self.host(source), bounds, None)
    }

    pub(crate) fn paint_row(&self, ctx: &crate::widget::WidgetDrawContext, bounds: PixelRect) -> Result<(), ToolkitError> {
        if bounds.intersection(ctx.clip).is_none() { return Ok(()); }
        let paint = self.render_row(&self.render_context()?, bounds, Some(ctx))?;
        ctx.paint_vector_paints(&paint.clipped_fills)
    }

    fn render_row(&self, host: &CellRenderContext, bounds: PixelRect, draw: Option<&crate::widget::WidgetDrawContext>) -> Result<CellPaint, ToolkitError> {
        let (bg_set, bg) = { let s = self.0.state.borrow(); (s.background_set, s.background) };
        let mut paint = CellPaint::default();
        let selected = host.state.contains(WidgetPathState::SELECTED);
        if bg_set && !selected && !bounds.is_empty() {
            let color = bg.to_profiled(RgbProfile::Srgb).map_err(failure)?;
            let clip = VectorClipRect::from_rect(bounds).map_err(failure)?;
            paint.clipped_fills.push(view_background(bounds, color, host)?.with_clip(clip).into());
        }
        if let Some(m) = self.get_model() {
            let Some(it) = self.displayed_iter(&m) else { return Ok(paint); };
            self.apply_row(&m, &it)?;
        }
        let mut flags = if host.state.contains(WidgetPathState::PRELIGHT) { CellRendererFlags::PRELIT } else { CellRendererFlags::default() };
        if selected && !bounds.is_empty() && !match draw {
            Some(ctx) => host.widget.paint_object_selection(ctx, bounds)?,
            None => false,
        } {
            let clip = VectorClipRect::from_rect(bounds)?;
            paint.clipped_fills.push(view_background(bounds, host.style.active.background, host)?.with_clip(clip).into());
            flags = flags.union(CellRendererFlags::SELECTED);
        }
        self.allocate_context(bounds)?;
        paint.clipped_fills.extend(self.area().render(&self.context(), host, bounds, bounds, flags, false)?.clipped_fills);
        Ok(paint)
    }

    pub fn get_property(&self, name: &str) -> Result<CellViewValue, ToolkitError> {
        let s = self.0.state.borrow();
        let ch = |v: f64| (v * f64::from(u16::MAX)) as u16;
        Ok(match name {
            "background-rgba" => CellViewValue::Rgba(Some(s.background)),
            "background-gdk" => CellViewValue::Color(Some(GdkColor { pixel: 0, red: ch(s.background.red), green: ch(s.background.green), blue: ch(s.background.blue) })),
            "background-set" => CellViewValue::Bool(s.background_set),
            "draw-sensitive" => CellViewValue::Bool(s.draw_sensitive),
            "fit-model" => CellViewValue::Bool(s.fit_model),
            "model" => CellViewValue::Model(s.model.as_ref().map(|b| b.model.clone())),
            "cell-area" => CellViewValue::Area(self.area()),
            "cell-area-context" => CellViewValue::Context(self.context()),
            _ => return Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value")),
        })
    }

    pub fn set_property(&self, name: &str, value: CellViewValue) -> Result<(), ToolkitError> {
        match (name, value) {
            ("background", CellViewValue::String(v)) => {
                self.set_background(&["background-gdk", "background-rgba"], v.as_deref().map(GdkRgba::parse).transpose().map_err(failure)?)
            }
            ("background-rgba", CellViewValue::Rgba(v)) => self.set_background(&["background-rgba"], v),
            ("background-gdk", CellViewValue::Color(v)) => {
                let sc = f64::from(u16::MAX);
                self.set_background(&["background-gdk"], v.map(|c| GdkRgba::new(f64::from(c.red) / sc, f64::from(c.green) / sc, f64::from(c.blue) / sc, 1.0)))
            }
            ("background-set", CellViewValue::Bool(v)) => {
                self.writable()?;
                let ch = self.0.state.borrow().background_set != v;
                self.0.state.borrow_mut().background_set = v;
                self.widget().notify_property("background-set");
                if ch { self.widget().queue_draw()?; }
                Ok(())
            }
            ("draw-sensitive", CellViewValue::Bool(v)) => self.set_draw_sensitive(v),
            ("fit-model", CellViewValue::Bool(v)) => self.set_fit_model(v),
            ("model", CellViewValue::Model(v)) => self.set_model(v.as_ref()),
            ("cell-area" | "cell-area-context", _) => Err(area_err(ErrorKind::Unsupported, "construct-only cell view area/context")),
            _ => Err(area_err(ErrorKind::InvalidArgument, "cell area: invalid value")),
        }
    }
}

fn view_background(bounds: PixelRect, color: ProfiledColor, host: &CellRenderContext) -> Result<VectorFill, ToolkitError> {
    let mut path = PathBuilder::new();
    for (i, (x, y)) in [
        (bounds.x(), bounds.y()), (bounds.right(), bounds.y()),
        (bounds.right(), bounds.bottom()), (bounds.x(), bounds.bottom()),
    ].into_iter().enumerate() {
        let pt = PathPoint::new(x as f64, y as f64).map_err(failure)?;
        path.push(if i == 0 { PathCommand::Move(pt) } else { PathCommand::Line(pt) }).map_err(failure)?;
    }
    path.push(PathCommand::Close).map_err(failure)?;
    Ok(VectorFill { path: Arc::new(path.snapshot().flatten(host.flatten).map_err(failure)?), color, rule: PathFillRule::NonZero })
}
