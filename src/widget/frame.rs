//! Module: hex_toolkit::widget::frame
//! Purpose: WidgetState size requests, allocation, layout queueing, frame clock and drawing.
//! Created: 2026-10-05
//! Architecture: Request caches and allocation feed widget_layout; frame trees drive layout,
//! tick and paint phases through the renderer and WidgetDrawContext.

use super::*;
use crate::color::{ProfiledColor, RgbProfile};
use crate::container::{ContainerResizeMode, ContainerResizeQueue};
use crate::css::{CssBackgroundBox, CssComputedStyle, CssCornerRadius};
use crate::dmabuf::{ DmabufFrame, clamp_corner_radii, rasterize_dmabuf_cpu, read_dmabuf_rgba_cropped };
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_pacing::{GdkFrameClock, GdkFramePhase, GdkFramePhases};
use crate::gdk_window::{ GdkDirectDrawing, GdkDrawingContext, GdkWindow, GdkWindowRegion, WeakGdkDrawingContext, WeakGdkWindow };
use crate::geometry::{GdkRectangle, GeometryError, PixelDimensions, PixelRect};
use crate::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
use crate::image::{ImageGeometry, ImageLinearSample, ImagePixels, ImageSnapshot};
use crate::scaling::ScaleFactor;
use crate::size_group::{ SizeGroup, SizeGroupId, SizeGroupRegistry, SizeGroupRequest, SizeGroupWidgetId, SizeGroupWidgetOwner };
use crate::surface::{CpuSurface, RgbaPixel};
use crate::vector_path::{MAX_PATH_COORDINATE, PathFillRule, PathPoint};
use crate::vector_render::{
    VectorClipRect, VectorClippedFill, VectorClippedPaintFill, VectorCompositing, VectorCoverage,
    VectorFill, VectorPaint, VectorScene,
};
use crate::vector_transform::VectorTransform;
use crate::widget_layout::{
    NO_WIDGET_BASELINE, Requisition, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines,
    WidgetLayoutDirection, WidgetRequestMode,
};
use std::collections::VecDeque;

/// Work on the current UI thread since the last snapshot. Damage is counted
/// from each offscreen surface's final, non-overlapping region per paint phase.
/// Native presentations cannot be inferred from these counters.
#[cfg(feature = "render-diagnostics")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderCounts {
    pub paint_requests: u64,
    pub paint_tree_walks: u64,
    pub layout_requests: u64,
    pub layout_tree_walks: u64,
    pub draw_callbacks: u64,
    /// Window backdrop passes, excluding the foreground rim and title bar.
    pub window_backgrounds: u64,
    /// Paned background passes, excluding the splitter handle.
    pub paned_backgrounds: u64,
    pub measures: u64,
    pub allocations: u64,
    pub offscreen_paints: u64,
    pub damaged_pixels: u64,
}

#[cfg(feature = "render-diagnostics")]
thread_local! {
    static COUNTS: Cell<RenderCounts> = Cell::new(RenderCounts::default());
}

#[cfg(feature = "render-diagnostics")]
impl RenderCounts {
    /// Read and reset counters. Call before an operation and after it settles.
    pub fn take() -> Self { COUNTS.with(Cell::take) }

    pub(crate) fn record(update: impl FnOnce(&mut Self)) {
        COUNTS.with(|cell| {
            let mut counts = cell.get();
            update(&mut counts);
            cell.set(counts);
        });
    }
}

pub(super) const WIDGET_OPACITY_CHANNEL_MAX: f64 = u8::MAX as f64;
const NO_BASELINES: WidgetBaselines = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };
const OVERFLOW: GeometryError = ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "geometry: coordinate overflow");
const WIDGET_CACHED_REQUEST_RANGES: usize = 5;

type AxisRequest = (WidgetAxisSize, WidgetBaselines);
type WidgetRendererOwner = Rc<WidgetRenderer>;
type WidgetTickCallback = Rc<dyn Fn(&WidgetTick) -> bool>;

#[inline] fn err_unavail() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable") }
#[inline] fn err_invalid_req() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request") }
#[inline] fn err_coord_range() -> ToolkitError { ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range") }
#[inline] fn err_missing_win() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window") }
#[inline] fn err_wrong_win() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window") }
#[inline] fn err_invalid_expose() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidGeometry, "widget native: invalid expose") }
#[inline] fn err_size_group(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidGeometry, format!("widget class: size group: {:?}", Box::new(e))) }
#[inline] fn err_worker(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {:?}", e)) }
#[inline] fn err_native_wrap(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))) }
#[inline] fn err_drawing(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))) }
#[inline] fn err_native_drawing(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Render, format!("widget native: drawing: {:?}", Box::new(e))) }
#[inline] fn err_style(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))) }
#[inline] fn err_container_resize(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidGeometry, format!("widget class: container resize: {:?}", Box::new(e))) }

#[inline]
fn push_image_quad(list: &RefCell<GpuDrawList>, rect: PixelRect, pixels: QuadPixels) {
    list.borrow_mut().push(GpuDrawOp::ImageQuad { rect, clip: rect, src_w: rect.width(), src_h: rect.height(), pixels });
}

#[derive(Clone, Copy)]
enum WindowDamageRecursion { None, OwnedWindows, AllWindows }

pub(super) fn pixel_rect(r: &GdkRectangle) -> Result<PixelRect, GeometryError> {
    PixelRect::new(i64::from(r.x), i64::from(r.y), r.width.max(0) as u32, r.height.max(0) as u32)
}

fn other_axis(axis: WidgetLayoutAxis) -> WidgetLayoutAxis {
    match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal }
}

fn axis_index(axis: WidgetLayoutAxis) -> usize {
    match axis { WidgetLayoutAxis::Horizontal => 0, WidgetLayoutAxis::Vertical => 1 }
}

#[derive(Clone, Copy, Default)]
pub(super) enum MarginNotificationOrder { #[default] Physical, Start, End }

#[derive(Clone, Copy)]
pub(super) struct LayoutNotificationPolicy {
    pub(super) direction: WidgetLayoutDirection,
    pub(super) margin_order: MarginNotificationOrder,
}

impl WidgetState {
    pub fn margin_start(&self) -> i16 { self.layout_properties().margins().start(self.direction()) }
    pub fn margin_end(&self) -> i16 { self.layout_properties().margins().end(self.direction()) }
    pub fn margin_left(&self) -> i16 { self.layout_properties().margins().left }
    pub fn margin_right(&self) -> i16 { self.layout_properties().margins().right }
    pub fn margin_top(&self) -> i16 { self.layout_properties().margins().top }
    pub fn margin_bottom(&self) -> i16 { self.layout_properties().margins().bottom }

    pub fn set_margin_start(&self, margin: i16) {
        let dir = self.direction();
        let m = margin.max(0);
        let _ = self.update_layout_ordered(|p| p.margins = p.margins.with_start(dir, m), MarginNotificationOrder::Start);
    }

    pub fn set_margin_end(&self, margin: i16) {
        let dir = self.direction();
        let m = margin.max(0);
        let _ = self.update_layout_ordered(|p| p.margins = p.margins.with_end(dir, m), MarginNotificationOrder::End);
    }

    pub fn set_margin_left(&self, m: i16) { let _ = self.update_layout(|p| p.margins.left = m.max(0)); }
    pub fn set_margin_right(&self, m: i16) { let _ = self.update_layout(|p| p.margins.right = m.max(0)); }
    pub fn set_margin_top(&self, m: i16) { let _ = self.update_layout(|p| p.margins.top = m.max(0)); }
    pub fn set_margin_bottom(&self, m: i16) { let _ = self.update_layout(|p| p.margins.bottom = m.max(0)); }
    pub(super) fn bump_layout_revision(&self) { self.inner.layout_revision.set(self.inner.layout_revision.get().wrapping_add(1)); }

    fn call_class<T>(&self, f: impl FnOnce(&dyn WidgetClass) -> T) -> Result<T, ToolkitError> {
        self.ensure_live()?;
        Ok(f(self.inner.class.as_ref()))
    }

    pub fn request_mode(&self) -> Result<WidgetRequestMode, ToolkitError> {
        if let Some(mode) = self.inner.frame.request_cache.borrow().mode { return Ok(mode); }
        let mode = self.call_class(|c| c.get_request_mode(self))?;
        self.inner.frame.request_cache.borrow_mut().mode = Some(mode);
        Ok(mode)
    }

    pub(crate) fn discard_request_cache(&self) {
        self.inner.frame.committed_layout.set(None);
        *self.inner.frame.request_cache.borrow_mut() = WidgetSizeRequestCache::default();
    }

    fn ensure_request_cache(&self) {
        if std::mem::replace(&mut self.inner.frame.request.borrow_mut().resize, false) {
            *self.inner.frame.request_cache.borrow_mut() = WidgetSizeRequestCache::default();
        }
    }

    pub fn has_baseline_support(&self) -> Result<bool, ToolkitError> { self.call_class(|c| c.has_baseline_support(self)) }

    pub fn adjust_size_request(&self, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        self.call_class(|c| c.adjust_size_request(self, axis, req))?
    }

    pub fn adjust_size_allocation(&self, axis: WidgetLayoutAxis, alloc: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        self.call_class(|c| c.adjust_size_allocation(self, axis, alloc))?
    }

    pub fn adjust_baseline_request(&self, baselines: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        self.call_class(|c| c.adjust_baseline_request(self, baselines))?
    }

    pub fn adjust_baseline_allocation(&self, baseline: i32) -> Result<i32, ToolkitError> {
        self.call_class(|c| c.adjust_baseline_allocation(self, baseline))?
    }

    pub(crate) fn bind_size_group_registry(&self, registry: &SizeGroupRegistry, id: SizeGroupWidgetId) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if let Some((known, known_id)) = self.inner.size_group.borrow().as_ref() && let Some(known) = known.upgrade()
        {
            if !known.shares_registry_with(registry) { return Err(err_unavail()); }
            if *known_id == id { return Ok(()); }
        }
        *self.inner.size_group.borrow_mut() = Some((registry.downgrade(), id));
        self.inner.size_group_owner.replace(Some(SizeGroupWidgetOwner::new(registry, id)));
        Ok(())
    }

    pub(crate) fn retain_size_group_membership(&self, group: &SizeGroup) -> Result<(), WidgetError> {
        self.ensure_live()?;
        self.inner.size_group_owner.borrow_mut().as_mut().ok_or_else(err_unavail)?.retain(group)
    }

    pub(crate) fn release_size_group_membership(&self, id: SizeGroupId) {
        let _ = self.inner.size_group_owner.borrow_mut().as_mut().and_then(|o| o.release(id));
    }

    pub(crate) fn release_size_group_registry(&self, id: SizeGroupWidgetId) {
        if self.inner.size_group.borrow().as_ref().is_some_and(|(_, known)| *known == id) {
            self.inner.size_group.replace(None);
            self.inner.size_group_owner.replace(None);
        }
    }

    fn size_group_binding(&self) -> Option<(SizeGroupRegistry, SizeGroupWidgetId)> {
        self.inner.size_group.borrow().as_ref().and_then(|(r, id)| r.upgrade().map(|r| (r, *id)))
    }

    fn ungrouped_request(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<AxisRequest, ToolkitError> {
        if for_size < -1 { return Err(err_invalid_req()); }
        self.validate_pending_style().map_err(|_| err_unavail())?;
        self.ensure_request_cache();
        let mut styled = false;
        if self.inner.frame.request_cache.borrow().mode.is_none() {
            self.prepare_style_for_request().map_err(|_| err_unavail())?;
            styled = true;
        }
        let mode = self.request_mode()?;
        let mut constraint = if mode == WidgetRequestMode::ConstantSize { -1 } else { for_size };
        let cache_key = constraint;
        if let Some(cached) = self.inner.frame.request_cache.borrow().axes[axis_index(axis)].lookup(cache_key) {
            return Ok((cached.size, cached.baselines));
        }
        if !styled { self.prepare_style_for_request().map_err(|_| err_unavail())?; }
        if constraint >= 0 {
            let opposite = other_axis(axis);
            let request = self.preferred_axis(opposite, -1)?;
            let alloc = self.adjust_size_allocation(
                opposite,
                WidgetAxisAllocation { request, position: 0, size: constraint },
            )?;
            constraint = alloc.size.max(alloc.request.minimum);
        }
        let children = self.style_traversal();
        if constraint < -1 { return Err(err_invalid_req()); }
        self.ensure_request_cache();
        #[cfg(feature = "render-diagnostics")]
        RenderCounts::record(|c| c.measures += 1);
        let (raw, baseline) = if axis == WidgetLayoutAxis::Vertical && self.has_baseline_support()? {
            self.call_class(|c| c.get_preferred_height_and_baseline_for_width(self, constraint))?
        } else {
            (self.call_class(|c| c.preferred_size(self, axis, constraint))?, NO_BASELINES)
        };
        drop(children);
        if raw.minimum < 0 || raw.natural < raw.minimum { return Err(err_invalid_req()); }
        let adjusted = self.adjust_size_request(axis, raw)?;
        let size = if adjusted.minimum < raw.minimum || adjusted.natural < raw.natural || adjusted.minimum > adjusted.natural
        { raw } else { adjusted };
        let baselines = if axis == WidgetLayoutAxis::Vertical && self.vertical_alignment_with_baseline() == WidgetAlignment::Baseline
            && baseline.minimum != -1 && baseline.natural != -1
        { self.adjust_baseline_request(baseline)? } else { NO_BASELINES };
        self.inner.frame.request_cache.borrow_mut().axes[axis_index(axis)].commit(cache_key, WidgetCachedRequest { size, baselines });
        Ok((size, baselines))
    }

    fn measured_request(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<AxisRequest, ToolkitError> {
        self.ensure_live()?;
        if for_size < -1 { return Err(err_invalid_req()); }
        if !self.is_visible() && !self.is_toplevel() {
            return Ok((WidgetAxisSize { minimum: 0, natural: 0 }, NO_BASELINES));
        }
        let Some((registry, id)) = self.size_group_binding() else { return self.ungrouped_request(axis, for_size); };
        if !registry.has_widget_memberships(id).map_err(err_size_group)? { return self.ungrouped_request(axis, for_size); }
        for peer in registry.peers(id, axis).map_err(err_size_group)?.peers {
            if let Some(peer) = peer.widget.upgrade() { peer.ensure_computed_style().map_err(|_| err_unavail())?; }
        }
        let mut provider_error = None;
        let measured = registry.measure(id, axis, u32::try_from(for_size).ok(), &mut |query| {
            let peer = query.peer.widget.upgrade().ok_or_else(|| {
                ToolkitError::new(ErrorDomain::Layout, ErrorKind::Destroyed, "size group: destroyed widget")
            })?;
            match peer.ungrouped_request(query.axis, query.for_size.map_or(-1, |s| s as i32)) {
                Ok((size, baselines)) => Ok(SizeGroupRequest {
                    size: RequestedSize::new(size.minimum as u32, size.natural as u32)?,
                    baselines: (query.include_baselines && baselines.minimum >= 0 && baselines.natural >= 0).then_some(baselines),
                }),
                Err(error) => {
                    provider_error = Some(error);
                    Err(ToolkitError::new(
                        ErrorDomain::Layout,
                        ErrorKind::InvalidArgument,
                        "size group: provider rejected: widget class request",
                    ))
                }
            }
        });
        let measured = match measured { Ok(v) => v, Err(e) => return Err(provider_error.unwrap_or_else(|| err_size_group(e))) };
        Ok((
            WidgetAxisSize { minimum: measured.size.minimum() as i32, natural: measured.size.natural() as i32 },
            measured.baselines.unwrap_or(NO_BASELINES),
        ))
    }

    pub(crate) fn grouped_request(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<Option<WidgetAxisSize>, ToolkitError> {
        let Some((registry, id)) = self.size_group_binding() else { return Ok(None) };
        if !registry.has_widget_memberships(id).map_err(err_size_group)?
            || registry.peers(id, axis).map_err(err_size_group)?.peers.len() < 2
        { return Ok(None); }
        self.measured_request(axis, for_size).map(|(s, _)| Some(s))
    }

    pub fn preferred_axis(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        self.measured_request(axis, for_size).map(|r| r.0)
    }

    pub fn preferred_height_and_baseline_for_width(&self, width: i32) -> Result<AxisRequest, ToolkitError> {
        self.measured_request(WidgetLayoutAxis::Vertical, width)
    }

    pub fn get_preferred_height_and_baseline_for_width(&self, width: i32) -> Result<AxisRequest, ToolkitError> {
        self.measured_request(WidgetLayoutAxis::Vertical, width)
    }

    pub fn get_preferred_width(&self) -> Result<WidgetAxisSize, ToolkitError> { self.preferred_axis(WidgetLayoutAxis::Horizontal, -1) }
    pub fn get_preferred_height(&self) -> Result<WidgetAxisSize, ToolkitError> { self.preferred_axis(WidgetLayoutAxis::Vertical, -1) }

    pub fn get_preferred_width_for_height(&self, height: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if height < 0 { return Err(err_invalid_req()); }
        self.preferred_axis(WidgetLayoutAxis::Horizontal, height)
    }

    pub fn get_preferred_height_for_width(&self, width: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if width < 0 { return Err(err_invalid_req()); }
        self.preferred_axis(WidgetLayoutAxis::Vertical, width)
    }

    pub fn get_child_requisition(&self) -> Result<Requisition, ToolkitError> {
        self.preferred_requests_with_baselines(false).map(|r| r.0)
    }

    pub fn get_requisition(&self) -> Result<Requisition, ToolkitError> { self.get_child_requisition() }
    pub fn get_preferred_size(&self) -> Result<(Requisition, Requisition), ToolkitError> { self.preferred_size() }
    pub fn allocated_size(&self) -> (GdkRectangle, i32) { (self.inner.allocated_size.get(), self.inner.allocated_size_baseline.get()) }

    pub fn connect_size_allocate(&self, cb: impl Fn(&GdkRectangle) + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.allocated.connect(cb))
    }

    pub fn disconnect_size_allocate(&self, handler: HandlerId) -> bool { self.inner.allocated.disconnect(handler) }
    pub(crate) fn own_allocation_needed(&self) -> bool { self.inner.allocation_needed.get() }

    pub(crate) fn needs_allocate(&self) -> bool {
        if !self.is_visible() || !self.is_child_visible() { return false; }
        let req = self.inner.frame.request.borrow();
        self.own_allocation_needed() || req.resize || req.allocate_child
    }

    pub(crate) fn ensure_allocate(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !self.needs_allocate() { return Ok(()); }
        self.ensure_request_cache();
        if self.own_allocation_needed() {
            let (alloc, baseline) = self.allocated_size();
            return self.size_allocate_with_baseline(alloc, baseline);
        }
        self.ensure_child_allocations()
    }

    fn check_resize_or_allocate(&self) -> Result<(), ToolkitError> {
        // A descendant allocation alone must not run the native window's resize path.
        if self.own_allocation_needed() && self.needs_allocate() && self.call_class(|c| c.check_resize(self))?? { return Ok(()); }
        self.ensure_allocate()
    }

    fn ensure_child_allocations(&self) -> Result<(), ToolkitError> {
        if !std::mem::replace(&mut self.inner.frame.request.borrow_mut().allocate_child, false) { return Ok(()); }
        let result = (|| -> Result<(), ToolkitError> {
            let children = self.capture_owning_body()?.all_children()?;
            children.iter().try_for_each(|c| c.widget_state().ensure_allocate())
        })();
        if result.is_err() { self.inner.frame.request.borrow_mut().allocate_child = true; }
        result
    }

    pub fn size_allocate_with_baseline(&self, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !self.is_visible() && !self.is_toplevel() { return Ok(()); }
        let allocation = GdkRectangle { width: allocation.width.max(0), height: allocation.height.max(0),..allocation };
        let allocation_needed = self.inner.allocation_needed.replace(false);
        let result = self.commit_allocation(allocation, baseline, allocation_needed);
        if result.is_err() { self.inner.allocation_needed.set(true); }
        result
    }

    fn commit_allocation(&self, allocation: GdkRectangle, baseline: i32, allocation_needed: bool) -> Result<(), ToolkitError> {
        let baseline = if baseline != NO_WIDGET_BASELINE
            && (self.vertical_alignment_with_baseline() != WidgetAlignment::Baseline || !self.has_baseline_support()?)
        { NO_WIDGET_BASELINE } else { baseline };
        let frame = &self.inner.frame;
        if !allocation_needed && !self.inner.allocation_needed.get()
            && !frame.request.borrow().resize && frame.committed_layout.get() == Some(self.inner.layout_revision.get())
            && self.allocated_size() == (allocation, baseline)
        { return self.ensure_child_allocations(); }
        frame.committed_layout.set(None);
        let prev_alloc = self.allocation();
        let prev_clip = self.clip();
        let prev_base = self.allocated_baseline();
        self.inner.allocated_size.set(allocation);
        self.inner.allocated_size_baseline.set(baseline);
        let (w_req, h_req) = if self.request_mode()? == WidgetRequestMode::HeightForWidth {
            (self.preferred_axis(WidgetLayoutAxis::Horizontal, -1)?, self.preferred_axis(WidgetLayoutAxis::Vertical, allocation.width)?)
        } else {
            let h = self.preferred_axis(WidgetLayoutAxis::Vertical, -1)?;
            (self.preferred_axis(WidgetLayoutAxis::Horizontal, allocation.height)?, h)
        };
        let horiz = self.adjust_size_allocation(
            WidgetLayoutAxis::Horizontal,
            WidgetAxisAllocation { request: w_req, position: allocation.x, size: allocation.width },
        )?;
        let vert = self.adjust_size_allocation(
            WidgetLayoutAxis::Vertical,
            WidgetAxisAllocation { request: h_req, position: allocation.y, size: allocation.height },
        )?;
        let adj_base = if baseline >= 0 { self.adjust_baseline_allocation(baseline)? } else { baseline };
        let candidate = GdkRectangle { x: horiz.position, y: vert.position, width: horiz.size, height: vert.size };
        let inside = candidate.x >= allocation.x && candidate.y >= allocation.y
            && i64::from(candidate.x) + i64::from(candidate.width) <= i64::from(allocation.x) + i64::from(allocation.width)
            && i64::from(candidate.y) + i64::from(candidate.height) <= i64::from(allocation.y) + i64::from(allocation.height);
        let mut adjusted = if inside { candidate } else { allocation };
        adjusted.width = adjusted.width.max(1);
        adjusted.height = adjusted.height.max(1);
        let alloc_changed = prev_alloc != adjusted || prev_base != adj_base;
        if !allocation_needed && !self.inner.allocation_needed.get() && !alloc_changed { return self.ensure_child_allocations(); }
        self.bump_layout_revision();
        self.inner.allocated_baseline.set(adj_base);
        // Consume this allocation before callbacks can request another one
        // (for example when wrapping text changes the required row height).
        { let mut req = frame.request.borrow_mut(); req.allocate = false; req.allocate_child = false; }
        let children = self.style_traversal();
        #[cfg(feature = "render-diagnostics")]
        RenderCounts::record(|c| c.allocations += 1);
        self.inner.class.size_allocate(self, adjusted, adj_base)?;
        drop(children);
        if self.allocation() == adjusted { frame.committed_layout.set(Some(self.inner.layout_revision.get())); }
        self.inner.allocated.emit(&adjusted);
        let cur_clip = self.clip();
        let size_changed = prev_alloc.width != adjusted.width || prev_alloc.height != adjusted.height
            || prev_clip.width != cur_clip.width || prev_clip.height != cur_clip.height;
        let pos_changed = prev_alloc.x != adjusted.x || prev_alloc.y != adjusted.y
            || prev_clip.x != cur_clip.x || prev_clip.y != cur_clip.y;
        if self.get_mapped() && self.inner.frame.redraw_on_allocate.get() {
            let rects = [prev_clip, cur_clip];
            let moved = !self.get_has_window() && pos_changed;
            let resized = size_changed || prev_base != adj_base;
            if resized {
                self.invalidate_allocation_damage(&rects, WindowDamageRecursion::OwnedWindows, true)?;
            } else if moved {
                self.invalidate_allocation_damage(&rects, WindowDamageRecursion::None, false)?;
            }
        }
        if alloc_changed || prev_clip != cur_clip {
            if let Some(parent) = self.checked_container_parent()?
                && parent.tagged_container().is_some_and(|c| c.reallocate_redraws() && parent.get_realized())
            {
                parent.invalidate_allocation_damage(&[parent.clip()], WindowDamageRecursion::OwnedWindows, true)?;
            }
        }
        self.ensure_child_allocations()
    }

    fn invalidate_allocation_damage(
        &self,
        rectangles: &[GdkRectangle],
        recursion: WindowDamageRecursion,
        translate_own_window: bool,
    ) -> Result<(), ToolkitError> {
        // Clocked widgets and raster toplevels consume both clips in one paint.
        if self.bound_frame_clock()?.is_some() || self.in_raster_toplevel() {
            self.inner.frame.request.borrow_mut().allocation_damage.extend_from_slice(rectangles);
            self.invalidate_retained_drawing();
            return self.request_widget_phase(GdkFramePhase::Paint);
        }
        if let Some(window) = self.get_window() {
            window.native_display().worker().wait_native(self.invalidate_damage(rectangles, recursion, translate_own_window))
                .map_err(err_worker).and_then(|r| r).map_err(err_native_wrap)?;
        }
        self.queue_draw()
    }

    async fn invalidate_damage(
        &self,
        rectangles: &[GdkRectangle],
        recursion: WindowDamageRecursion,
        translate_own_window: bool,
    ) -> Result<(), ToolkitError> {
        let window = self.get_window().ok_or_else(err_missing_win)?;
        let scale = window.get_scale_factor();
        let mut region = GdkWindowRegion::default();
        for rect in rectangles {
            if rect.width <= 0 || rect.height <= 0 { continue; }
            let physical = pixel_rect(rect).ok().and_then(|logical| scale.damage_rect(logical).ok()).ok_or_else(err_coord_range)?;
            region.union_rectangle(physical);
        }
        if region.is_empty() { return Ok(()); }
        let weak = self.downgrade();
        if translate_own_window && self.get_has_window() && self.has_container_parent() {
            let [x, y] = window.damage_position().await?;
            region = region.translated(-x, -y)?;
        }
        match recursion {
            WindowDamageRecursion::None => window.invalidate_region(&region, false).await,
            WindowDamageRecursion::AllWindows => window.invalidate_region(&region, true).await,
            WindowDamageRecursion::OwnedWindows => {
                window.invalidate_maybe_recurse(&region, |child| {
                        child.get_user_data().is_some_and(|data| {
                            data.downcast_ref::<WeakWidgetState>().is_some_and(|o| o.ptr_eq(&weak))
                        })
                    }).await
            }
        }?;
        Ok(())
    }

    pub fn size_allocate_default(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        self.set_allocation(allocation)?;
        if !self.get_realized() || !self.get_has_window() || (self.get_window().is_none() && self.in_raster_toplevel()) {
            return Ok(());
        }
        (|| -> Result<(), ToolkitError> {
            let window = self.get_window().ok_or_else(err_missing_win)?;
            window.native_display().worker().wait_native(window.move_resize(
                    f64::from(allocation.x),
                    f64::from(allocation.y),
                    f64::from(allocation.width),
                    f64::from(allocation.height),
                )).map_err(err_worker)??;
            Ok(())
        })().map_err(err_native_wrap)
    }

    pub fn allocation(&self) -> GdkRectangle { self.inner.allocation.get() }
    pub fn clip(&self) -> GdkRectangle { self.inner.clip.get() }
    pub fn allocated_width(&self) -> i32 { self.allocation().width }
    pub fn allocated_height(&self) -> i32 { self.allocation().height }
    pub fn allocated_baseline(&self) -> i32 { self.inner.allocated_baseline.get() }

    pub fn set_allocation(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        if !self.is_visible() && !self.is_toplevel() { return Err(err_invalid_req()); }
        self.store_allocation(allocation)
    }

    pub(crate) fn set_allocation_unchecked(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        if allocation.width < 0 || allocation.height < 0 { return Err(err_invalid_req()); }
        self.store_allocation(allocation)
    }

    fn store_allocation(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.bump_layout_revision();
        if self.inner.allocation.get() != allocation { self.invalidate_retained_drawing(); }
        self.inner.allocation.set(allocation);
        self.inner.clip.set(allocation);
        Ok(())
    }

    pub(crate) fn set_allocation_clip(&self, clip: GdkRectangle) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if clip.width < 0 || clip.height < 0 { return Err(err_invalid_req()); }
        self.bump_layout_revision();
        if self.inner.clip.get() != clip { self.invalidate_retained_drawing(); }
        self.inner.clip.set(clip);
        Ok(())
    }

    pub fn set_clip(&self, clip: GdkRectangle) -> Result<(), ToolkitError> {
        if !self.is_visible() && !self.is_toplevel() { return Ok(()); }
        self.set_allocation_clip(clip)?;
        let window = self.get_window().map(|w| w.native_window());
        let mut inherited = clip;
        let mut parent = self.checked_container_parent()?;
        while let Some(widget) = parent {
            if widget.get_window().map(|w| w.native_window()) != window { break; }
            let expanded = widget.clip().union(&inherited).map_err(|_| err_invalid_req())?;
            if expanded == widget.clip() { break; }
            widget.bump_layout_revision();
            widget.inner.clip.set(expanded);
            inherited = expanded;
            parent = widget.checked_container_parent()?;
        }
        Ok(())
    }

    pub fn intersect(&self, rectangle: &GdkRectangle) -> Result<Option<GdkRectangle>, GeometryError> {
        let allocation = self.allocation();
        let mut intersection = allocation.intersect(rectangle)?;
        if self.get_has_window() && let Some(rect) = &mut intersection
        { rect.x = rect.x.checked_sub(allocation.x).ok_or(OVERFLOW)?; rect.y = rect.y.checked_sub(allocation.y).ok_or(OVERFLOW)?; }
        Ok(intersection)
    }

    pub fn layout_properties(&self) -> WidgetLayoutProperties { self.inner.layout.get() }
    pub fn horizontal_alignment(&self) -> WidgetAlignment { self.layout_properties().horizontal_alignment() }
    pub fn vertical_alignment(&self) -> WidgetAlignment { self.layout_properties().vertical_alignment() }
    pub fn vertical_alignment_with_baseline(&self) -> WidgetAlignment { self.layout_properties().vertical_alignment_with_baseline() }
    pub fn size_request(&self) -> WidgetSizeRequest { self.layout_properties().size_request() }
    pub fn horizontal_expand(&self) -> bool { self.layout_properties().expansion(WidgetLayoutAxis::Horizontal).requested }
    pub fn horizontal_expand_set(&self) -> bool { self.layout_properties().expansion(WidgetLayoutAxis::Horizontal).explicitly_set }
    pub fn vertical_expand(&self) -> bool { self.layout_properties().expansion(WidgetLayoutAxis::Vertical).requested }
    pub fn vertical_expand_set(&self) -> bool { self.layout_properties().expansion(WidgetLayoutAxis::Vertical).explicitly_set }

    pub(super) fn update_layout(&self, edit: impl FnOnce(&mut WidgetLayoutProperties)) -> Result<(), ToolkitError> {
        self.update_layout_ordered(edit, MarginNotificationOrder::Physical)
    }

    fn update_layout_ordered(
        &self,
        edit: impl FnOnce(&mut WidgetLayoutProperties),
        margin_order: MarginNotificationOrder,
    ) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let previous = self.inner.layout.get();
        let mut current = previous;
        edit(&mut current);
        if previous == current { return Ok(()); }
        let prev_policy = self.inner.layout_notification_policy.replace(Some(LayoutNotificationPolicy {
            direction: self.direction(),
            margin_order,
        }));
        self.bump_layout_revision();
        self.inner.layout.set(current);
        let queued = if previous.horizontal_expansion != current.horizontal_expansion
            || previous.vertical_expansion != current.vertical_expansion
        { self.queue_compute_expand() } else { self.queue_resize() };
        if queued.is_ok() {
            self.inner.changed.emit(&WidgetChange::Layout(PropertyChange { previous, current }));
        }
        self.inner.layout_notification_policy.set(prev_policy);
        queued
    }

    pub fn set_alignment(&self, axis: WidgetLayoutAxis, alignment: WidgetAlignment) {
        let alignment = if axis == WidgetLayoutAxis::Horizontal && alignment == WidgetAlignment::Baseline {
            WidgetAlignment::Fill
        } else { alignment };
        let _ = self.update_layout(|p| match axis {
            WidgetLayoutAxis::Horizontal => p.horizontal = alignment,
            WidgetLayoutAxis::Vertical => p.vertical = alignment,
        });
    }

    pub fn set_margins(&self, margins: WidgetMargins) {
        let clamped = margins.clamped();
        let _ = self.update_layout(|p| p.margins = clamped);
    }

    pub fn set_size_request(&self, width: i32, height: i32) {
        let req = WidgetSizeRequest::clamped(width, height);
        let _ = self.update_layout(|p| p.size_request = req);
    }

    pub fn set_expand(&self, axis: WidgetLayoutAxis, expand: bool) -> Result<(), ToolkitError> {
        let _freeze = self.freeze_property_notify();
        let before = self.layout_properties();
        self.update_layout(|p| {
            let exp = WidgetExpansion { requested: expand, explicitly_set: true };
            match axis {
                WidgetLayoutAxis::Horizontal => p.horizontal_expansion = exp,
                WidgetLayoutAxis::Vertical => p.vertical_expansion = exp,
            }
        })?;
        if self.layout_properties() != before {
            self.notify_property(match axis {
                WidgetLayoutAxis::Horizontal => "hexpand-set",
                WidgetLayoutAxis::Vertical => "vexpand-set",
            });
        }
        Ok(())
    }

    pub fn set_expand_override(&self, axis: WidgetLayoutAxis, explicitly_set: bool) -> Result<(), ToolkitError> {
        self.update_layout(|p| match axis {
            WidgetLayoutAxis::Horizontal => p.horizontal_expansion.explicitly_set = explicitly_set,
            WidgetLayoutAxis::Vertical => p.vertical_expansion.explicitly_set = explicitly_set,
        })
    }

    pub(crate) fn preferred_minimum_and_baseline(&self) -> Result<(Requisition, i32), ToolkitError> {
        let (minimum, _, baselines) = self.preferred_requests_with_baselines(false)?;
        Ok((minimum, baselines.minimum))
    }

    fn preferred_requests_with_baselines(
        &self,
        with_natural: bool,
    ) -> Result<(Requisition, Option<Requisition>, WidgetBaselines), ToolkitError> {
        self.ensure_live()?;
        let first_axis = if self.request_mode()? == WidgetRequestMode::HeightForWidth {
            WidgetLayoutAxis::Horizontal
        } else { WidgetLayoutAxis::Vertical };
        let second_axis = other_axis(first_axis);
        let (first, first_baselines) = self.measured_request(first_axis, -1)?;
        let (second_min, min_baselines) = self.measured_request(second_axis, first.minimum)?;
        let second_nat = if with_natural { Some(self.measured_request(second_axis, first.natural)?) } else { None };
        let req = |a: i32, b: i32| match first_axis {
            WidgetLayoutAxis::Horizontal => Requisition { width: a, height: b },
            WidgetLayoutAxis::Vertical => Requisition { width: b, height: a },
        };
        let minimum = req(first.minimum, second_min.minimum);
        let natural = second_nat.map(|(s, _)| req(first.natural, s.natural));
        let baselines = if first_axis == WidgetLayoutAxis::Horizontal {
            WidgetBaselines { minimum: min_baselines.minimum, natural: second_nat.map_or(NO_WIDGET_BASELINE, |(_, b)| b.natural) }
        } else { first_baselines };
        Ok((minimum, natural, baselines))
    }

    pub fn preferred_size(&self) -> Result<(Requisition, Requisition), ToolkitError> {
        let (minimum, natural, _) = self.preferred_requests_with_baselines(true)?;
        Ok((minimum, natural.ok_or_else(err_invalid_req)?))
    }

    pub fn size_allocate(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        self.size_allocate_with_baseline(allocation, NO_WIDGET_BASELINE)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct WidgetFrameRequest {
    pub(super) resize: bool,
    pub(super) allocate: bool,
    pub(super) allocate_child: bool,
    pub(super) compute_expand: bool,
    pub(super) damage: Vec<GdkRectangle>,
    pub(super) allocation_damage: Vec<GdkRectangle>,
    pub(super) whole_damage: bool,
}

#[derive(Default)]
pub(super) struct WidgetRenderer { layers: RefCell<VecDeque<(VectorScene, ImageSnapshot)>> }

impl WidgetRenderer {
    fn render(&self, scene: VectorScene) -> Result<ImageSnapshot, ToolkitError> {
        const MAX_LAYERS: usize = 32;
        const MAX_LAYER_BYTES: usize = 256 * 1024;
        let cacheable = scene.storage_bytes() <= MAX_LAYER_BYTES && scene.dimensions().pixel_count()
                <= ((MAX_LAYER_BYTES - scene.storage_bytes()) / std::mem::size_of::<RgbaPixel>()) as u64;
        if cacheable {
            let mut layers = self.layers.borrow_mut();
            if let Some(index) = layers.iter().position(|(key, _)| *key == scene) {
                let entry = layers.remove(index).expect("matching layer");
                let image = entry.1.clone();
                layers.push_front(entry);
                return Ok(image);
            }
        }
        let surface = crate::vector_cpu::render_vector_cpu(&scene)?;
        let image = ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(surface, scene.output_profile())));
        if cacheable {
            let mut layers = self.layers.borrow_mut();
            if layers.len() == MAX_LAYERS { layers.pop_back(); }
            layers.push_front((scene, image.clone()));
        }
        Ok(image)
    }
}

#[derive(Clone, Copy)]
pub(super) struct WidgetDrawClip { bounds: [f64; 4] }

impl WidgetDrawClip {
    fn from_rect(r: PixelRect) -> Self {
        Self { bounds: [r.x() as f64, r.y() as f64, r.right() as f64, r.bottom() as f64] }
    }

    fn intersection(self, other: Self) -> Self {
        let x = self.bounds[0].max(other.bounds[0]);
        let y = self.bounds[1].max(other.bounds[1]);
        Self { bounds: [x, y, self.bounds[2].min(other.bounds[2]).max(x), self.bounds[3].min(other.bounds[3]).max(y)] }
    }

    fn translated(self, x: f64, y: f64) -> Result<Self, GeometryError> {
        let bounds = [self.bounds[0] + x, self.bounds[1] + y, self.bounds[2] + x, self.bounds[3] + y];
        if bounds.iter().any(|v| !v.is_finite() || v.abs() > MAX_PATH_COORDINATE) { return Err(OVERFLOW); }
        Ok(Self { bounds })
    }

    fn contains(self, x: f64, y: f64) -> bool {
        x >= self.bounds[0] && y >= self.bounds[1] && x < self.bounds[2] && y < self.bounds[3]
    }

    fn mapped_bounds(self, transform: VectorTransform) -> Result<PixelRect, GeometryError> {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for [x, y] in [
            [self.bounds[0], self.bounds[1]],
            [self.bounds[2], self.bounds[1]],
            [self.bounds[0], self.bounds[3]],
            [self.bounds[2], self.bounds[3]],
        ] {
            let pt = transform.apply(PathPoint::new(x, y).map_err(|_| OVERFLOW)?).map_err(|_| OVERFLOW)?;
            min[0] = min[0].min(pt.x());
            min[1] = min[1].min(pt.y());
            max[0] = max[0].max(pt.x());
            max[1] = max[1].max(pt.y());
        }
        let (x, y) = (min[0].floor() as i64, min[1].floor() as i64);
        let empty = self.bounds[0] == self.bounds[2] || self.bounds[1] == self.bounds[3];
        let extent = |hi: f64, lo: i64| -> Result<u32, GeometryError> {
            if empty { Ok(0) } else { u32::try_from(hi.ceil() as i64 - lo).map_err(|_| OVERFLOW) }
        };
        PixelRect::new(x, y, extent(max[0], x)?, extent(max[1], y)?)
    }
}

#[derive(Clone)]
pub struct WidgetDrawContext {
    pub(super) target: Rc<RefCell<CpuSurface>>,
    pub(super) origin: [i64; 2],
    pub(super) device_offset: [i64; 2],
    pub(super) device_clip: Option<PixelRect>,
    pub(super) native_damage: Option<Rc<GdkWindowRegion>>,
    pub(super) basis: Option<VectorTransform>,
    pub(super) sample_clip: Option<WidgetDrawClip>,
    pub(super) output_profile: RgbProfile,
    pub(super) draw_all_windows: bool,
    pub(super) scale: ScaleFactor,
    pub(super) renderer: WidgetRendererOwner,
    pub(super) native_frame: Option<WeakGdkDrawingContext>,
    pub(super) direct_window: Option<WeakGdkWindow>,
    pub(super) direct_surface: bool,
    pub(super) gpu_list: Option<Rc<RefCell<GpuDrawList>>>,
    pub clip: PixelRect,
    pub opacity: f64,
}

impl WidgetDrawContext {
    pub fn new(target: Rc<RefCell<CpuSurface>>, clip: PixelRect) -> Self {
        Self {
            target,
            origin: [0; 2],
            device_offset: [0; 2],
            device_clip: None,
            native_damage: None,
            basis: None,
            sample_clip: None,
            output_profile: RgbProfile::Srgb,
            draw_all_windows: false,
            scale: ScaleFactor::default(),
            renderer: Rc::default(),
            native_frame: None,
            direct_window: None,
            direct_surface: false,
            gpu_list: None,
            clip,
            opacity: 1.0,
        }
    }

    pub fn with_direct_surface(mut self, direct: bool) -> Self { self.direct_surface = direct; self }
    pub(crate) fn records_gpu_commands(&self) -> bool { self.gpu_list.is_some() }
    pub fn with_gpu_list(mut self, list: Rc<RefCell<GpuDrawList>>) -> Self { self.gpu_list = Some(list); self }
    pub(crate) fn with_widget_renderer(mut self, widget: &WidgetState) -> Self { self.renderer = widget.inner.frame.renderer.clone(); self }
    pub fn device_scale(&self) -> ScaleFactor { self.scale }
    /// Logical containment only proves device coverage on aligned pixel edges.
    pub(crate) fn can_skip_background(&self) -> bool {
        self.scale.denominator() == 1 && self.basis.is_none()
            && self.sample_clip.is_none() && self.opacity == 1.0
    }
    pub fn output_profile(&self) -> RgbProfile { self.output_profile }

    pub(crate) fn text_ink_width(&self, previous: Option<u32>, background: RgbaPixel) -> u32 {
        let mut list = self.gpu_list.as_ref().unwrap().borrow_mut();
        let scrolling = !list.scrolls.is_empty();
        let full = PixelRect::new(0, 0, list.width, list.height).unwrap();
        let mut right = if scrolling || list.clip != full { previous.unwrap_or(list.width) } else { 1 };
        for (index, op) in list.ops.iter().enumerate() {
            let rect = match *op {
                GpuDrawOp::FillRect { rect, color } => {
                    if color == background || (index == 0 && !scrolling && rect == full) { continue; }
                    rect
                }
                GpuDrawOp::GlyphQuad { rect, .. }
                | GpuDrawOp::RoundedBox { rect, .. }
                | GpuDrawOp::RoundedVerticalGradient { rect, .. }
                | GpuDrawOp::ImageQuad { rect, .. }
                | GpuDrawOp::DmabufQuad { rect, .. } => rect,
            };
            right = right.max(rect.right().clamp(0, i64::from(list.width)) as u32);
        }
        if scrolling { list.clip = PixelRect::new(0, 0, right, list.height).unwrap(); }
        right
    }

    pub(crate) fn scroll_viewport(&self, bounds: PixelRect, dy: i32) -> bool {
        let Some(frame) = self.native_frame.as_ref().and_then(|w| w.upgrade()) else { return false };
        let Some(list) = &self.gpu_list else { return false };
        let mut list = list.borrow_mut();
        let Ok(full) = PixelRect::new(0, 0, list.width, list.height) else { return false };
        if !frame.can_scroll() || list.clip != full
            || self.device_rectangle(bounds) != Ok(full) || self.clip.intersection(bounds) != Some(bounds)
            || dy == 0 || dy.unsigned_abs() >= full.height()
            || !list.ops.iter().all(|op| matches!(op, GpuDrawOp::FillRect { rect, .. } if *rect == full))
        { return false; }
        list.ops.clear();
        list.scrolls.push((full, dy));
        true
    }

    pub(crate) fn from_device_transform(
        target: Rc<RefCell<CpuSurface>>,
        device_clip: PixelRect,
        transform: VectorTransform,
        scale: ScaleFactor,
        profile: RgbProfile,
        frame: Option<WeakGdkDrawingContext>,
    ) -> Result<Self, ToolkitError> {
        let logical = transform.inverse()?.pixel_bounds(device_clip)?;
        Ok(Self {
            device_clip: Some(device_clip),
            basis: Some(transform),
            scale,
            output_profile: profile,
            native_frame: frame,
            draw_all_windows: true,..Self::new(target, logical)
        })
    }

    fn basis(&self) -> VectorTransform { self.basis.unwrap_or_else(|| VectorTransform::from_scale(self.scale)) }

    fn device_transform(&self) -> Result<VectorTransform, ToolkitError> {
        VectorTransform::translation(-(self.origin[0] as f64), -(self.origin[1] as f64))?.then(self.basis())?
            .then(VectorTransform::translation(-(self.device_offset[0] as f64), -(self.device_offset[1] as f64))?)
    }

    fn effective_clip(&self) -> WidgetDrawClip {
        let public = WidgetDrawClip::from_rect(self.clip);
        self.sample_clip.map_or(public, |c| public.intersection(c))
    }

    fn is_aligned_unit_opacity(&self) -> Result<bool, WidgetError> {
        let axis_aligned = self.basis.is_none_or(|b| {
            let [xx, xy, yx, yy, _, _] = b.coefficients();
            let s = self.scale_f64();
            xy == 0.0 && yx == 0.0 && (xx - s).abs() < 1e-6 && (yy - s).abs() < 1e-6
        });
        Ok(axis_aligned
            && self.checked_opacity()? == 1.0 && self.effective_clip().bounds.iter().all(|e| e.fract() == 0.0))
    }

    fn scale_f64(&self) -> f64 {
        f64::from(self.scale.numerator()) / f64::from(self.scale.denominator())
    }

    pub(super) fn check_current(&self) -> Result<(), WidgetError> {
        if self.native_frame.as_ref().is_some_and(|f| {
            f.upgrade().is_none_or(|f| !f.is_valid() || f.get_window().get_scale_factor() != self.scale)
        }) {  return Err(err_unavail());
        }
        Ok(())
    }

    fn checked_opacity(&self) -> Result<f64, WidgetError> {
        self.check_current()?;
        if !self.opacity.is_finite() { return Err(err_unavail()); }
        Ok(self.opacity.clamp(0.0, 1.0))
    }

    pub fn with_scale(mut self, scale: ScaleFactor) -> Result<Self, WidgetError> {
        self.check_current()?;
        if self.native_frame.as_ref().and_then(|f| f.upgrade()).is_some_and(|f| f.get_window().get_scale_factor() != scale) {
            return Err(err_unavail());
        }
        if let (Some(basis), true) = (self.basis, scale != self.scale) {
            let old = f64::from(self.scale.numerator()) / f64::from(self.scale.denominator());
            let new = f64::from(scale.numerator()) / f64::from(scale.denominator());
            let ratio = new / old;
            self.basis = Some(VectorTransform::scaling(ratio, ratio).and_then(|s| basis.then(s)).map_err(|_| err_unavail())?);
        }
        self.scale = scale;
        Ok(self)
    }

    pub fn target_window(&self) -> Result<Option<GdkWindow>, WidgetError> {
        self.check_current()?;
        if self.draw_all_windows { return Ok(None); }
        Ok(self.native_frame.as_ref().and_then(|f| f.upgrade())
            .map(|f| f.get_window()).or_else(|| self.direct_window.as_ref().and_then(|w| w.upgrade())))
    }

    pub(crate) fn translated(&self, x: i64, y: i64) -> Result<Self, GeometryError> {
        let (ix, iy) = (x.checked_neg().ok_or(OVERFLOW)?, y.checked_neg().ok_or(OVERFLOW)?);
        Ok(Self {
            origin: [self.origin[0].checked_sub(x).ok_or(OVERFLOW)?, self.origin[1].checked_sub(y).ok_or(OVERFLOW)?],
            clip: self.clip.translated(ix, iy)?,
            sample_clip: self.sample_clip.map(|c| c.translated(ix as f64, iy as f64)).transpose()?,..self.clone()
        })
    }

    pub(crate) fn translated_native(&self, x: i64, y: i64, native_scale: ScaleFactor) -> Result<Self, GeometryError> {
        let clip = self.device_clip_rectangle(self.clip)?;
        let mut translated = self.clone();
        let (dx, dy) = (native_scale.physical_to_logical(x), native_scale.physical_to_logical(y));
        let sample_clip = self.effective_clip().translated(-dx, -dy)?;
        if self.basis.is_none() && self.scale == native_scale {
            translated.device_offset = [
                self.device_offset[0].checked_sub(x).ok_or(OVERFLOW)?,
                self.device_offset[1].checked_sub(y).ok_or(OVERFLOW)?,
            ];
        } else {
            translated.basis = Some(VectorTransform::translation(dx, dy).and_then(|t| t.then(self.basis())).map_err(|_| OVERFLOW)?);
        }
        translated.device_clip = Some(clip);
        translated.sample_clip = Some(sample_clip);
        translated.clip = sample_clip.mapped_bounds(VectorTransform::IDENTITY)?;
        Ok(translated)
    }

    fn device_rectangle(&self, rectangle: PixelRect) -> Result<PixelRect, GeometryError> {
        if self.basis.is_some() { return self.device_transform().and_then(|t| t.pixel_bounds(rectangle)).map_err(|_| OVERFLOW); }
        let local = rectangle.translated(
            self.origin[0].checked_neg().ok_or(OVERFLOW)?,
            self.origin[1].checked_neg().ok_or(OVERFLOW)?,
        )?;
        self.scale.snap_rect(local).map_err(|_| OVERFLOW)?.translated(
                self.device_offset[0].checked_neg().ok_or(OVERFLOW)?,
                self.device_offset[1].checked_neg().ok_or(OVERFLOW)?,
            )
    }

    fn device_clip_rectangle(&self, rectangle: PixelRect) -> Result<PixelRect, GeometryError> {
        let clip = self.effective_clip().intersection(WidgetDrawClip::from_rect(rectangle));
        let physical = clip.mapped_bounds(self.device_transform().map_err(|_| OVERFLOW)?)?;
        match self.device_clip {
            Some(c) => Ok(physical.intersection(c).unwrap_or(PixelRect::new(0, 0, 0, 0)?)),
            None => Ok(physical),
        }
    }

    fn logical_surface_bounds(&self, dimensions: PixelDimensions) -> Result<PixelRect, GeometryError> {
        if self.basis.is_some() {
            return self.device_transform().and_then(|t| t.inverse()).and_then(|inv| inv.pixel_bounds(dimensions.bounds()))
                .map_err(|_| OVERFLOW);
        }
        let bounds = dimensions.bounds().translated(self.device_offset[0], self.device_offset[1])?;
        self.scale.inverse().damage_rect(bounds).map_err(|_| OVERFLOW)?.translated(self.origin[0], self.origin[1])
    }

    fn has_fractional_clip(&self) -> bool {
        self.sample_clip.is_some() && (self.scale.denominator() != 1 || self.effective_clip().bounds.iter().any(|e| e.fract() != 0.0))
    }

    fn push_shared_image(&self, list: &RefCell<GpuDrawList>, pixels: &Arc<ImagePixels>, image: PixelRect, area: PixelRect, opacity: f64) -> bool {
        let d = pixels.dimensions();
        if opacity != 1.0 || pixels.profile() != self.output_profile || (d.width(), d.height()) != (image.width(), image.height()) {
            return false;
        }
        push_image_quad(list, area, QuadPixels::Shared {
            image: pixels.clone(), x: (area.x() - image.x()) as u32, y: (area.y() - image.y()) as u32,
        });
        true
    }

    fn push_rendered_image_quad(&self, list: &RefCell<GpuDrawList>, image: &ImageSnapshot, physical_image: PixelRect, area: PixelRect, opacity: f64) -> Result<(), ToolkitError> {
        let mut local = CpuSurface::new(PixelDimensions::new(area.width(), area.height())?, RgbaPixel::TRANSPARENT)?;
        let shifted = physical_image.translated(-area.x(), -area.y())?;
        image.paint_region(&mut local, shifted, PixelRect::new(0, 0, area.width(), area.height())?, self.output_profile, opacity)?;
        push_image_quad(list, area, QuadPixels::Owned(local.into_pixels()));
        Ok(())
    }

    pub(crate) fn paint_image(&self, image: &ImageSnapshot, bounds: PixelRect) -> Result<ImageGeometry, ToolkitError> {
        let opacity = self.checked_opacity()?;
        let dimensions = self.target.borrow().dimensions();
        let mut geometry = image.geometry(bounds, self.clip)?;
        let logical_bounds = self.logical_surface_bounds(dimensions)?;
        geometry.painted = geometry.painted.and_then(|r| r.intersection(logical_bounds));
        let (Some(logical_image), Some(logical_clip), Some(pixels)) =
            (geometry.image, geometry.painted, image.storage.pixels())
        else { return Ok(geometry); };
        if self.basis.is_some() || self.has_fractional_clip() {
            if self.paint_scaled_pixels(pixels, logical_image, logical_clip)?.0 == 0 { geometry.painted = None; }
            return Ok(geometry);
        }
        let (physical_image, physical_clip) = (self.device_rectangle(logical_image)?, self.device_clip_rectangle(logical_clip)?);
        if physical_image.is_empty() || physical_clip.is_empty() {
            geometry.painted = None;
            return Ok(geometry);
        }
        if let Some(gpu_list) = &self.gpu_list {
            if let Some(area) = physical_image.intersection(physical_clip).and_then(|a| a.intersection(dimensions.bounds())) {
                if !self.push_shared_image(gpu_list, pixels, physical_image, area, opacity) {
                    self.push_rendered_image_quad(gpu_list, image, physical_image, area, opacity)?;
                }
            }
            return Ok(geometry);
        }
        // A single native draw can cover disjoint dirty rectangles. For images
        // already at device size, blend only those pieces without resampling.
        let mut target = self.target.borrow_mut();
        if let Some(region) = &self.native_damage
            && (physical_image.width(), physical_image.height()) == (pixels.dimensions().width(), pixels.dimensions().height())
        {
            for clip in region.rectangles().iter().filter_map(|r| r.intersection(physical_clip)) {
                image.paint_region(&mut target, physical_image, clip, self.output_profile, opacity)?;
            }
        } else {
            image.paint_region(&mut target, physical_image, physical_clip, self.output_profile, opacity)?;
        }
        Ok(geometry)
    }

    pub(crate) fn direct_physical_target(&self, logical_bounds: PixelRect) -> Result<Option<(ScaleFactor, PixelRect)>, ToolkitError> {
        if self.basis.is_some() || self.has_fractional_clip() || self.checked_opacity()? != 1.0 { return Ok(None); }
        let physical = self.device_rectangle(logical_bounds)?;
        Ok((!physical.is_empty()).then_some((self.scale, physical)))
    }

    /// Masks encode channel weights directly in sRGB. Match the shared GPU
    /// quad on software surfaces without filtering or converting through linear light.
    pub(crate) fn paint_physical_mask(&self, image: &ImageSnapshot, bounds: PixelRect) -> Result<(), ToolkitError> {
        if self.gpu_list.is_none() && self.output_profile == RgbProfile::Srgb
            && let Some(src) = image.storage.pixels()
            && let Some((_, dst)) = self.direct_physical_target(bounds)?
            && (dst.width(), dst.height()) == (src.dimensions().width(), src.dimensions().height())
        {
            if let Some(hit) = dst.intersection(self.device_clip_rectangle(self.clip)?) {
                let part = hit.translated(-dst.x(), -dst.y())?;
                self.target.borrow_mut().blit(src.surface(), part, hit.x(), hit.y()).map_err(err_drawing)?;
            }
            return Ok(());
        }
        self.paint_physical_image(image, bounds)
    }

    pub(crate) fn paint_physical_image(&self, image: &ImageSnapshot, logical_bounds: PixelRect) -> Result<(), ToolkitError> {
        let Some(logical_clip) = logical_bounds.intersection(self.clip).and_then(|r| {
            let dims = self.target.borrow().dimensions();
            self.logical_surface_bounds(dims).ok().and_then(|b| r.intersection(b))
        }) else {  return Ok(());
        };
        let (physical_image, physical_clip) = (self.device_rectangle(logical_bounds)?, self.device_clip_rectangle(logical_clip)?);
        if physical_image.is_empty() || physical_clip.is_empty() { return Ok(()); }
        if let Some(gpu_list) = &self.gpu_list {
            if let Some(area) = physical_image.intersection(physical_clip) {
                if image.storage.pixels().is_some_and(|p| self.push_shared_image(gpu_list, p, physical_image, area, 1.0)) {
                    return Ok(());
                }
                self.push_rendered_image_quad(gpu_list, image, physical_image, area, 1.0)?;
            }
            return Ok(());
        }
        image.paint_region(&mut self.target.borrow_mut(), physical_image, physical_clip, self.output_profile, 1.0)?;
        Ok(())
    }

    /// Presents a Linux [`DmabufFrame`] into `dst` (zero-copy `DmabufQuad` on GPU),
    /// applying any `frame.corner_radii()` in logical pixels.
    pub fn paint_dmabuf(&self, frame: &DmabufFrame, dst: PixelRect, linear_filter: bool) -> Result<(), ToolkitError> {
        self.paint_dmabuf_rounded(frame, dst, frame.corner_radii(), linear_filter)
    }

    /// Presents a Linux [`DmabufFrame`] into `dst` clipped to anti-aliased rounded
    /// corners `[top_left, top_right, bottom_right, bottom_left]` in logical pixels.
    pub fn paint_dmabuf_rounded(
        &self,
        frame: &DmabufFrame,
        dst: PixelRect,
        radii: [f32; 4],
        linear_filter: bool,
    ) -> Result<(), ToolkitError> {
        let opacity = self.checked_opacity()?;
        if dst.is_empty() || opacity <= 0.0 { return Ok(()); }
        let (dims, lbounds) = { let d = self.target.borrow().dimensions(); (d, self.logical_surface_bounds(d)?) };
        let Some(lclip) = dst.intersection(self.clip).and_then(|r| r.intersection(lbounds)) else { return Ok(()) };
        let reject_zero_copy = |msg: &'static str| {
            let err = ToolkitError::new(ErrorDomain::Render, ErrorKind::Unsupported, msg);
            frame.record_import_result(Err(err.clone()));
            Err(err)
        };
        if self.basis.is_some() || self.has_fractional_clip() {
            if frame.requires_zero_copy() {
                return reject_zero_copy("dmabuf: zero-copy GPU presentation unavailable under transformed or fractional clip");
            }
            let (cw, ch, raw) = read_dmabuf_rgba_cropped(frame).inspect_err(|err| frame.record_import_result(Err(err.clone())))?;
            let surf = CpuSurface::from_pixels(PixelDimensions::new(cw, ch)?, raw)?;
            self.paint_scaled_pixels(&ImagePixels::new(surf, self.output_profile), dst, lclip)?;
            return Ok(());
        }
        let pdst = self.device_rectangle(dst)?;
        let Some(area) = pdst.intersection(self.device_clip_rectangle(lclip)?).and_then(|r| r.intersection(dims.bounds())) else { return Ok(()) };
        let scale = f32::from(self.scale.numerator() as u16) / f32::from(self.scale.denominator() as u16);
        let phys_radii = clamp_corner_radii(radii.map(|r| r * scale), pdst.width(), pdst.height());
        if let Some(gpu_list) = &self.gpu_list {
            if opacity == 1.0 {
                gpu_list.borrow_mut().push(GpuDrawOp::DmabufQuad {
                    rect: pdst,
                    clip: area,
                    radii: phys_radii,
                    frame: frame.clone(),
                    linear_filter,
                });
                return Ok(());
            }
            if frame.requires_zero_copy() { return reject_zero_copy("dmabuf: zero-copy GPU presentation requires opacity == 1.0"); }
            let mut local = CpuSurface::new(PixelDimensions::new(area.width(), area.height())?, RgbaPixel::TRANSPARENT)?;
            rasterize_dmabuf_cpu(
                frame,
                pdst.translated(-area.x(), -area.y())?,
                PixelRect::new(0, 0, area.width(), area.height())?,
                phys_radii,
                linear_filter,
                opacity,
                &mut local,
            ).inspect_err(|err| frame.record_import_result(Err(err.clone())))?;
            push_image_quad(gpu_list, area, QuadPixels::Owned(local.into_pixels()));
            return Ok(());
        }
        if frame.requires_zero_copy() { return reject_zero_copy("dmabuf: zero-copy GPU rendering unavailable on CPU draw context"); }
        rasterize_dmabuf_cpu(frame, pdst, area, phys_radii, linear_filter, opacity, &mut self.target.borrow_mut())
            .inspect_err(|err| frame.record_import_result(Err(err.clone())))
    }

    pub(crate) fn paint_scaled_pixels(&self, pixels: &ImagePixels, bounds: PixelRect, clip: PixelRect) -> Result<(usize, usize), ToolkitError> {
        if bounds.is_empty() { return Ok((0, 0)); }
        let d = pixels.dimensions();
        self.paint_affine_pixels(clip, |x, y| {
            pixels.sample_linear(
                (x - bounds.x() as f64) * f64::from(d.width()) / bounds.width() as f64,
                (y - bounds.y() as f64) * f64::from(d.height()) / bounds.height() as f64,
                self.output_profile,
            )
        })
    }

    fn paint_affine_pixels(
        &self,
        logical_bounds: PixelRect,
        sample: impl Fn(f64, f64) -> Result<ImageLinearSample, ToolkitError>,
    ) -> Result<(usize, usize), ToolkitError> {
        let opacity = self.checked_opacity()?;
        let profile = self.output_profile;
        let target = self.target.borrow();
        let Some(bounds) = self.device_rectangle(logical_bounds)?
            .intersection(self.device_clip_rectangle(self.clip)?).and_then(|b| b.intersection(target.dimensions().bounds()))
        else { return Ok((0, 0)); };
        let inverse = self.device_transform().and_then(|t| t.inverse()).map_err(|_| OVERFLOW)?;
        let clip = self.effective_clip();
        let source_clip = WidgetDrawClip::from_rect(logical_bounds);
        let offsets = VectorCoverage::FourSamples.offsets();
        let weight = opacity / offsets.len() as f64;
        let mut writes = Vec::new();
        let mut local = if self.gpu_list.is_some() {
            Some(CpuSurface::new(PixelDimensions::new(bounds.width(), bounds.height())?, RgbaPixel::TRANSPARENT)?)
        } else { None };
        let (mut any_gpu_pixel, mut visited, mut gamut_clipped) = (false, 0usize, 0usize);
        for y in bounds.y()..bounds.bottom() {
            for x in bounds.x()..bounds.right() {
                let (mut premul, mut alpha, mut admitted) = ([0.0; 3], 0.0, false);
                for &[dx, dy] in offsets {
                    let pt = inverse.apply(PathPoint::new(x as f64 + dx, y as f64 + dy).map_err(|_| OVERFLOW)?).map_err(|_| OVERFLOW)?;
                    if !clip.contains(pt.x(), pt.y()) || !source_clip.contains(pt.x(), pt.y()) { continue; }
                    admitted = true;
                    let value = sample(pt.x(), pt.y())?;
                    alpha += value.alpha;
                    for (sum, v) in premul.iter_mut().zip(value.premultiplied) { *sum += v; }
                }
                if !admitted { continue; }
                visited += 1;
                alpha = (alpha * weight).clamp(0.0, 1.0);
                if alpha == 0.0 { continue; }
                if let Some(local_surf) = local.as_mut() {
                    let linear = std::array::from_fn(|c| (premul[c] * weight) / alpha);
                    let res = ProfiledColor::encode_output(linear, alpha, profile);
                    local_surf.set_pixel((x - bounds.x()) as u32, (y - bounds.y()) as u32, res.color.to_pixel())?;
                    any_gpu_pixel = true;
                    gamut_clipped += usize::from(res.gamut_clipped);
                    continue;
                }
                let dst = target.pixel(x as u32, y as u32).ok_or_else(|| {
                    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds")
                })?;
                let rem = (f64::from(dst.alpha) / f64::from(u8::MAX)) * (1.0 - alpha);
                let out_a = alpha + rem;
                let base = ProfiledColor::linear_pixel(dst);
                let linear = std::array::from_fn(|c| (premul[c] * weight + base[c] * rem) / out_a);
                let res = ProfiledColor::encode_output(linear, out_a, profile);
                writes.push((x as u32, y as u32, res.color.to_pixel()));
                gamut_clipped += usize::from(res.gamut_clipped);
            }
        }
        drop(target);
        if let (Some(gpu_list), Some(local_surf)) = (&self.gpu_list, local) {
            if any_gpu_pixel { push_image_quad(gpu_list, bounds, QuadPixels::Owned(local_surf.into_pixels())); }
            return Ok((visited, gamut_clipped));
        }
        let mut target = self.target.borrow_mut();
        for (x, y, px) in writes { target.set_pixel(x, y, px)?; }
        Ok((visited, gamut_clipped))
    }

    pub(crate) fn paint_text_masks(&self, background: &[VectorClippedFill], text: &[VectorClippedFill]) -> Result<bool, ToolkitError> {
        if text.is_empty() || self.checked_opacity()? != 1.0 { return Ok(false); }
        let transform = self.device_transform()?;
        let Some(clip) = self.device_clip_rectangle(self.clip)?.intersection(self.target.borrow().dimensions().bounds()) else {
            return Ok(true);
        };
        let [x0, y0, x1, y1] = self.effective_clip().bounds;
        let [sx, kx, ky, sy, dx, dy] = transform.coefficients();
        if kx != 0.0 || ky != 0.0 || sx < 0.0 || sy < 0.0 { return Ok(false); }
        let physical = VectorClipRect::new(sx * x0 + dx, sy * y0 + dy, sx * x1 + dx, sy * y1 + dy)?;
        struct Job {
            mask: Arc<crate::text_renderer::Mask>,
            area: PixelRect,
            visible: PixelRect,
            clip: [f64; 4],
            color: RgbaPixel,
        }
        let paths: Vec<Arc<crate::vector_path::FlattenedPath>> =
            text.iter().map(|item| item.fill.path.clone()).collect();
        let masks = crate::text_renderer::prewarm_glyph_masks(&paths, [sx, sy, dx, dy]);
        let mut jobs = Vec::with_capacity(text.len());
        for (item, rendered) in text.iter().zip(masks) {
            let Some((area, mask)) = rendered else { return Ok(false); };
            let Some(visible) = area.intersection(clip) else { continue; };
            let item_clip = match item.clip { Some(own) => transform.apply_clip(own)?.intersection(physical), None => physical }
            .bounds();
            let color = item.fill.color.convert(self.output_profile).color.to_pixel();
            jobs.push(Job { mask, area, visible, clip: item_clip, color });
        }
        if !background.is_empty() { self.paint_vector_fills(background)?; }
        let mut target = self.gpu_list.is_none().then(|| self.target.borrow_mut());
        let overlap = |pos: f64, lo: f64, hi: f64| ((pos + 1.0).min(hi) - pos.max(lo)).max(0.0);
        for job in jobs {
            let (area, visible, color) = (job.area, job.visible, job.color);
            if visible.is_empty() || color.alpha == 0 { continue; }
            let [left, top, right, bottom] = job.clip;
            if let Some(gpu_list) = &self.gpu_list {
                let (cx0, cy0, cx1, cy1) = (left.floor() as i64, top.floor() as i64, right.ceil() as i64, bottom.ceil() as i64);
                if cx1 > cx0 && cy1 > cy0
                    && let Some(glyph_clip) = PixelRect::new(cx0, cy0, (cx1 - cx0) as u32, (cy1 - cy0) as u32)
                        .ok().and_then(|c| clip.intersection(c))
                    && area.intersection(glyph_clip).is_some()
                {
                    gpu_list.borrow_mut().push(GpuDrawOp::GlyphQuad {
                        key: job.mask.id,
                        rect: area,
                        clip: glyph_clip,
                        color,
                        mask_w: area.width(),
                        mask_h: area.height(),
                        coverage: job.mask.coverage.clone(),
                    });
                }
                continue;
            }
            let target = target.as_mut().expect("CPU target active");
            let whole = left <= visible.x() as f64 && top <= visible.y() as f64
                && right >= visible.right() as f64 && bottom >= visible.bottom() as f64;
            let stride = area.width() as usize;
            for y in visible.y()..visible.bottom() {
                let row = (y - area.y()) as usize * stride;
                let first = (visible.x() - area.x()) as usize;
                let width = visible.width() as usize;
                let coverage = &job.mask.coverage[row + first..row + first + width];
                let Some(pixels) = target.row_mut(visible.x() as u32, y as u32, width) else { continue; };
                for (offset, (dst, &ink)) in pixels.iter_mut().zip(coverage).enumerate() {
                    if ink == 0 { continue; }
                    let mut alpha = u32::from(ink) * u32::from(color.alpha);
                    if !whole {
                        let part = overlap((visible.x() + offset as i64) as f64, left, right) * overlap(y as f64, top, bottom);
                        alpha = (f64::from(alpha) * part).round() as u32;
                    }
                    let alpha = alpha + 128;
                    let alpha = (alpha + (alpha >> 8)) >> 8;
                    if alpha != 0 {
                        let mut pixel = color;
                        pixel.alpha = alpha as u8;
                        *dst = pixel.source_over(*dst);
                    }
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn paint_vector_fills(&self, fills: &[VectorClippedFill]) -> Result<(), ToolkitError> {
        self.paint_vector_fills_with_compositing(fills, VectorCompositing::QuantizedLayers)
    }

    pub(crate) fn paint_vector_fills_with_compositing(&self, fills: &[VectorClippedFill], compositing: VectorCompositing) -> Result<(), ToolkitError> {
        let paints: Vec<_> = fills.iter()
            .filter(|f| f.fill.color.alpha() != 0.0).map(|f| VectorClippedPaintFill { fill: f.fill.clone().into(), clip: f.clip })
            .collect();
        self.paint_vector_paints_with_compositing(&paints, compositing)
    }

    pub(crate) fn paint_vector_paints(&self, fills: &[VectorClippedPaintFill]) -> Result<(), ToolkitError> {
        self.paint_vector_paints_with_compositing(fills, VectorCompositing::QuantizedLayers)
    }

    pub(crate) fn paint_vector_paints_with_compositing(&self, fills: &[VectorClippedPaintFill], compositing: VectorCompositing) -> Result<(), ToolkitError> {
        let opacity = self.checked_opacity()?;
        if fills.is_empty() || opacity <= 0.0 { return Ok(()); }
        let is_glyph = |p: &VectorClippedPaintFill| p.fill.path.glyph_origin.is_some() && matches!(p.fill.paint, VectorPaint::Solid(_));
        if opacity == 1.0 && fills.iter().any(is_glyph) {
            for run in fills.chunk_by(|a, b| is_glyph(a) == is_glyph(b)) {
                if is_glyph(&run[0]) {
                    let glyphs: Vec<_> = run.iter().map(|item| {
                            let VectorPaint::Solid(color) = item.fill.paint else { unreachable!() };
                            VectorClippedFill {
                                fill: VectorFill { color, path: item.fill.path.clone(), rule: item.fill.rule },
                                clip: item.clip,
                            }
                        }).collect();
                    if self.paint_text_masks(&[], &glyphs)? { continue; }
                }
                self.paint_scene(run, compositing)?;
            }
            return Ok(());
        }
        self.paint_scene(fills, compositing)
    }

    fn paint_scene(&self, fills: &[VectorClippedPaintFill], compositing: VectorCompositing) -> Result<(), ToolkitError> {
        // A single fitted bitmap can go straight to the shared image path.
        if let [item] = fills && let VectorPaint::Image(image) = &item.fill.paint
            && item.fill.path.contours().len() == 1
            && let Some((x, y, right, bottom)) = item.fill.path.contour_points(0).and_then(aligned_contour_bounds)
            && image.is_pixel_copy_at(x, y)
            && right - x == f64::from(image.crop().width()) && bottom - y == f64::from(image.crop().height())
            && item.clip.is_none_or(|clip| {
                let [l, t, r, b] = clip.bounds();
                l <= x && t <= y && r >= right && b >= bottom
            })
        {
            let rect = PixelRect::new(x as i64, y as i64, image.crop().width(), image.crop().height())?;
            self.paint_image(&ImageSnapshot::from_pixels(image.pixels().clone()), rect)?;
            return Ok(());
        }
        let dimensions = self.target.borrow().dimensions();
        let Some(clip) = self.clip.intersection(self.logical_surface_bounds(dimensions)?) else { return Ok(()); };
        if self.is_aligned_unit_opacity()? && let Some(rects) = extract_aligned_solid_rects(fills, compositing)
        {
            for (rect, pixel) in rects {
                if !rect.is_empty() && pixel.alpha != 0 { let _ = self.fill(rect, pixel)?; }
            }
            return Ok(());
        }
        let mut fill_bounds: Option<[f64; 4]> = None;
        for f in fills {
            let Some(pb) = f.fill.path.bounds() else { continue; };
            let (mut x0, mut y0) = (pb.minimum().x(), pb.minimum().y());
            let (mut x1, mut y1) = (pb.maximum().x(), pb.maximum().y());
            if let Some(c) = f.clip {
                let [cx0, cy0, cx1, cy1] = c.bounds();
                x0 = x0.max(cx0);
                y0 = y0.max(cy0);
                x1 = x1.min(cx1);
                y1 = y1.min(cy1);
            }
            if x1 <= x0 || y1 <= y0 { continue; }
            fill_bounds = Some(match fill_bounds {
                Some([u0, v0, u1, v1]) => [u0.min(x0), v0.min(y0), u1.max(x1), v1.max(y1)],
                None => [x0, y0, x1, y1],
            });
        }
        let Some([fx0, fy0, fx1, fy1]) = fill_bounds else { return Ok(()); };
        let (cx0, cy0, cx1, cy1) = (clip.x() as f64, clip.y() as f64, clip.right() as f64, clip.bottom() as f64);
        let lx0 = fx0.floor().clamp(cx0, cx1) as i64;
        let ly0 = fy0.floor().clamp(cy0, cy1) as i64;
        let lx1 = fx1.ceil().clamp(cx0, cx1) as i64;
        let ly1 = fy1.ceil().clamp(cy0, cy1) as i64;
        if lx1 <= lx0 || ly1 <= ly0 { return Ok(()); }
        let clip = PixelRect::new(lx0, ly0, (lx1 - lx0) as u32, (ly1 - ly0) as u32)?;
        let Some(physical_clip) = self.device_clip_rectangle(clip)?.intersection(dimensions.bounds()).filter(|c| !c.is_empty())
        else { return Ok(()); };
        let local_dims = PixelDimensions::new(physical_clip.width(), physical_clip.height())?;
        let transform = self.device_transform().and_then(|t| {
            t.then(VectorTransform::translation(-(physical_clip.x() as f64), -(physical_clip.y() as f64))?)
        })?;
        let [b0, b1, b2, b3] = self.effective_clip().intersection(WidgetDrawClip::from_rect(clip)).bounds;
        let paint_clip = VectorClipRect::new(b0, b1, b2, b3)?;
        let local = fills.iter()
            .map(|f| f.clone().with_clip(paint_clip).transformed_affine(transform)).collect::<Result<Vec<_>, _>>()?;
        let scene = VectorScene::prepare_transformed_paints(
            local_dims,
            RgbaPixel::TRANSPARENT,
            self.output_profile,
            VectorCoverage::FourSamples,
            &local,
        )?.with_compositing(compositing);
        let image = self.renderer.render(scene)?;
        let opacity = self.checked_opacity()?;
        if let Some(gpu_list) = &self.gpu_list {
            return self.push_rendered_image_quad(gpu_list, &image, physical_clip, physical_clip, opacity);
        }
        image.paint_region(&mut self.target.borrow_mut(), physical_clip, physical_clip, self.output_profile, opacity)?;
        Ok(())
    }

    pub(crate) fn paint_opaque_background(&self, bounds: PixelRect, style: &CssComputedStyle) -> Result<bool, WidgetError> {
        if style.background_image.is_some() || style.background_clip != CssBackgroundBox::Border
            || style.background.alpha() != 1.0 || !self.is_aligned_unit_opacity()?
        { return Ok(false); }
        let (Ok(rect), Ok(clip)) = (self.device_rectangle(bounds), self.device_clip_rectangle(self.clip)) else { return Ok(false); };
        if let Some(area) = rect.intersection(clip) {
            let pixel = style.background.convert(self.output_profile).color.to_pixel();
            if let Some(gpu_list) = &self.gpu_list {
                gpu_list.borrow_mut().push(GpuDrawOp::FillRect { rect: area, color: pixel });
            } else { self.target.borrow_mut().fill_rect(area, pixel); }
        }
        Ok(true)
    }

    fn emit_rounded_box(&self, rect: PixelRect, visible: PixelRect, radii: [f64; 4], fill: RgbaPixel, bw: f64, border: RgbaPixel) {
        if let Some(gpu_list) = &self.gpu_list {
            if bw <= 0.0 && radii.iter().all(|&r| r <= 0.0) {
                gpu_list.borrow_mut().push(GpuDrawOp::FillRect { rect: visible, color: fill });
            } else {
                gpu_list.borrow_mut().push(GpuDrawOp::RoundedBox {
                    rect, clip: visible, radii: radii.map(|v| v as f32), fill, border_width: bw as f32, border_color: border,
                });
            }
        } else { rasterize_rounded_box_cpu(&mut self.target.borrow_mut(), rect, visible, radii, fill, bw, border); }
    }

    /// Paints a uniform rounded box (with optional border) using the GPU SDF shader when
    /// available or the fast analytical CPU fallback otherwise.
    pub fn fill_rounded_box(&self, bounds: PixelRect, radius: f64, fill: RgbaPixel, border_width: u32, border: RgbaPixel) -> Result<bool, WidgetError> {
        self.fill_rounded_box_radii(bounds, [radius; 4], fill, f64::from(border_width), border)
    }

    /// Paints a rounded box with per-corner radii `[tl, tr, br, bl]` and optional uniform border
    /// using the GPU SDF shader or analytical CPU fallback at integer and fractional scales.
    pub(crate) fn fill_rounded_box_radii(
        &self,
        bounds: PixelRect,
        radii: [f64; 4],
        fill: RgbaPixel,
        border_width: f64,
        border: RgbaPixel,
    ) -> Result<bool, WidgetError> {
        if self.output_profile != RgbProfile::Srgb || !self.is_aligned_unit_opacity()? { return Ok(false); }
        let (Ok(rect), Ok(clip)) = (self.device_rectangle(bounds), self.device_clip_rectangle(self.clip)) else { return Ok(false); };
        let target_bounds = self.target.borrow().dimensions().bounds();
        let Some(visible) = rect.intersection(clip).and_then(|a| a.intersection(target_bounds)) else { return Ok(true); };
        let scale = self.scale_f64();
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        let phys_radii = scale_clamp_radii(radii, scale, w, h);
        let bw = (border_width.max(0.0) * scale).min(w * 0.5).min(h * 0.5);
        let bw = if bw > 0.0 && border.alpha != 0 { bw } else { 0.0 };
        if fill.alpha == 0 && bw <= 0.0 { return Ok(true); }
        self.emit_rounded_box(rect, visible, phys_radii, fill, bw, border);
        Ok(true)
    }

    /// Paints a rounded box filled with a 3-stop vertical linear gradient (`top -> mid -> bottom`)
    /// directly on the GPU SDF shader or via a fast analytical CPU path at any display scale.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill_rounded_vertical_gradient(
        &self,
        bounds: PixelRect,
        radii: [f64; 4],
        top: RgbaPixel,
        mid: RgbaPixel,
        bottom: RgbaPixel,
        grad_y0: f64,
        grad_y1: f64,
        mid_stop: f64,
    ) -> Result<bool, WidgetError> {
        self.fill_rounded_gradient(bounds, radii, [top, mid, bottom], [0., grad_y0], [0., grad_y1], mid_stop)
    }

    pub(crate) fn fill_rounded_gradient(
        &self, bounds: PixelRect, radii: [f64; 4], [top, mid, bottom]: [RgbaPixel; 3],
        start: [f64; 2], end: [f64; 2], mid_stop: f64,
    ) -> Result<bool, WidgetError> {
        let vertical = start[0] == end[0] && end[1] > start[1];
        // Keep the vector fallback for transforms, translucent angled fills and GPU shaders.
        if !vertical && (self.gpu_list.is_some() || [top, mid, bottom].iter().any(|c| c.alpha != 255)) {
            return Ok(false);
        }
        if self.output_profile != RgbProfile::Srgb || !self.is_aligned_unit_opacity()? { return Ok(false); }
        if top == mid && mid == bottom {
            return self.fill_rounded_box_radii(bounds, radii, mid, 0.0, RgbaPixel::TRANSPARENT);
        }
        let (Ok(rect), Ok(clip)) = (self.device_rectangle(bounds), self.device_clip_rectangle(self.clip)) else { return Ok(false); };
        let target_bounds = self.target.borrow().dimensions().bounds();
        let Some(visible) = rect.intersection(clip).and_then(|a| a.intersection(target_bounds)) else { return Ok(true); };
        let scale = self.scale_f64();
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        let phys_radii = scale_clamp_radii(radii, scale, w, h);
        let [xx, _, _, yy, dx, dy] = self.device_transform().map_err(|_| err_drawing(OVERFLOW))?.coefficients();
        let py0 = start[1] * yy + dy;
        let py1 = if vertical { (end[1] * yy + dy).max(py0 + 1.) } else { end[1] * yy + dy };
        let mid_s = mid_stop.clamp(0.001, 0.999);
        if let Some(gpu_list) = &self.gpu_list {
            gpu_list.borrow_mut().push(GpuDrawOp::RoundedVerticalGradient {
                rect,
                clip: visible,
                radii: phys_radii.map(|v| v as f32),
                top,
                mid,
                bottom,
                y_span: [py0 as f32, py1 as f32],
                mid_stop: mid_s as f32,
            });
        } else {
            rasterize_rounded_gradient_cpu(
                &mut self.target.borrow_mut(),
                rect,
                visible,
                phys_radii,
                top,
                mid,
                bottom,
                [start[0] * xx + dx, py0],
                [end[0] * xx + dx, py1],
                mid_s,
            );
        }
        Ok(true)
    }

    /// Fast analytical rounded CSS box painter (background + uniform border).
    /// Returns `Ok(true)` when handled directly without allocating a `VectorScene`.
    pub(crate) fn paint_rounded_css_box(&self, bounds: PixelRect, style: &CssComputedStyle) -> Result<bool, WidgetError> {
        if style.background_image.is_some() || style.background_clip != CssBackgroundBox::Border
            || self.output_profile != RgbProfile::Srgb || !self.is_aligned_unit_opacity()?
        { return Ok(false); }
        let (Ok(rect), Ok(clip)) = (self.device_rectangle(bounds), self.device_clip_rectangle(self.clip)) else { return Ok(false); };
        let target_bounds = self.target.borrow().dimensions().bounds();
        let Some(visible) = rect.intersection(clip).and_then(|a| a.intersection(target_bounds)) else { return Ok(true); };
        let scale = self.scale_f64();
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        let resolve = |c: CssCornerRadius| ((c.x.resolve(f64::from(bounds.width())) * scale).max(0.0), (c.y.resolve(f64::from(bounds.height())) * scale).max(0.0));
        let corners = [
            resolve(style.border_radii.top_left),
            resolve(style.border_radii.top_right),
            resolve(style.border_radii.bottom_right),
            resolve(style.border_radii.bottom_left),
        ];
        if corners.iter().any(|&(rx, ry)| (rx - ry).abs() > 1e-3) { return Ok(false); }
        let mut radii = corners.map(|(rx, _)| rx);
        let mut factor = 1.0_f64;
        for (sum, span) in [(radii[0] + radii[1], w), (radii[3] + radii[2], w), (radii[0] + radii[3], h), (radii[1] + radii[2], h)] {
            if sum > span && sum > 0.0 { factor = factor.min(span / sum); }
        }
        for r in &mut radii { *r *= factor; }
        let bg = style.background.convert(self.output_profile).color.to_pixel();
        let bw = (f64::from(style.border_width) * scale).min(w * 0.5).min(h * 0.5);
        let border = if bw > 0.0 && style.border.alpha() > 0.0 {
            style.border.convert(self.output_profile).color.to_pixel()
        } else { RgbaPixel::TRANSPARENT };
        let bw = if bw > 0.0 && border.alpha != 0 { bw } else { 0.0 };
        if bg.alpha == 0 && bw <= 0.0 { return Ok(true); }
        self.emit_rounded_box(rect, visible, radii, bg, bw, border);
        Ok(true)
    }

    pub fn fill(&self, rect: PixelRect, mut color: RgbaPixel) -> Result<usize, WidgetError> {
        let opacity = self.checked_opacity()?;
        if self.basis.is_some() || self.has_fractional_clip() {
            let source = ProfiledColor::from_pixel(color, RgbProfile::Srgb);
            let alpha = source.alpha();
            let premultiplied = source.linear_in(self.output_profile).map(|v| v * alpha);
            return self.paint_affine_pixels(rect, |_, _| Ok(ImageLinearSample { premultiplied, alpha }))
                .map(|(visited, _)| visited).map_err(|_| err_unavail());
        }
        color = ProfiledColor::from_pixel(color, RgbProfile::Srgb).convert(self.output_profile).color.to_pixel();
        let Some(rect) = rect.intersection(self.clip) else { return Ok(0); };
        let (Ok(rect), Ok(clip)) = (self.device_rectangle(rect), self.device_clip_rectangle(self.clip)) else { return Ok(0); };
        let Some(rect) = rect.intersection(clip) else { return Ok(0); };
        color.alpha = (f64::from(color.alpha) * opacity).round() as u8;
        if let Some(gpu_list) = &self.gpu_list {
            if color.alpha != 0 {
                gpu_list.borrow_mut().push(GpuDrawOp::FillRect { rect, color });
            }
            return Ok(rect.width() as usize * rect.height() as usize);
        }
        Ok(self.target.borrow_mut().composite_rect(rect, color))
    }
}

#[derive(Clone)]
pub struct WidgetDraw {
    pub widget: WidgetState,
    pub context: WidgetDrawContext,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct WidgetTickId {
    owner: OwnerId,
    sequence: u64,
}

#[derive(Clone)]
pub struct WidgetTick {
    pub widget: WidgetState,
    pub clock: GdkFrameClock,
}

pub(super) struct WidgetFrameBinding {
    pending: GdkFramePhases,
    paint: Option<WidgetNativeTask>,
    paint_deferred: bool,
    pub(super) clock: GdkFrameClock,
    handlers: Vec<HandlerId>,
    updating: bool,
    pub(super) target: Option<WidgetDrawContext>,
    pub(super) participants: BTreeMap<OwnerId, WeakWidgetState>,
}

impl Drop for WidgetFrameBinding {
    fn drop(&mut self) {
        if let Some(task) = self.paint.take() { task.cancel(); }
        for handler in self.handlers.drain(..) { self.clock.disconnect(handler); }
        if self.updating { let _ = self.clock.end_updating(); }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct WidgetCachedRequest {
    size: WidgetAxisSize,
    baselines: WidgetBaselines,
}

#[derive(Clone, Copy)]
struct WidgetCachedRequestRange {
    lower: i32,
    upper: i32,
    value: WidgetCachedRequest,
}

#[derive(Default)]
struct WidgetAxisRequestCache {
    base: Option<WidgetCachedRequest>,
    ranges: [Option<WidgetCachedRequestRange>; WIDGET_CACHED_REQUEST_RANGES],
    count: usize,
    last: usize,
}

impl WidgetAxisRequestCache {
    fn lookup(&self, for_size: i32) -> Option<WidgetCachedRequest> {
        if for_size < 0 { return self.base; }
        self.ranges.iter().flatten().find(|r| r.lower <= for_size && r.upper >= for_size).map(|r| r.value)
    }

    fn commit(&mut self, for_size: i32, value: WidgetCachedRequest) {
        if for_size < 0 { self.base = Some(value); return; }
        for range in self.ranges.iter_mut().flatten() {
            if range.value == value {
                range.lower = range.lower.min(for_size);
                range.upper = range.upper.max(for_size);
                return;
            }
        }
        if self.count < WIDGET_CACHED_REQUEST_RANGES {
            self.last = self.count;
            self.count += 1;
        } else { self.last = (self.last + 1) % WIDGET_CACHED_REQUEST_RANGES; }
        self.ranges[self.last] = Some(WidgetCachedRequestRange { lower: for_size, upper: for_size, value });
    }
}

#[derive(Default)]
struct WidgetSizeRequestCache {
    mode: Option<WidgetRequestMode>,
    axes: [WidgetAxisRequestCache; 2],
}

struct RetainedLayer {
    area: PixelRect,
    transform: VectorTransform,
    profile: RgbProfile,
    window: Option<crate::X11Window>,
    pixels: Arc<ImagePixels>,
    handled: bool,
}

pub(super) struct WidgetFrameState {
    pub(super) retain_revision: Cell<Option<u64>>,
    retained: RefCell<Option<Box<RetainedLayer>>>,
    pub(super) renderer: WidgetRendererOwner,
    pub(super) owner: OwnerId,
    next_tick: Cell<u64>,
    pub(super) realized_clock: RefCell<Option<GdkFrameClock>>,
    pub(super) tide: RefCell<Option<Box<super::tide::Tide>>>,
    pub(super) ticks: RefCell<BTreeMap<WidgetTickId, WidgetTickCallback>>,
    pub(super) request: RefCell<WidgetFrameRequest>,
    measurement_revision: Cell<u64>,
    committed_layout: Cell<Option<u64>>,
    native_pixels: Cell<Option<CpuSurface>>,
    request_cache: RefCell<WidgetSizeRequestCache>,
    need_compute_expand: Cell<bool>,
    computed_expand: Cell<(bool, bool)>,
    pub(super) error: Cell<Option<WidgetError>>,
    class_error: RefCell<Option<ToolkitError>>,
    pub(super) binding: RefCell<Option<WidgetFrameBinding>>,
    pub(super) draw: Signal<WidgetDraw, bool>,
    pub(super) flags: Cell<WidgetStateFlags>,
    pub(super) flags_changed: Signal<WidgetStateFlagsChange>,
    pub(super) flags_changed_after: Signal<WidgetStateFlagsChange>,
    pub(super) state_changed: Signal<PropertyChange<WidgetLegacyState>>,
    pub(super) state_changed_after: Signal<PropertyChange<WidgetLegacyState>>,
    pub(super) app_paintable: Cell<bool>,
    pub(super) double_buffered: Cell<bool>,
    pub(super) redraw_on_allocate: Cell<bool>,
    pub(super) opacity: Cell<u8>,
    pub(super) effective_alpha: Cell<u8>,
    pub(super) opacity_native: WidgetOpacityState,
}

impl Default for WidgetFrameState {
    fn default() -> Self {
        Self {
            renderer: Rc::default(),
            owner: OwnerId::new(),
            next_tick: Cell::new(0),
            realized_clock: RefCell::new(None),
            tide: RefCell::new(None),
            ticks: RefCell::new(BTreeMap::new()),
            request: RefCell::new(WidgetFrameRequest::default()),
            measurement_revision: Cell::new(0),
            committed_layout: Cell::new(None),
            native_pixels: Cell::new(None),
            retain_revision: Cell::new(None),
            retained: RefCell::new(None),
            request_cache: RefCell::new(WidgetSizeRequestCache::default()),
            need_compute_expand: Cell::new(false),
            computed_expand: Cell::new((false, false)),
            error: Cell::new(None),
            class_error: RefCell::new(None),
            binding: RefCell::new(None),
            draw: Signal::new(),
            flags: Cell::new(WidgetStateFlags::DIR_LTR),
            flags_changed: Signal::new(),
            flags_changed_after: Signal::new(),
            state_changed: Signal::new(),
            state_changed_after: Signal::new(),
            app_paintable: Cell::new(false),
            double_buffered: Cell::new(true),
            redraw_on_allocate: Cell::new(true),
            opacity: Cell::new(u8::MAX),
            effective_alpha: Cell::new(u8::MAX),
            opacity_native: WidgetOpacityState::default(),
        }
    }
}

impl WidgetState {
    pub fn disconnect_frame_handler(&self, id: HandlerId) -> bool {
        let f = &self.inner.frame;
        f.draw.disconnect(id) || f.flags_changed.disconnect(id)
            || f.flags_changed_after.disconnect(id) || f.state_changed.disconnect(id) || f.state_changed_after.disconnect(id)
    }

    pub(crate) fn request_widget_phase(&self, phase: GdkFramePhase) -> Result<(), WidgetError> {
        let Some(owner) = self.frame_owner()? else { return Ok(()); };
        let clock = {
            let mut binding = owner.inner.frame.binding.borrow_mut();
            let binding = binding.as_mut().ok_or_else(err_unavail)?;
            if binding.pending.contains(phase) { return Ok(()); }
            binding.pending = binding.pending.union(GdkFramePhases::phase(phase));
            binding.clock.clone()
        };
        #[cfg(feature = "render-diagnostics")]
        RenderCounts::record(|c| match phase {
            GdkFramePhase::Paint => c.paint_requests += 1,
            GdkFramePhase::Layout => c.layout_requests += 1,
            _ => {}
        });
        if clock.request_phase(GdkFramePhases::phase(phase)).is_err() {
            if let Some(b) = owner.inner.frame.binding.borrow_mut().as_mut() {
                b.pending.remove(phase);
            }
            return Err(err_unavail());
        }
        Ok(())
    }

    pub fn set_retain_drawing(&self, enabled: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let frame = &self.inner.frame;
        if frame.retain_revision.get().is_some() != enabled {
            frame.retain_revision.set(enabled.then_some(0));
            frame.retained.borrow_mut().take();
        }
        Ok(())
    }

    fn invalidate_retained_drawing(&self) {
        let mut current = Some(self.clone());
        while let Some(widget) = current {
            let frame = &widget.inner.frame;
            if let Some(rev) = frame.retain_revision.get() {
                frame.retain_revision.set(Some(rev.wrapping_add(1)));
                frame.retained.borrow_mut().take();
            }
            current = widget.container_parent();
        }
    }

    pub fn queue_draw(&self) -> Result<(), WidgetError> {
        self.ensure_live()?;
        self.invalidate_retained_drawing();
        { let mut req = self.inner.frame.request.borrow_mut(); req.whole_damage = true; req.damage.clear(); }
        self.request_widget_phase(GdkFramePhase::Paint)
    }

    pub fn queue_draw_area(&self, x: i32, y: i32, width: i32, height: i32) -> Result<(), WidgetError> {
        if width <= 0 || height <= 0 { return self.ensure_live(); }
        self.queue_draw_region(&[GdkRectangle { x, y, width, height }])
    }

    pub fn queue_draw_region(&self, rectangles: &[GdkRectangle]) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let bounds = GdkRectangle { x: 0, y: 0, width: self.allocated_width(), height: self.allocated_height() };
        let mut visible = false;
        {
            let mut req = self.inner.frame.request.borrow_mut();
            for rect in rectangles {
                let Some(clipped) = rect.intersect(&bounds)? else { continue; };
                visible = true;
                if req.whole_damage { break; }
                // Drop consecutive duplicates here. The surface region handles
                // all other overlaps once the widget coordinates are known.
                if req.damage.last() != Some(&clipped) { req.damage.push(clipped); }
            }
        }
        if !visible { return Ok(()); }
        self.invalidate_retained_drawing();
        self.request_widget_phase(GdkFramePhase::Paint)
    }

    /// Recompute preferred size and layout. Allocation damages the old and new
    /// clips when geometry changes. Queue a draw separately for changed content.
    pub fn queue_resize(&self) -> Result<(), WidgetError> {
        self.queue_layout_request(true)
    }

    pub fn queue_resize_no_redraw(&self) -> Result<(), WidgetError> {
        self.queue_resize()
    }

    /// Content changes that also affect the widget's preferred size.
    pub(crate) fn queue_resize_and_draw(&self) -> Result<(), WidgetError> {
        self.queue_resize()?;
        self.queue_draw()
    }

    /// Reallocate with the current size requests, preserving pending paint clips.
    pub fn queue_allocate(&self) -> Result<(), WidgetError> {
        self.queue_layout_request(false)
    }

    pub fn queue_compute_expand(&self) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if self.inner.frame.need_compute_expand.get() { return Ok(()); }
        let mut widgets = Vec::new();
        let mut cursor = Some(self.clone());
        while let Some(widget) = cursor {
            cursor = widget.checked_container_parent()?;
            widgets.push(widget);
        }
        for widget in &widgets {
            widget.inner.frame.need_compute_expand.set(true);
            widget.inner.frame.request.borrow_mut().compute_expand = true;
        }
        self.queue_resize()?;
        for widget in &widgets { widget.request_widget_phase(GdkFramePhase::Layout)?; }
        Ok(())
    }

    pub(crate) fn expansion_affects_parent(&self) -> bool {
        let computed = self.inner.frame.computed_expand.get();
        self.inner.frame.need_compute_expand.get() || computed.0 || computed.1
    }

    pub(crate) fn queue_layout_request(&self, resize: bool) -> Result<(), WidgetError> {
        let mut pending = vec![self.clone()];
        let mut visited = Vec::<WidgetState>::new();
        while let Some(widget) = pending.pop() {
            if visited.iter().any(|k| k.shares_state_with(&widget)) || (resize && widget.inner.frame.request.borrow().resize)
            { continue; }
            let newly_requested = resize || !widget.inner.frame.request.borrow().allocate_child;
            let own_allocate = resize || widget.shares_state_with(self);
            if resize {
                let rev = &widget.inner.frame.measurement_revision;
                rev.set(rev.get().wrapping_add(1));
            }
            if own_allocate { widget.inner.allocation_needed.set(true); }
            {
                let mut req = widget.inner.frame.request.borrow_mut();
                req.resize |= resize;
                req.allocate |= own_allocate;
                req.allocate_child = true;
            }
            if let Some((registry, id)) = widget.size_group_binding().filter(|_| resize) {
                let peers = registry.resize_peers(id).map_err(|_| err_unavail())?;
                pending.extend(peers.iter().filter_map(WeakWidgetState::upgrade));
            }
            visited.push(widget.clone());
            let resize_queue = match widget.tagged_container() {
                Some(container) => container.queue_resize_handler(newly_requested)
                    .map_err(|e| widget.retain_frame_class_error(err_container_resize(e)))?,
                None => ContainerResizeQueue::Parent,
            };
            // A bound fixed-size container gets its own allocation pass. Without
            // a frame clock keep the path for synchronous ancestor allocation.
            if resize_queue == ContainerResizeQueue::Parent && widget.is_visible()
                && (resize || widget.inner.class.preferred_size_depends_on_children() || widget.frame_owner()?.is_none())
                && let Some(parent) = widget.checked_container_parent()?
            {
                if resize && !parent.inner.class.preferred_size_depends_on_children() {
                    parent.queue_layout_request(false)?;
                } else {
                    pending.push(parent);
                }
            }
            if !widget.is_destroyed() && resize_queue != ContainerResizeQueue::Handled {
                widget.request_widget_phase(GdkFramePhase::Layout)?;
            }
        }
        Ok(())
    }

    pub(crate) fn measurement_revision(&self) -> Option<u64> { Some(self.inner.frame.measurement_revision.get()) }

    pub(crate) fn invalidate_local_measurement(&self) {
        let rev = &self.inner.frame.measurement_revision;
        rev.set(rev.get().wrapping_add(1));
        self.inner.allocation_needed.set(true);
    }

    pub fn draw(&self, context: &WidgetDrawContext) -> Result<bool, WidgetError> {
        match self.draw_checked(context) {
            Ok(handled) => Ok(handled),
            Err(ref error) if format!("{error:?}").contains("widget:") || error.detail().starts_with("widget class: widget") => {
                Err(error.to_widget_error())
            }
            Err(error) => { self.inner.native.borrow_mut().draw_error = Some(error.into()); Err(err_unavail()) }
        }
    }

    pub(crate) fn covers_clip(&self, clip: PixelRect) -> bool {
        pixel_rect(&self.allocation()).is_ok_and(|r| r.intersection(clip) == Some(clip))
            && pixel_rect(&self.clip()).is_ok_and(|r| r.intersection(clip) == Some(clip))
            && self.is_drawable() && self.is_child_visible() && !self.get_has_window()
            && self.inner.frame.draw.is_empty() && self.get_effective_opacity() == 1.0
            && self.inner.class.covers_clip(self, clip)
            && self.get_style_context().is_ok_and(|s| !s.may_use_css_opacity()
                || s.capture().is_ok_and(|c| c.opacity() == 1.0))
    }

    fn emit_draw(&self, context: WidgetDrawContext) -> Result<bool, ToolkitError> {
        #[cfg(feature = "render-diagnostics")]
        RenderCounts::record(|c| c.draw_callbacks += 1);
        if let Some(tide) = self.inner.frame.tide.borrow_mut().as_mut() {
            tide.forget(self.allocation(), context.clip);
        }
        let event = WidgetDraw { widget: self.clone(), context };
        let _children = self.style_traversal();
        let mut handled = self.inner.frame.draw.emit_handled(&event).is_some();
        if !handled && !self.is_destroyed() { handled = self.inner.class.draw(&event)?; }
        self.ensure_live()?;
        Ok(handled)
    }

    pub fn draw_checked(&self, context: &WidgetDrawContext) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        context.check_current()?;
        if !self.is_effectively_visible() { return Ok(false); }
        let dimensions = context.target.borrow().dimensions();
        let clipped = context.device_clip_rectangle(context.clip).map_err(err_drawing)?.intersection(dimensions.bounds());
        let native = context.native_frame.is_some() || context.direct_window.is_some() || context.direct_surface;
        if native {
            let Some(area) = clipped else { return Ok(false); };
            if context.native_damage.as_ref().is_some_and(|r| !r.rectangles().iter().any(|d| d.intersection(area).is_some())) {
                return Ok(false);
            }
        }
        if context.native_frame.is_none() || !self.style_is_validated() {
            self.refresh_css_opacity().map_err(err_style)?;
            if !self.is_effectively_visible() { return Ok(false); }
        }
        let frame = &self.inner.frame;
        let revision = frame.retain_revision.get().filter(|_| clipped.is_some());
        if native && revision.is_none() && context.opacity == 1.0 && self.inner.class.can_draw_directly()
            && self.drawing_effective_opacity(context.native_frame.is_some())? == 1.0
        {
            return self.emit_draw(WidgetDrawContext { device_clip: clipped, ..context.clone() });
        }
        let whole = revision.zip(clipped).and_then(|(_, visible)| {
            let own = self.clip();
            let clip = PixelRect::new(own.x.into(), own.y.into(), own.width.try_into().ok()?, own.height.try_into().ok()?).ok()?;
            let ctx = WidgetDrawContext { clip, device_clip: None, sample_clip: None, ..context.clone() };
            let area = ctx.device_clip_rectangle(clip).ok()?.intersection(dimensions.bounds())?;
            (area.intersection(visible) == Some(visible)).then_some((ctx, area))
        });
        let (context, area) = match &whole {
            Some((ctx, area)) => (ctx, *area),
            None => (context, clipped.unwrap_or(dimensions.bounds())),
        };
        let blit = |image: &Arc<ImagePixels>, bounds: PixelRect| -> Result<(), ToolkitError> {
            if let Some(clip) = clipped {
                let opacity = self.drawing_effective_opacity(context.native_frame.is_some())? * context.opacity.clamp(0.0, 1.0);
                let source = clip.translated(-bounds.x(), -bounds.y()).map_err(err_drawing)?;
                let pixels = image.surface();
                if let Some(gpu_list) = context.gpu_list.as_ref().filter(|_| opacity == 1.0) {
                    push_image_quad(gpu_list, clip, QuadPixels::Shared {
                        image: image.clone(), x: source.x() as u32, y: source.y() as u32,
                    });
                } else if let Some(gpu_list) = &context.gpu_list {
                    let mut out = Vec::with_capacity(clip.width() as usize * clip.height() as usize);
                    for row in 0..source.height() {
                        let y = source.y() as u32 + row;
                        for col in 0..source.width() {
                            let mut px = pixels.pixel(source.x() as u32 + col, y).unwrap_or(RgbaPixel::TRANSPARENT);
                            if opacity < 1.0 { px.alpha = (f64::from(px.alpha) * opacity).round() as u8; }
                            out.push(px);
                        }
                    }
                    push_image_quad(gpu_list, clip, QuadPixels::Owned(out));
                } else {
                    context.target.borrow_mut().blit_with_opacity(pixels, source, clip.x(), clip.y(), opacity).map_err(err_drawing)?;
                }
            }
            Ok(())
        };
        let key = if revision.is_some() {
            let transform = context.device_transform().map_err(|_| err_drawing(OVERFLOW))?;
            let window = context.target_window()?.map(|t| t.native_window());
            if let Some(layer) = frame.retained.borrow().as_ref() && layer.transform == transform
                && layer.profile == context.output_profile && layer.window == window && layer.area.intersection(area) == Some(area)
            { blit(&layer.pixels, layer.area)?; return Ok(layer.handled); }
            Some((transform, window))
        } else { None };
        let group_dims = PixelDimensions::new(area.width(), area.height()).map_err(err_drawing)?;
        let group = Rc::new(RefCell::new(CpuSurface::new(group_dims, RgbaPixel::TRANSPARENT).map_err(err_drawing)?));
        let shift = |o: i64, d: i64| o.checked_add(d).ok_or(OVERFLOW);
        let handled = self.emit_draw(WidgetDrawContext {
            target: group.clone(),
            opacity: 1.0,
            device_offset: [shift(context.device_offset[0], area.x()).map_err(err_drawing)?, shift(context.device_offset[1], area.y()).map_err(err_drawing)?],
            device_clip: context.device_clip.map(|c| c.translated(-area.x(), -area.y())).transpose().map_err(err_drawing)?,
            native_damage: None,
            gpu_list: None,..context.clone()
        })?;
        let pixels = Arc::new(ImagePixels::new(
            Rc::try_unwrap(group).map_or_else(|g| g.borrow().clone(), RefCell::into_inner),
            context.output_profile,
        ));
        blit(&pixels, area)?;
        if let Some((transform, window)) = key && frame.retain_revision.get() == revision
        {
            frame.retained.replace(Some(Box::new(RetainedLayer {
                area,
                transform,
                profile: context.output_profile,
                window,
                pixels,
                handled,
            })));
        }
        Ok(handled)
    }

    pub fn take_native_draw_error(&self) -> Option<ToolkitError> { self.inner.native.borrow_mut().draw_error.take() }

    pub(super) async fn draw_native_frame(&self, frame: &GdkDrawingContext) -> Result<bool, ToolkitError> {
        if !self.get_double_buffered() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unsupported, "widget native: unbuffered paint unsupported"));
        }
        self.draw_native_target(NativeDrawTarget::Frame { frame, limit: None }).await
    }

    async fn draw_native_target(&self, output: NativeDrawTarget<'_>) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        if !self.get_realized() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "widget native: not realized"));
        }
        if self.is_toplevel() { self.synchronize_native_opacity().await?; }
        let widget_window = self.get_window().ok_or_else(err_missing_win)?;
        let target = output.window()?;
        let offset = match target.drawing_offset_to(&widget_window).await? {
            Some(offset) => offset,
            None if self.owns_registered_window(&target) => [0, 0],
            None => return Err(err_wrong_win()),
        };
        let scale = target.get_scale_factor();
        let alloc = self.allocation();
        let origin = if self.get_has_window() { [i64::from(alloc.x), i64::from(alloc.y)] } else { [0; 2] };
        let dimensions = output.dimensions().map_err(err_native_drawing)?;
        let clip = output.clip().intersection(dimensions.bounds());
        let Some(first) = clip.rectangles().first() else { return Ok(false); };
        let (x, y, right, bottom) = clip.rectangles().iter().fold(
            (first.x(), first.y(), first.right(), first.bottom()),
            |(x0, y0, x1, y1), r| (x0.min(r.x()), y0.min(r.y()), x1.max(r.right()), y1.max(r.bottom())),
        );
        let bounds = u32::try_from(right - x).ok()
            .zip(u32::try_from(bottom - y).ok()).and_then(|(w, h)| PixelRect::new(x, y, w, h).ok()).ok_or_else(err_coord_range)?;
        let to_logical = |b: PixelRect| {
            b.translated(offset[0], offset[1]).ok()
                .and_then(|b| scale.inverse().damage_rect(b).ok()).and_then(|b| b.translated(origin[0], origin[1]).ok())
                .ok_or_else(err_coord_range)
        };
        let logical_clip = to_logical(bounds)?;
        let gpu_2d = output.frame().and_then(|frame| {
            target.begin_gpu_2d_frame(dimensions.width(), dimensions.height(), output.has_alpha().unwrap_or(true))
                .map(|needs_full| (frame, needs_full))
        });
        let (bounds, logical_clip, native_damage) = if let Some((_, true)) = &gpu_2d {
            let full = dimensions.bounds();
            (full, to_logical(full)?, None)
        } else { (bounds, logical_clip, (gpu_2d.is_none() && clip.rectangles().len() > 1).then(|| Rc::new(clip.clone()))) };
        if target.get_background_pattern().is_none() { self.sync_window_background_from_css(&target); }
        let clear_bg = (target.get_background_pattern().is_some()
            || (!output.has_alpha().unwrap_or(true) && !self.get_app_paintable()))
            .then(|| target.opaque_clear_pixel());
        let gpu_list = gpu_2d.as_ref().map(|_| {
            let mut list = GpuDrawList::new(dimensions.width(), dimensions.height(), bounds);
            if let Some(color) = clear_bg {
                list.push(GpuDrawOp::FillRect { rect: bounds, color });
            }
            Rc::new(RefCell::new(list))
        });
        let cache = &self.inner.frame.native_pixels;
        let cpu_clear = clear_bg.unwrap_or(RgbaPixel::TRANSPARENT);
        let pixels = match cache.take().filter(|p| p.dimensions() == dimensions) {
            Some(mut p) => {
                if gpu_list.is_none() {
                    for rect in clip.rectangles() { p.fill_rect(*rect, cpu_clear); }
                }
                p
            }
            None => CpuSurface::deferred(dimensions, cpu_clear)
                .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::Native, format!("gdk window: surface: {:?}", e)))?,
        };
        let mut target_pixels = Rc::new(RefCell::new(pixels));
        let context = WidgetDrawContext {
            origin,
            device_offset: offset,
            device_clip: Some(bounds),
            native_damage,
            scale,
            renderer: self.frame_owner()?.as_ref().unwrap_or(self).inner.frame.renderer.clone(),
            native_frame: output.frame().map(|f| f.downgrade()),
            direct_window: output.frame().is_none().then(|| target.downgrade()),
            gpu_list: gpu_list.clone(),..WidgetDrawContext::new(target_pixels.clone(), logical_clip)
        };
        let handled = self.draw_checked(&context).map_err(|e| ToolkitError::from(Box::new(e)))?;
        drop(context);
        if let (Some((frame, _)), Some(list)) = (gpu_2d, gpu_list) {
            let list = match Rc::try_unwrap(list) { Ok(cell) => cell.into_inner(), Err(rc) => rc.borrow().clone() };
            frame.set_gpu_draw_list(list);
            if let Ok(pixels) = Rc::try_unwrap(target_pixels) { cache.replace(Some(pixels.into_inner())); }
            return Ok(handled);
        }
        let replace_alpha_group = self.get_has_window() && target.shares_object_with(&widget_window)
            && output.has_alpha().map_err(err_native_drawing)?;
        output.with_surface(&clip, |target| {
                let target_bounds = target.dimensions().bounds();
                if clip.rectangles() == [target_bounds] && target.dimensions() == dimensions
                    && let Some(pixels) = Rc::get_mut(&mut target_pixels)
                {
                    let pixels = pixels.get_mut();
                    if replace_alpha_group || RgbaPixel::all_opaque(pixels.pixels()) {
                        std::mem::swap(target, pixels);
                        return Ok(());
                    }
                }
                let pixels = target_pixels.borrow();
                for rect in clip.rectangles() {
                    let Some(rect) = rect.intersection(target_bounds).and_then(|r| r.intersection(pixels.dimensions().bounds())) else {
                        continue;
                    };
                    if replace_alpha_group {
                        target.copy_rect_from(&pixels, (rect.x() as u32, rect.y() as u32), rect);
                    } else { target.blit(&pixels, rect, rect.x(), rect.y())?; }
                }
                Ok(())
            }).map_err(err_native_drawing)?;
        if let Ok(pixels) = Rc::try_unwrap(target_pixels) { cache.set(Some(pixels.into_inner())); }
        Ok(handled)
    }

    pub async fn send_expose(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        if !self.get_realized() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "widget native: not realized"));
        }
        if event.get_event_type() != GdkEventType::Expose { return Err(err_invalid_expose()); }
        let identity = event.get_window().ok_or_else(err_invalid_expose)?;
        let id = u32::try_from(identity.native_id()).map_err(|_| err_wrong_win())?;
        let window = match event.get_native_window_owner() {
            Some(w) => w,
            None => self.get_window().ok_or_else(err_missing_win)?.native_display().lookup_native_window(id).ok_or_else(err_wrong_win)?,
        };
        if window.native_window().id() != id || window.get_display() != *identity.display() { return Err(err_wrong_win()); }
        let GdkEventPayload::Expose { region, .. } = event.payload() else { return Err(err_invalid_expose()); };
        let scale = window.get_scale_factor();
        let mut rectangles = Vec::with_capacity(region.len());
        for rect in region {
            if rect.width < 0 || rect.height < 0 { return Err(err_invalid_expose()); }
            let physical = pixel_rect(rect).ok().and_then(|l| scale.damage_rect(l).ok()).ok_or_else(err_coord_range)?;
            rectangles.push(physical);
        }
        let region = GdkWindowRegion::new(rectangles);
        if let Some(frame) = window.current_paint() {
            self.draw_native_target(NativeDrawTarget::Frame { frame: &frame, limit: Some(&region) }).await?;
            return Ok(false);
        }
        let drawing = window.begin_direct_drawing().await?;
        let alpha = window.get_visual().await?.is_rgba_8888();
        let clip = region.intersection(drawing.dimensions().bounds());
        self.draw_native_target(NativeDrawTarget::Direct { drawing: &drawing, clip, alpha }).await?;
        Ok(false)
    }

    pub fn connect_draw(&self, cb: impl Fn(&WidgetDraw) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.frame.draw.connect(cb))
    }

    fn take_frame_binding(&self) -> Vec<WeakWidgetState> {
        self.inner.frame.binding.take().map(|b| b.participants.values().cloned().collect()).unwrap_or_default()
    }

    pub fn attach_frame_clock(&self, clock: &GdkFrameClock, target: Option<WidgetDrawContext>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let previous = self.take_frame_binding();
        let handlers = [GdkFramePhase::Update, GdkFramePhase::Layout, GdkFramePhase::Paint].into_iter().map(|phase| {
                let weak = self.downgrade();
                clock.connect_phase(phase, move |clock| {
                    if let Some(w) = weak.upgrade() && let Err(e) = w.dispatch_widget_phase(clock, phase)
                    { w.inner.frame.error.set(Some(e)); }
                })
            }).collect();
        self.inner.frame.binding.replace(Some(WidgetFrameBinding {
            pending: GdkFramePhases::NONE,
            paint: None,
            paint_deferred: false,
            clock: clock.clone(),
            handlers,
            updating: false,
            target,
            participants: BTreeMap::new(),
        }));
        let tree = self.capture_frame_tree(false)?;
        self.synchronize_bound_tick_clock()?;
        if tree.iter().any(|w| {
            let r = w.inner.frame.request.borrow();
            r.resize || r.allocate || r.allocate_child || r.compute_expand || w.inner.styling.pending_update.get().is_some()
        }) {  self.request_widget_phase(GdkFramePhase::Layout)?;
        }
        if tree.iter().any(|w| {
            let r = w.inner.frame.request.borrow();
            r.whole_damage || !r.damage.is_empty() || !r.allocation_damage.is_empty()
        }) {  self.queue_draw()?;
        }
        for source in previous {
            if let Some(w) = source.upgrade().filter(|w| !w.is_destroyed()) { w.synchronize_tick_clock()?; }
        }
        Ok(())
    }

    pub fn detach_frame_clock(&self) {
        for source in self.take_frame_binding() {
            if let Some(w) = source.upgrade().filter(|w| !w.is_destroyed()) && let Err(e) = w.synchronize_tick_clock()
            { w.inner.frame.error.set(Some(e)); }
        }
    }

    pub fn add_tick_callback(&self, cb: impl Fn(&WidgetTick) -> bool + 'static) -> Result<WidgetTickId, WidgetError> {
        let frame = &self.inner.frame;
        let sequence = frame.next_tick.get() + 1;
        frame.next_tick.set(sequence);
        let id = WidgetTickId { owner: frame.owner, sequence };
        frame.ticks.borrow_mut().insert(id, Rc::new(cb));
        if let Err(error) = self.synchronize_tick_clock() {
            frame.ticks.borrow_mut().remove(&id);
            let _ = self.synchronize_tick_clock();
            return Err(error);
        }
        Ok(id)
    }

    pub fn remove_tick_callback(&self, id: WidgetTickId) -> bool {
        let retired = self.inner.frame.ticks.borrow_mut().remove(&id);
        let _ = self.synchronize_tick_clock();
        retired.is_some()
    }

    pub(super) fn synchronize_tick_clock(&self) -> Result<(), WidgetError> {
        if self.is_destroyed() { return Ok(()); }
        let Some(owner) = self.frame_owner()? else { return Ok(()); };
        if self.inner.frame.ticks.borrow().is_empty() {
            let mut binding = owner.inner.frame.binding.borrow_mut();
            let binding = binding.as_mut().ok_or_else(err_unavail)?;
            if binding.participants.remove(&self.inner.frame.owner).is_none() { return Ok(()); }
        } else { owner.admit_frame_participant(self)?; }
        owner.synchronize_bound_tick_clock()
    }

    fn dispatch_widget_phase(&self, clock: &GdkFrameClock, phase: GdkFramePhase) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if matches!(phase, GdkFramePhase::Layout | GdkFramePhase::Paint) {
            // Clocks may be shared. Consume work before callbacks can queue more.
            let mut binding = self.inner.frame.binding.borrow_mut();
            let Some(binding) = binding.as_mut() else { return Ok(()); };
            let native_expose = phase == GdkFramePhase::Paint && binding.target.is_none();
            if !binding.pending.contains(phase) && !native_expose { return Ok(()); }
            binding.pending.remove(phase);
        }
        if !self.is_effectively_visible() && (phase != GdkFramePhase::Update || self.inner.frame.realized_clock.borrow().is_none())
        { return self.synchronize_bound_tick_clock(); }
        if phase == GdkFramePhase::Update && self.inner.frame.binding.borrow().as_ref().is_some_and(|b| b.participants.is_empty())
        { return Ok(()); }
        #[cfg(feature = "render-diagnostics")]
        if phase == GdkFramePhase::Paint { RenderCounts::record(|c| c.paint_tree_walks += 1); }
        let tree = self.capture_frame_tree(phase == GdkFramePhase::Layout)?;
        self.synchronize_bound_tick_clock()?;
        match phase {
            GdkFramePhase::Update => self.dispatch_frame_ticks(clock, &tree),
            GdkFramePhase::Layout => {
                let _styles = WidgetFrameStyleScope::enter(&tree);
                if tree.iter().any(|w| w.inner.styling.pending_update.get().is_some()) {
                    self.validate_frame_styles(&tree)?;
                    // Only resnapshot when style callbacks requested fresh layout.
                    if self.inner.frame.binding.borrow().as_ref().is_some_and(|b| b.pending.contains(phase)) {
                        return self.dispatch_frame_layout(&self.capture_frame_tree(true)?);
                    }
                }
                self.dispatch_frame_layout(&tree)
            }
            GdkFramePhase::Paint => self.dispatch_frame_paint(&tree),
            _ => Ok(()),
        }
    }

    pub(crate) fn translate_coordinates_exact(&self, dst: &WidgetState, x: f64, y: f64) -> Result<Option<(f64, f64)>, WidgetError> {
        self.ensure_ancestry_live()?;
        dst.ensure_ancestry_live()?;
        let root = self.get_toplevel()?;
        if !x.is_finite() || !y.is_finite() || !root.shares_state_with(&dst.get_toplevel()?) || !self.get_realized() || !dst.get_realized() {
            return Ok(None);
        }
        let Some(common) = root.get_window() else {
            return Ok(self.translate_coordinates(dst, 0, 0)?.map(|(dx, dy)| (x + f64::from(dx), y + f64::from(dy))));
        };
        let (Some((sx, sy)), Some((dx, dy))) = (self.window_chain_offset(&common, false), dst.window_chain_offset(&common, false)) else {
            return Ok(None);
        };
        let pt = (x + sx - dx, y + sy - dy);
        Ok((pt.0.is_finite() && pt.1.is_finite()).then_some(pt))
    }

    pub fn translate_coordinates(&self, dst: &WidgetState, x: i32, y: i32) -> Result<Option<(i32, i32)>, WidgetError> {
        self.ensure_ancestry_live()?;
        dst.ensure_ancestry_live()?;
        let chain = |w: &WidgetState| -> Result<Vec<WidgetState>, WidgetError> {
            let mut out = Vec::new();
            let mut cur = Some(w.clone());
            while let Some(w) = cur { cur = w.checked_container_parent()?; out.push(w); }
            Ok(out)
        };
        let (source, target) = (chain(self)?, chain(dst)?);
        let Some(ancestor) = source.iter().find(|a| target.iter().any(|b| a.shares_state_with(b))) else { return Ok(None); };
        if !self.get_realized() || !dst.get_realized() { return Ok(None); }
        let offsets = match (self.get_window(), dst.get_window(), ancestor.get_window()) {
            (Some(_), Some(_), Some(common)) => (
                self.window_chain_offset(&common, true).map(|(a, b)| (a as i64, b as i64)),
                dst.window_chain_offset(&common, true).map(|(a, b)| (a as i64, b as i64)),
            ),
            _ => (raster_allocation_offset(&source, &mut None), raster_allocation_offset(&target, &mut None)),
        };
        let (Some((sx, sy)), Some((dx, dy))) = offsets else { return Ok(None); };
        Ok(i32::try_from(i64::from(x) + sx - dx).ok().zip(i32::try_from(i64::from(y) + sy - dy).ok()))
    }

    fn window_chain_offset(&self, common: &GdkWindow, truncate: bool) -> Option<(f64, f64)> {
        let alloc = self.allocation();
        let mut window = self.get_window()?;
        let (mut x, mut y) = (f64::from(alloc.x), f64::from(alloc.y));
        let adj = |v: f64| if truncate { (v as i64) as f64 } else { v };
        if self.get_has_window() && matches!(self.checked_container_parent(), Ok(Some(_))) {
            let (wx, wy) = window.logical_position()?;
            x -= adj(wx);
            y -= adj(wy);
        }
        while !window.shares_object_with(common) {
            let (wx, wy) = window.logical_position()?;
            x += adj(wx);
            y += adj(wy);
            window = window.logical_parent_window()?;
        }
        Some((x, y))
    }

    pub(super) fn frame_owner(&self) -> Result<Option<Self>, WidgetError> {
        let mut cur = Some(self.clone());
        while let Some(w) = cur {
            if w.inner.frame.binding.borrow().is_some() { return Ok(Some(w)); }
            cur = w.checked_container_parent()?;
        }
        Ok(None)
    }

    pub(crate) fn native_paint_in_flight(&self) -> bool {
        self.frame_owner().ok().flatten().is_some_and(|o| o.inner.frame.binding.borrow().as_ref().is_some_and(|b| b.paint.is_some()))
    }

    pub fn bound_frame_clock(&self) -> Result<Option<GdkFrameClock>, WidgetError> {
        Ok(self.frame_owner()?.and_then(|o| o.attached_frame_clock()))
    }

    pub fn attached_frame_clock(&self) -> Option<GdkFrameClock> { self.inner.frame.binding.borrow().as_ref().map(|b| b.clock.clone()) }
    pub fn take_frame_error(&self) -> Option<WidgetError> { self.inner.frame.error.take() }
    pub fn take_frame_class_error(&self) -> Option<ToolkitError> { self.inner.frame.class_error.borrow_mut().take() }

    fn retain_frame_class_error(&self, error: ToolkitError) -> WidgetError {
        let s = format!("{error:?}");
        let result = if [
            "widget:", "InvalidMarkup", "AlreadyParented", "ToplevelParent", "ParentCycle",
            "ParentMismatch", "Destroyed", "Hidden", "Insensitive", "RevisionExhausted",
        ].iter().any(|k| s.contains(k))
        { ToolkitError::from_source(&error).to_widget_error() } else { err_unavail() };
        self.inner.frame.class_error.replace(Some(error));
        result
    }

    fn admit_frame_participant(&self, widget: &Self) -> Result<(), WidgetError> {
        let mut binding = self.inner.frame.binding.borrow_mut();
        binding.as_mut().ok_or_else(err_unavail)?.participants.entry(widget.inner.frame.owner).or_insert_with(|| widget.downgrade());
        Ok(())
    }

    fn capture_frame_tree(&self, layout_only: bool) -> Result<Vec<WidgetState>, WidgetError> {
        #[cfg(feature = "render-diagnostics")]
        if layout_only { RenderCounts::record(|c| c.layout_tree_walks += 1); }
        let mut nodes = Vec::new();
        let mut pending = vec![self.clone()];
        while let Some(widget) = pending.pop() {
            if layout_only && (!widget.is_visible() || !widget.is_child_visible()) { continue; }
            if !widget.shares_state_with(self) && widget.inner.frame.binding.borrow().is_some() { continue; }
            if !widget.inner.frame.ticks.borrow().is_empty() { self.admit_frame_participant(&widget)?; }
            if let Some(body) = widget.capture_owned_body()? {
                let children = body.all_children().map_err(|_| err_unavail())?;
                pending.extend(children.iter().rev().map(|c| c.widget_state()));
            }
            nodes.push(widget);
        }
        Ok(nodes)
    }

    pub(super) fn synchronize_bound_tick_clock(&self) -> Result<(), WidgetError> {
        let (participants, clock) = self.inner.frame.binding
            .borrow().as_ref().map(|b| (b.participants.clone(), b.clock.clone())).ok_or_else(err_unavail)?;
        let (mut current, mut foreign, mut needed) = (BTreeMap::new(), Vec::new(), false);
        for (id, source) in participants {
            let Some(widget) = source.upgrade().filter(|w| !w.is_destroyed()) else { continue; };
            if widget.inner.frame.ticks.borrow().is_empty() { continue; }
            if widget.frame_owner()?.is_some_and(|o| o.shares_state_with(self)) {
                needed |= widget.tick_admitted_by(self, &clock);
                current.insert(id, source);
            } else { foreign.push(widget); }
        }
        let changed = {
            let mut binding = self.inner.frame.binding.borrow_mut();
            let binding = binding.as_mut().ok_or_else(err_unavail)?;
            binding.participants = current;
            std::mem::replace(&mut binding.updating, needed) != needed
        };
        if changed {
            let result = if needed { clock.begin_updating() } else { clock.end_updating() };
            if result.is_err() && needed && let Some(binding) = self.inner.frame.binding.borrow_mut().as_mut()
            { binding.updating = false; }
            result.map_err(|_| err_unavail())?;
        }
        for widget in foreign { widget.synchronize_tick_clock()?; }
        Ok(())
    }

    fn validate_frame_styles(&self, tree: &[WidgetState]) -> Result<(), WidgetError> {
        let work: Vec<_> = tree.iter().map(|w| (w, w.inner.styling.pending_update.get())).collect();
        if work.iter().all(|(_, e)| e.is_none()) { return Ok(()); }
        let mut above: Vec<(&WidgetState, Option<crate::style_context::StyleTraversal>)> = Vec::new();
        let mut result = Ok(());
        for (widget, epoch) in work {
            let parent = widget.container_parent();
            while above.last().is_some_and(|(top, _)| !parent.as_ref().is_some_and(|p| p.shares_state_with(top))) { above.pop(); }
            if let Some(epoch) = epoch.filter(|_| widget.is_effectively_visible()) {
                result = widget.validate_style_update(Some(epoch)).map(drop);
                if result.is_err() { break; }
            }
            above.push((widget, widget.style_traversal()));
        }
        while above.pop().is_some() {}
        result.map_err(|e| self.retain_frame_class_error(err_style(e)))
    }

    fn dispatch_frame_layout(&self, tree: &[WidgetState]) -> Result<(), WidgetError> {
        let mut work = Vec::new();
        for widget in tree {
            let request = {
                let mut p = widget.inner.frame.request.borrow_mut();
                WidgetFrameRequest {
                    resize: p.resize,
                    allocate: p.allocate,
                    allocate_child: p.allocate_child,
                    compute_expand: std::mem::take(&mut p.compute_expand),..WidgetFrameRequest::default()
                }
            };
            if request.resize || request.allocate || request.allocate_child || request.compute_expand {
                work.push((widget.clone(), request));
            }
        }
        if work.is_empty() { return Ok(()); }
        if let Err(error) = self.run_frame_layout(&work) {
            for (widget, request) in &work { widget.restore_frame_request(request); }
            return Err(error);
        }
        for (widget, _) in &work {
            if widget.is_effectively_visible()
                && widget.tagged_container().is_some_and(|c| c.resize_mode() == ContainerResizeMode::Queue && widget.needs_allocate())
            { widget.request_widget_phase(GdkFramePhase::Layout)?; }
        }
        Ok(())
    }

    fn run_frame_layout(&self, work: &[(WidgetState, WidgetFrameRequest)]) -> Result<(), WidgetError> {
        if work.iter().any(|(_, r)| r.compute_expand) {
            for axis in [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical] {
                self.compute_expand(axis).map_err(|e| self.retain_frame_class_error(e))?;
            }
        }
        if !work.iter().any(|(_, r)| r.resize || r.allocate || r.allocate_child) { return Ok(()); }
        for (widget, _) in work {
            if !widget.is_effectively_visible() { continue; }
            let result = match widget.tagged_container() {
                Some(c) if c.resize_frame_pending() => c.dispatch_resize_frame().map_err(err_container_resize),
                Some(c) if c.resize_mode() != ContainerResizeMode::Parent => Ok(()),
                _ => widget.check_resize_or_allocate(),
            };
            result.map_err(|e| self.retain_frame_class_error(e))?;
        }
        Ok(())
    }

    fn restore_frame_request(&self, request: &WidgetFrameRequest) {
        if self.is_destroyed() { return; }
        if request.resize || request.allocate { self.inner.allocation_needed.set(true); }
        let mut pending = self.inner.frame.request.borrow_mut();
        pending.resize |= request.resize;
        pending.allocate |= request.allocate;
        pending.allocate_child |= request.allocate_child;
        pending.compute_expand |= request.compute_expand;
    }

    fn dispatch_frame_ticks(&self, clock: &GdkFrameClock, tree: &[WidgetState]) -> Result<(), WidgetError> {
        let sources: Vec<_> = tree.iter()
            .map(|w| (w, w.inner.frame.ticks.borrow().keys().rev().copied().collect::<Vec<_>>())).collect();
        for (widget, ids) in sources {
            for id in ids {
                if !widget.tick_admitted_by(self, clock) { break; }
                let Some(callback) = widget.inner.frame.ticks.borrow().get(&id).cloned() else { continue; };
                if !callback(&WidgetTick { widget: widget.clone(), clock: clock.clone() }) { widget.remove_tick_callback(id); }
            }
        }
        self.synchronize_bound_tick_clock()
    }

    fn raster_damage_origin(&self, widget: &WidgetState, clip: &mut Option<PixelRect>) -> Option<(i64, i64)> {
        if self.shares_state_with(widget) { return Some((0, 0)); }
        let mut chain = vec![widget.clone()];
        while !chain.last()?.shares_state_with(self) { chain.push(chain.last()?.checked_container_parent().ok()??); }
        raster_allocation_offset(&chain, clip)
    }

    fn dispatch_frame_paint(&self, tree: &[WidgetState]) -> Result<(), WidgetError> {
        let Some(target) = self.inner.frame.binding.borrow().as_ref().and_then(|b| b.target.clone()) else {
            return self.dispatch_native_frame_paint(tree);
        };
        let work: Vec<_> = tree.iter().filter_map(|w| {
                let mut p = w.inner.frame.request.borrow_mut();
                let whole = std::mem::take(&mut p.whole_damage);
                let rects = std::mem::take(&mut p.damage);
                let alloc_rects = std::mem::take(&mut p.allocation_damage);
                (whole || !rects.is_empty() || !alloc_rects.is_empty())
                    .then(|| (w.clone(), whole, rects, alloc_rects))
            }).collect();
        if work.is_empty() { return Ok(()); }
        let mut damage = GdkWindowRegion::default();
        for (widget, whole, rectangles, alloc_rectangles) in &work {
            if *whole && widget.shares_state_with(self) {
                damage = GdkWindowRegion::new([target.clip]);
                break;
            }
            let mut limit = Some(target.clip);
            let Some((x, y)) = self.raster_damage_origin(widget, &mut limit) else { damage = GdkWindowRegion::new([target.clip]); break; };
            let Some(limit) = limit else { continue; };
            let mut add = |rect: GdkRectangle, dx: i64, dy: i64| {
                if let Some(clip) = pixel_rect(&rect).and_then(|r| r.translated(dx, dy)).ok().and_then(|r| r.intersection(limit)) {
                    damage.union_rectangle(clip);
                }
            };
            let alloc = widget.allocation();
            let clip_origin_x = x - i64::from(alloc.x);
            let clip_origin_y = y - i64::from(alloc.y);
            if *whole {
                add(widget.clip(), clip_origin_x, clip_origin_y);
            } else {
                for rect in rectangles { add(*rect, x, y); }
            }
            for rect in alloc_rectangles {
                add(*rect, clip_origin_x, clip_origin_y);
            }
        }
        #[cfg(feature = "render-diagnostics")]
        if !damage.is_empty() {
            RenderCounts::record(|c| {
                c.offscreen_paints += 1;
                for rect in damage.rectangles() {
                    c.damaged_pixels += u64::from(rect.width()) * u64::from(rect.height());
                }
            });
        }
        let result = damage.rectangles().iter().try_for_each(|&clip| {
            self.draw(&WidgetDrawContext { clip, ..target.clone() }).map(drop)
        });
        if result.is_err() {
            for (widget, whole, rectangles, alloc_rectangles) in work {
                if widget.is_destroyed() { continue; }
                let mut p = widget.inner.frame.request.borrow_mut();
                if whole { p.whole_damage = true; p.damage.clear(); }
                else if !p.whole_damage { p.damage.extend(rectangles); }
                p.allocation_damage.extend(alloc_rectangles);
            }
        }
        result
    }

    fn dispatch_native_frame_paint(&self, tree: &[WidgetState]) -> Result<(), WidgetError> {
        let Some(window) = self.get_window().filter(|_| self.get_realized() && !self.in_raster_toplevel()) else { return Ok(()); };
        if let Some(binding) = self.inner.frame.binding.borrow_mut().as_mut() && binding.paint.is_some()
        { binding.paint_deferred = true; return Ok(()); }
        let context = self.native_work_context()?;
        let mut groups: Vec<(WidgetState, Vec<GdkRectangle>)> = Vec::new();
        for widget in tree {
            let (whole, rects, alloc_rects) = {
                let mut p = widget.inner.frame.request.borrow_mut();
                (
                    std::mem::take(&mut p.whole_damage),
                    std::mem::take(&mut p.damage),
                    std::mem::take(&mut p.allocation_damage),
                )
            };
            if (!whole && rects.is_empty() && alloc_rects.is_empty()) || !widget.get_mapped() || widget.get_window().is_none() { continue; }
            let mut damage = if whole {
                vec![widget.clip()]
            } else {
                let alloc = widget.allocation();
                rects.iter().map(|r| GdkRectangle { x: r.x.saturating_add(alloc.x), y: r.y.saturating_add(alloc.y), ..*r }).collect()
            };
            damage.extend(alloc_rects);
            let shared = groups.iter_mut().find(|(owner, _)| {
                !widget.get_has_window() && !owner.get_has_window()
                    && owner.get_window().zip(widget.get_window()).is_some_and(|(l, r)| l.shares_object_with(&r))
            });
            match shared {
                Some((_, list)) => list.extend(damage),
                None => groups.push((widget.clone(), damage)),
            }
        }
        let worker = window.native_display().worker();
        let paint = async move {
            for (widget, damage) in groups {
                if widget.is_drawable() { widget.invalidate_damage(&damage, WindowDamageRecursion::AllWindows, true).await?; }
            }
            window.process_updates(true).await.map_err(ToolkitError::from)
        };
        let Some(context) = context else {
            return worker.wait_native(paint).map_err(err_worker).and_then(|r| r)
                .map_err(|e| self.retain_frame_class_error(err_native_wrap(e)));
        };
        let owner = self.downgrade();
        let id = context.spawn_local(async move {
            let result = paint.await;
            let Some(owner) = owner.upgrade() else { return };
            let mut deferred = None;
            if let Some(binding) = owner.inner.frame.binding.borrow_mut().as_mut() {
                binding.paint = None;
                if std::mem::take(&mut binding.paint_deferred) { deferred = Some(binding.clock.clone()); }
            }
            if let Some(clock) = deferred {
                let _ = clock.request_phase(GdkFramePhases::phase(GdkFramePhase::Paint));
                let _ = clock.flush_input_frame();
            }
            if let Err(error) = result {
                let err = owner.retain_frame_class_error(err_native_wrap(error));
                owner.inner.frame.error.set(Some(err));
            }
        });
        if let Some(binding) = self.inner.frame.binding.borrow_mut().as_mut() {
            binding.paint = Some(WidgetNativeTask { context: context.downgrade(), id });
        }
        Ok(())
    }

    pub fn compute_expand(&self, axis: WidgetLayoutAxis) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        if !self.is_visible() { return Ok(false); }
        let frame = &self.inner.frame;
        if frame.need_compute_expand.replace(false) {
            let policy = self.layout_properties();
            let (h, v) = (policy.horizontal_expansion, policy.vertical_expansion);
            let mut result = (false, false);
            if !(h.explicitly_set && v.explicitly_set) {
                if let Err(err) = self.call_class(|c| c.compute_expand(self, &mut result.0, &mut result.1)).and_then(|r| r) {
                    frame.need_compute_expand.set(true);
                    return Err(err);
                }
            }
            if h.explicitly_set { result.0 = h.requested; }
            if v.explicitly_set { result.1 = v.requested; }
            frame.computed_expand.set(result);
        }
        let result = frame.computed_expand.get();
        Ok(if axis == WidgetLayoutAxis::Horizontal { result.0 } else { result.1 })
    }

    pub(super) fn compute_expand_default(&self, horizontal: &mut bool, vertical: &mut bool) -> Result<(), ToolkitError> {
        let Some(object) = self.owned_body() else { return Ok(()); };
        for child in object.all_children().map_err(|_| err_unavail())?.iter() {
            let w = child.widget_state();
            if !*horizontal { *horizontal = w.compute_expand(WidgetLayoutAxis::Horizontal)?; }
            if !*vertical { *vertical = w.compute_expand(WidgetLayoutAxis::Vertical)?; }
        }
        Ok(())
    }
}

enum NativeDrawTarget<'a> {
    Frame { frame: &'a GdkDrawingContext, limit: Option<&'a GdkWindowRegion> },
    Direct { drawing: &'a GdkDirectDrawing, clip: GdkWindowRegion, alpha: bool },
}

impl NativeDrawTarget<'_> {
    fn window(&self) -> Result<GdkWindow, ToolkitError> {
        match self {
            Self::Frame { frame, .. } => Ok(frame.get_window()),
            Self::Direct { drawing, .. } => drawing.window().ok_or_else(|| {
                ToolkitError::new(ErrorDomain::Window, ErrorKind::Destroyed, "gdk window: destroyed")
            }),
        }
    }

    fn frame(&self) -> Option<&GdkDrawingContext> {
        match self { Self::Frame { frame, .. } => Some(frame), Self::Direct { .. } => None }
    }

    fn clip(&self) -> GdkWindowRegion {
        match self {
            Self::Frame { frame, limit: Some(limit) } => frame.drawable_clip().intersection_region(limit),
            Self::Frame { frame, limit: None } => frame.drawable_clip(),
            Self::Direct { clip, .. } => clip.clone(),
        }
    }

    fn dimensions(&self) -> Result<PixelDimensions, ToolkitError> {
        match self {
            Self::Frame { frame, .. } => frame.raster_dimensions(),
            Self::Direct { drawing, .. } => Ok(drawing.dimensions()),
        }
    }

    fn has_alpha(&self) -> Result<bool, ToolkitError> {
        match self {
            Self::Frame { frame, .. } => frame.raster_has_alpha(),
            Self::Direct { alpha, .. } => Ok(*alpha),
        }
    }

    fn with_surface(&self, clip: &GdkWindowRegion, op: impl FnOnce(&mut CpuSurface) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        match self {
            Self::Frame { frame, .. } => frame.with_raster_surface(|s, _| op(s)),
            Self::Direct { drawing, .. } => drawing.with_surface(clip, op),
        }
    }
}

fn raster_allocation_offset(chain: &[WidgetState], limit: &mut Option<PixelRect>) -> Option<(i64, i64)> {
    let first = chain.first()?.allocation();
    let mut offset = (0i64, 0i64);
    for pair in chain.windows(2).rev() {
        let (child, parent) = (&pair[0], &pair[1]);
        if let Some(clip) = *limit && let Some(bounds) = parent.inner.class.raster_child_clip() {
            *limit = clip.intersection(bounds.translated(offset.0, offset.1).ok()?);
        }
        let origin = parent.inner.class.raster_child_window_origin(parent, child)?;
        offset.0 += i64::from(origin.x);
        offset.1 += i64::from(origin.y);
        if parent.get_has_window() && matches!(parent.checked_container_parent(), Ok(Some(_))) {
            let alloc = parent.allocation();
            offset.0 += i64::from(alloc.x);
            offset.1 += i64::from(alloc.y);
        }
    }
    Some((offset.0 + i64::from(first.x), offset.1 + i64::from(first.y)))
}

fn aligned_contour_bounds(pts: &[PathPoint]) -> Option<(f64, f64, f64, f64)> {
    let pts = if pts.len() == 5 && pts[0] == pts[4] { &pts[..4] } else { pts };
    if pts.len() != 4 { return None; }
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..4 {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        if a.x().fract() != 0.0 || a.y().fract() != 0.0 || (a.y() == b.y()) == (a.x() == b.x()) { return None; }
        min_x = min_x.min(a.x());
        max_x = max_x.max(a.x());
        min_y = min_y.min(a.y());
        max_y = max_y.max(a.y());
    }
    Some((min_x, min_y, max_x, max_y))
}

fn push_clipped_aligned_rect(
    out: &mut Vec<(PixelRect, RgbaPixel)>,
    mut min_x: f64,
    mut min_y: f64,
    mut max_x: f64,
    mut max_y: f64,
    clip: Option<VectorClipRect>,
    pixel: RgbaPixel,
) -> Option<()> {
    if let Some(clip) = clip {
        let [cx0, cy0, cx1, cy1] = clip.bounds();
        if cx0.fract() != 0.0 || cy0.fract() != 0.0 || cx1.fract() != 0.0 || cy1.fract() != 0.0 { return None; }
        min_x = min_x.max(cx0);
        min_y = min_y.max(cy0);
        max_x = max_x.min(cx1);
        max_y = max_y.min(cy1);
    }
    if max_x <= min_x || max_y <= min_y { return Some(()); }
    let w = u32::try_from((max_x - min_x) as i64).ok()?;
    let h = u32::try_from((max_y - min_y) as i64).ok()?;
    out.push((PixelRect::new(min_x as i64, min_y as i64, w, h).ok()?, pixel));
    Some(())
}

fn extract_aligned_solid_rects(fills: &[VectorClippedPaintFill], compositing: VectorCompositing) -> Option<Vec<(PixelRect, RgbaPixel)>> {
    let mut out = Vec::with_capacity(fills.len());
    for item in fills {
        let VectorPaint::Solid(color) = item.fill.paint else { return None; };
        let pixel = color.convert(RgbProfile::Srgb).color.to_pixel();
        if pixel.alpha == 0 { continue; }
        if pixel.alpha < u8::MAX && compositing == VectorCompositing::LinearSamples { return None; }
        match item.fill.path.contours().len() {
            1 => {
                let (x0, y0, x1, y1) = aligned_contour_bounds(item.fill.path.contour_points(0)?)?;
                push_clipped_aligned_rect(&mut out, x0, y0, x1, y1, item.clip, pixel)?;
            }
            2 if item.fill.rule == PathFillRule::EvenOdd => {
                let a = aligned_contour_bounds(item.fill.path.contour_points(0)?)?;
                let b = aligned_contour_bounds(item.fill.path.contour_points(1)?)?;
                let (outer, inner) = if a.0 <= b.0 && a.1 <= b.1 && a.2 >= b.2 && a.3 >= b.3 {
                    (a, b)
                } else if b.0 <= a.0 && b.1 <= a.1 && b.2 >= a.2 && b.3 >= a.3 {
                    (b, a)
                } else { return None; };
                push_clipped_aligned_rect(&mut out, outer.0, outer.1, outer.2, inner.1, item.clip, pixel)?;
                push_clipped_aligned_rect(&mut out, outer.0, inner.3, outer.2, outer.3, item.clip, pixel)?;
                push_clipped_aligned_rect(&mut out, outer.0, inner.1, inner.0, inner.3, item.clip, pixel)?;
                push_clipped_aligned_rect(&mut out, inner.2, inner.1, outer.2, inner.3, item.clip, pixel)?;
            }
            _ => return None,
        }
    }
    Some(out)
}

#[inline]
fn blend_pixel_over(dst: RgbaPixel, src: RgbaPixel, cov: f64) -> RgbaPixel {
    let a = ((f64::from(src.alpha) * cov).round() as i32).clamp(0, 255) as u32;
    if a == 0 { return dst; }
    if a == 255 { return RgbaPixel::new(src.red, src.green, src.blue, 255); }
    let inv = 255 - a;
    let out_a = a + (u32::from(dst.alpha) * inv + 127) / 255;
    if out_a == 0 { return RgbaPixel::TRANSPARENT; }
    let mix = |sc: u8, dc: u8| -> u8 {
        let num = u32::from(sc) * a + (u32::from(dc) * u32::from(dst.alpha) * inv + 127) / 255;
        ((num + out_a / 2) / out_a).min(255) as u8
    };
    RgbaPixel::new(mix(src.red, dst.red), mix(src.green, dst.green), mix(src.blue, dst.blue), out_a.min(255) as u8)
}

fn rasterize_rounded_box_cpu(
    target: &mut CpuSurface,
    rect: PixelRect,
    visible: PixelRect,
    radii: [f64; 4], // [tl, tr, br, bl]
    bg: RgbaPixel,
    bw: f64,
    border: RgbaPixel,
) {
    let (rx0, ry0, rx1, ry1) = (rect.x(), rect.y(), rect.right(), rect.bottom());
    let bw_i = bw.ceil() as i64;
    let top_band = radii[0].max(radii[1]).ceil().max(bw) as i64;
    let bot_band = radii[2].max(radii[3]).ceil().max(bw) as i64;

    let fill_clamped = |surface: &mut CpuSurface, x0: i64, y0: i64, x1: i64, y1: i64, color: RgbaPixel| {
        if color.alpha == 0 { return; }
        let (cx0, cy0, cx1, cy1) = (x0.max(visible.x()), y0.max(visible.y()), x1.min(visible.right()), y1.min(visible.bottom()));
        if cx1 <= cx0 || cy1 <= cy0 { return; }
        if let Ok(area) = PixelRect::new(cx0, cy0, (cx1 - cx0) as u32, (cy1 - cy0) as u32) {
            if color.alpha == u8::MAX {
                surface.fill_rect(area, color);
            } else {
                for y in cy0..cy1 {
                    for x in cx0..cx1 {
                        if let Some(dst) = surface.pixel(x as u32, y as u32) {
                            let _ = surface.set_pixel(x as u32, y as u32, blend_pixel_over(dst, color, 1.0));
                        }
                    }
                }
            }
        }
    };

    let mid_y0 = (ry0 + top_band).min(ry1);
    let mid_y1 = (ry1 - bot_band).max(mid_y0);
    if mid_y1 > mid_y0 {
        if bw_i > 0 && border.alpha != 0 {
            fill_clamped(target, rx0, mid_y0, (rx0 + bw_i).min(rx1), mid_y1, border);
            fill_clamped(target, (rx1 - bw_i).max(rx0), mid_y0, rx1, mid_y1, border);
        }
        let ix0 = (rx0 + bw_i).min(rx1);
        fill_clamped(target, ix0, mid_y0, (rx1 - bw_i).max(ix0), mid_y1, bg);
    }

    let paint_band = |surface: &mut CpuSurface, y0: i64, y1: i64, left_r: f64, right_r: f64, is_top: bool| {
        let (cy0, cy1) = (y0.max(visible.y()), y1.min(visible.bottom()));
        if cy1 <= cy0 { return; }
        let flat_x0 = (rx0 + left_r.ceil().max(bw) as i64).min(rx1);
        let flat_x1 = (rx1 - right_r.ceil().max(bw) as i64).max(flat_x0);
        if flat_x1 > flat_x0 {
            if is_top {
                if bw_i > 0 && border.alpha != 0 { fill_clamped(surface, flat_x0, y0, flat_x1, (y0 + bw_i).min(y1), border); }
                fill_clamped(surface, flat_x0, (y0 + bw_i).min(y1), flat_x1, y1, bg);
            } else {
                let by0 = (y1 - bw_i).max(y0);
                fill_clamped(surface, flat_x0, y0, flat_x1, by0, bg);
                if bw_i > 0 && border.alpha != 0 { fill_clamped(surface, flat_x0, by0, flat_x1, y1, border); }
            }
        }
        for (x0, x1, radius, is_left) in [(rx0, flat_x0, left_r, true), (flat_x1, rx1, right_r, false)] {
            let (cx0, cx1) = (x0.max(visible.x()), x1.min(visible.right()));
            if cx1 <= cx0 { continue; }
            let cx = if is_left { rx0 as f64 + radius } else { rx1 as f64 - radius };
            let cy = if is_top { ry0 as f64 + radius } else { ry1 as f64 - radius };
            let inner_r = (radius - bw).max(0.0);
            for y in cy0..cy1 {
                let py = y as f64 + 0.5;
                let dy = if is_top { (cy - py).max(0.0) } else { (py - cy).max(0.0) };
                for x in cx0..cx1 {
                    let px = x as f64 + 0.5;
                    let dx = if is_left { (cx - px).max(0.0) } else { (px - cx).max(0.0) };
                    let outer_cov = if radius > 0.0 && dx > 0.0 && dy > 0.0 {
                        (0.5 - ((dx * dx + dy * dy).sqrt() - radius)).clamp(0.0, 1.0)
                    } else { 1.0 };
                    if outer_cov <= 0.0 { continue; }
                    let mut dst = surface.pixel(x as u32, y as u32).unwrap_or(RgbaPixel::TRANSPARENT);
                    if bw > 0.0 && border.alpha != 0 {
                        let inner_cov = if inner_r > 0.0 && dx > 0.0 && dy > 0.0 {
                            (0.5 - ((dx * dx + dy * dy).sqrt() - inner_r)).clamp(0.0, 1.0)
                        } else {
                            let edge_x = if is_left { px - rx0 as f64 } else { rx1 as f64 - px };
                            let edge_y = if is_top { py - ry0 as f64 } else { ry1 as f64 - py };
                            (edge_x.min(edge_y) - bw + 0.5).clamp(0.0, 1.0)
                        };
                        let bg_cov = inner_cov.min(outer_cov);
                        let border_cov = (outer_cov - bg_cov).max(0.0);
                        // Fill and border occupy disjoint parts of a pixel. Account for
                        // the following source-over step so it cannot attenuate the fill twice.
                        if bg_cov > 0.0 && bg.alpha != 0 {
                            let remaining = 1.0 - border_cov * (f64::from(border.alpha) / 255.0);
                            dst = blend_pixel_over(dst, bg, bg_cov / remaining);
                        }
                        if border_cov > 0.0 { dst = blend_pixel_over(dst, border, border_cov); }
                    } else if bg.alpha != 0 {
                        dst = blend_pixel_over(dst, bg, outer_cov);
                    }
                    let _ = surface.set_pixel(x as u32, y as u32, dst);
                }
            }
        }
    };

    paint_band(target, ry0, mid_y0, radii[0], radii[1], true);
    paint_band(target, mid_y1, ry1, radii[3], radii[2], false);
}

fn scale_clamp_radii(radii: [f64; 4], scale: f64, w: f64, h: f64) -> [f64; 4] {
    let r = radii.map(|v| (v.max(0.0) * scale).min(w * 0.5).min(h * 0.5));
    let mut factor = 1.0_f64;
    for (sum, span) in [(r[0] + r[1], w), (r[3] + r[2], w), (r[0] + r[3], h), (r[1] + r[2], h)] {
        if sum > span && sum > 0.0 { factor = factor.min(span / sum); }
    }
    r.map(|v| v * factor)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_rounded_gradient_cpu(
    target: &mut CpuSurface,
    rect: PixelRect,
    visible: PixelRect,
    radii: [f64; 4], // [tl, tr, br, bl]
    top: RgbaPixel,
    mid: RgbaPixel,
    bottom: RgbaPixel,
    start: [f64; 2],
    end: [f64; 2],
    mid_stop: f64,
) {
    let lerp_ch = |a: u8, b: u8, t: f64| -> u8 {
        (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round().clamp(0.0, 255.0) as u8
    };
    let lerp_px = |a: RgbaPixel, b: RgbaPixel, t: f64| -> RgbaPixel {
        RgbaPixel::new(
            lerp_ch(a.red, b.red, t),
            lerp_ch(a.green, b.green, t),
            lerp_ch(a.blue, b.blue, t),
            lerp_ch(a.alpha, b.alpha, t),
        )
    };
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let length_sq = (dx * dx + dy * dy).max(f64::EPSILON);
    let sample = |x: i64, y: i64| -> RgbaPixel {
        let t = (((x as f64 + 0.5 - start[0]) * dx + (y as f64 + 0.5 - start[1]) * dy) / length_sq).clamp(0., 1.);
        if t <= mid_stop {
            lerp_px(top, mid, t / mid_stop)
        } else {
            lerp_px(mid, bottom, (t - mid_stop) / (1.0 - mid_stop))
        }
    };

    let (rx0, ry0, rx1, ry1) = (rect.x(), rect.y(), rect.right(), rect.bottom());
    let top_band = radii[0].max(radii[1]).ceil() as i64;
    let bot_band = radii[2].max(radii[3]).ceil() as i64;
    let mid_y0 = (ry0 + top_band).min(ry1);
    let mid_y1 = (ry1 - bot_band).max(mid_y0);

    let fill_row_span = |surface: &mut CpuSurface, y: i64, x0: i64, x1: i64, color: RgbaPixel| {
        if color.alpha == 0 { return; }
        let (cx0, cx1) = (x0.max(visible.x()), x1.min(visible.right()));
        if cx1 <= cx0 { return; }
        if let Some(row) = surface.row_mut(cx0 as u32, y as u32, (cx1 - cx0) as usize) {
            if dx != 0. {
                for (i, dst) in row.iter_mut().enumerate() {
                    *dst = sample(cx0 + i as i64, y);
                }
            } else if color.alpha == u8::MAX {
                row.fill(color);
            } else {
                for dst in row {
                    *dst = blend_pixel_over(*dst, color, 1.0);
                }
            }
        }
    };

    for y in visible.y()..visible.bottom() {
        let color = sample(rx0, y);
        if color.alpha == 0 { continue; }
        if y >= mid_y0 && y < mid_y1 {
            fill_row_span(target, y, rx0, rx1, color);
            continue;
        }
        let is_top = y < mid_y0;
        let (left_r, right_r) = if is_top { (radii[0], radii[1]) } else { (radii[3], radii[2]) };
        let flat_x0 = (rx0 + left_r.ceil() as i64).min(rx1);
        let flat_x1 = (rx1 - right_r.ceil() as i64).max(flat_x0);
        fill_row_span(target, y, flat_x0, flat_x1, color);
        let py = y as f64 + 0.5;
        for (x0, x1, radius, is_left) in [(rx0, flat_x0, left_r, true), (flat_x1, rx1, right_r, false)] {
            let (cx0, cx1) = (x0.max(visible.x()), x1.min(visible.right()));
            if cx1 <= cx0 { continue; }
            let cx = if is_left { rx0 as f64 + radius } else { rx1 as f64 - radius };
            let cy = if is_top { ry0 as f64 + radius } else { ry1 as f64 - radius };
            let dy = if is_top { (cy - py).max(0.0) } else { (py - cy).max(0.0) };
            for x in cx0..cx1 {
                let px = x as f64 + 0.5;
                let dx = if is_left { (cx - px).max(0.0) } else { (px - cx).max(0.0) };
                let cov = if radius > 0.0 && dx > 0.0 && dy > 0.0 {
                    (0.5 - ((dx * dx + dy * dy).sqrt() - radius)).clamp(0.0, 1.0)
                } else { 1.0 };
                if cov <= 0.0 { continue; }
                if let Some(dst) = target.pixel(x as u32, y as u32) {
                    let _ = target.set_pixel(x as u32, y as u32, blend_pixel_over(dst, sample(x, y), cov));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../drawing_tests/unit/widget/frame_drawing.rs"]
mod drawing_tests;
