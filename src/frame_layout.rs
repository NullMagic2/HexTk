//! Frame and AspectFrame geometry and contextual request orchestration.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{
    AspectFramePolicy, DEFAULT_FRAME_ASPECT_RATIO, Frame, FrameChildId, FrameLabelAlignment,
    FrameSlot, FrameSnapshot, MAX_FRAME_ASPECT_RATIO, MIN_FRAME_ASPECT_RATIO,
};
use crate::geometry::PixelRect;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::WeakOwnedWidget;

const ASPECT_EXTENT_ROUNDING_OFFSET: f64 = 0.5;
const DEFAULT_CAPTION_EDGE_INSET: i32 = 20;

fn overflow() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "frame layout: arithmetic overflow")
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameInsets { pub left: i32, pub right: i32, pub top: i32, pub bottom: i32 }
impl FrameInsets {
    fn axis(self, axis: WidgetLayoutAxis) -> Result<i32, ToolkitError> {
        match axis { WidgetLayoutAxis::Horizontal => self.left.checked_add(self.right), WidgetLayoutAxis::Vertical => self.top.checked_add(self.bottom) }.ok_or_else(overflow)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameBoxMetrics { pub extents: FrameInsets, pub minimum_width: u32, pub minimum_height: u32 }
impl FrameBoxMetrics {
    fn validate(self) -> Result<(), ToolkitError> {
        self.extents.axis(WidgetLayoutAxis::Horizontal)?;
        self.extents.axis(WidgetLayoutAxis::Vertical)?;
        if self.minimum_width > MAX_PIXEL_COUNT || self.minimum_height > MAX_PIXEL_COUNT { return Err(overflow()); }
        Ok(())
    }
    fn minimum(self, axis: WidgetLayoutAxis) -> u32 {
        match axis { WidgetLayoutAxis::Horizontal => self.minimum_width, WidgetLayoutAxis::Vertical => self.minimum_height }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameRectangle { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }
impl FrameRectangle {
    fn checked(x: i64, y: i64, w: i64, h: i64) -> Result<Self, ToolkitError> {
        let c = |v: i64| i32::try_from(v).map_err(|_| overflow());
        let r = Self { x: c(x)?, y: c(y)?, width: c(w)?, height: c(h)? };
        c(x + w)?; c(y + h)?;
        Ok(r)
    }
    pub fn pixel_rect(self) -> Result<PixelRect, ToolkitError> {
        if self.width < 0 || self.height < 0 {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "frame layout: negative extent"));
        }
        PixelRect::new(i64::from(self.x), i64::from(self.y), self.width as u32, self.height as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameComputedChild { pub rectangle: FrameRectangle, pub reserved_label_height: u32, pub aspect_ratio: Option<f64> }

#[derive(Clone, Debug, PartialEq)]
pub struct FrameAllocation {
    pub child_box: FrameRectangle,
    pub label: Option<FrameRectangle>,
    pub border_box: FrameRectangle,
    pub content: Option<FrameRectangle>,
    pub reserved_label_height: u32,
    pub allocated_label_height: u32,
    pub aspect_ratio: Option<f64>,
}

fn truncate(v: f32) -> Result<i32, ToolkitError> {
    let v = f64::from(v.trunc());
    if v.is_finite() && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) { Ok(v as i32) } else { Err(overflow()) }
}

#[derive(Clone, Copy)]
pub struct FrameLayout {
    alignment: FrameLabelAlignment,
    aspect: Option<AspectFramePolicy>,
    metrics: FrameBoxMetrics,
    direction: WidgetLayoutDirection,
    caption_inset: i32,
}

impl FrameLayout {
    pub fn new(alignment: FrameLabelAlignment, aspect: Option<AspectFramePolicy>, metrics: FrameBoxMetrics, direction: WidgetLayoutDirection) -> Result<Self, ToolkitError> {
        Self::with_caption_inset(alignment, aspect, metrics, direction, DEFAULT_CAPTION_EDGE_INSET)
    }

    pub(crate) fn with_caption_inset(
        alignment: FrameLabelAlignment,
        aspect: Option<AspectFramePolicy>,
        metrics: FrameBoxMetrics,
        direction: WidgetLayoutDirection,
        caption_inset: i32,
    ) -> Result<Self, ToolkitError> {
        metrics.validate()?;
        Ok(Self { alignment, aspect, metrics, direction, caption_inset: caption_inset.max(0) })
    }

    pub fn measure(&self, axis: WidgetLayoutAxis, content: Option<RequestedSize>, label: Option<RequestedSize>) -> Result<RequestedSize, ToolkitError> {
        let content = content.unwrap_or(RequestedSize::new(0, 0)?);
        let extra = i64::from(self.metrics.extents.axis(axis)?);
        let floor = self.metrics.minimum(axis);
        let mut min = (i64::from(content.minimum().max(floor)) + extra).max(0);
        let mut nat = (i64::from(content.natural().max(floor)) + extra).max(0);
        if let Some(label) = label {
            match axis {
                WidgetLayoutAxis::Horizontal => {
                    let side_pad = i64::from(self.caption_inset) * 2;
                    min = min.max(i64::from(label.minimum()) + side_pad);
                    nat = nat.max(i64::from(label.natural()) + side_pad);
                }
                WidgetLayoutAxis::Vertical => {
                    min += i64::from(label.minimum());
                    nat += i64::from(label.natural());
                }
            }
        }
        let c = |v: i64| u32::try_from(v).map_err(|_| overflow());
        RequestedSize::new(c(min)?, c(nat)?)
    }

    pub fn compute_child_box(
        &self, bounds: PixelRect, reserved_label_height: u32, content_visible: bool, child_minimum: Option<(u32, u32)>,
    ) -> Result<(FrameRectangle, Option<f64>), ToolkitError> {
        let res = i64::from(reserved_label_height);
        let full = FrameRectangle::checked(bounds.x(), bounds.y() + res, i64::from(bounds.width()).max(1), (i64::from(bounds.height()) - res).max(1))?;
        let Some(policy) = self.aspect.filter(|_| content_visible) else { return Ok((full, None)); };
        let ratio = if policy.obey_child() {
            match child_minimum.ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "frame layout: missing child minimum"))? {
                (w, h) if h != 0 => (f64::from(w) / f64::from(h)).max(MIN_FRAME_ASPECT_RATIO),
                (w, _) if w != 0 => MAX_FRAME_ASPECT_RATIO,
                _ => f64::from(DEFAULT_FRAME_ASPECT_RATIO),
            }
        } else { f64::from(policy.ratio()) };
        let (fw, fh) = (f64::from(full.width), f64::from(full.height));
        let (w, h) = if ratio * fh > fw { (fw, (fw / ratio + ASPECT_EXTENT_ROUNDING_OFFSET).trunc()) }
            else { ((ratio * fh + ASPECT_EXTENT_ROUNDING_OFFSET).trunc(), fh) };
        let range = 0.0..=f64::from(i32::MAX);
        if !range.contains(&w) || !range.contains(&h) { return Err(overflow()); }
        let (w, h) = (w as i32, h as i32);
        let x = truncate(full.x as f32 + (full.width - w) as f32 * policy.x())?;
        let y = truncate(full.y as f32 + (full.height - h) as f32 * policy.y())?;
        Ok((FrameRectangle::checked(x.into(), y.into(), w.into(), h.into())?, Some(ratio)))
    }

    pub fn allocate(&self, computed: FrameComputedChild, title: Option<(u32, u32)>, content_visible: bool) -> Result<FrameAllocation, ToolkitError> {
        let cb = computed.rectangle;
        cb.pixel_rect()?;
        let (x, y, w, h) = (i64::from(cb.x), i64::from(cb.y), i64::from(cb.width), i64::from(cb.height));
        let (mut label, mut alloc_h) = (None, 0);
        if let Some((tw, th)) = title {
            let xa = match self.direction { WidgetLayoutDirection::LeftToRight => self.alignment.x(), WidgetLayoutDirection::RightToLeft => 1.0 - self.alignment.x() };
            let max_inset = ((w - i64::from(tw)).max(0) / 2).min(i64::from(self.caption_inset));
            let usable = (w - max_inset * 2 - i64::from(tw)).max(0);
            let tx = truncate(cb.x as f32 + max_inset as f32 + usable as f32 * xa)?;
            label = Some(FrameRectangle::checked(tx.into(), y - i64::from(th), tw.into(), th.into())?);
            alloc_h = th;
        }
        let hextra = i64::from(truncate((1.0 - self.alignment.y()) * alloc_h as f32)?);
        let border_box = FrameRectangle::checked(x, y - hextra, w, h + hextra)?;
        let content = if content_visible {
            let ex = self.metrics.extents;
            let gw = (i64::from(border_box.width) - i64::from(ex.axis(WidgetLayoutAxis::Horizontal)?)).max(0);
            let gh = (i64::from(border_box.height) - i64::from(ex.axis(WidgetLayoutAxis::Vertical)?)).max(0);
            Some(FrameRectangle::checked(i64::from(border_box.x) + i64::from(ex.left), i64::from(border_box.y) + i64::from(ex.top) + hextra, gw, (gh - hextra).max(0))?)
        } else { None };
        Ok(FrameAllocation { child_box: cb, label, border_box, content, reserved_label_height: computed.reserved_label_height, allocated_label_height: alloc_h, aspect_ratio: computed.aspect_ratio })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameChildMeasureSpec { pub id: FrameChildId, pub mode: WidgetRequestMode }

#[derive(Clone)]
pub struct FrameMeasureQuery {
    #[allow(dead_code)] pub id: FrameChildId,
    #[allow(dead_code)] pub slot: FrameSlot,
    pub object: WeakOwnedWidget,
    pub axis: WidgetLayoutAxis,
    pub for_size: Option<u32>,
    #[allow(dead_code)] pub mode: WidgetRequestMode,
}

type MeasureProvider<'a> = &'a mut dyn FnMut(&FrameMeasureQuery) -> Result<RequestedSize, ToolkitError>;

struct Operation<'a> {
    context: &'a FrameMeasureContext,
    provider: MeasureProvider<'a>,
    cache: Vec<((FrameChildId, WidgetLayoutAxis, Option<u32>), RequestedSize)>,
}

impl Operation<'_> {
    fn visible(&self, slot: FrameSlot) -> bool {
        self.context.snapshot.children[slot.index()].as_ref().is_some_and(|c| c.widget.is_visible())
    }
    fn query(&mut self, slot: FrameSlot, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<RequestedSize, ToolkitError> {
        let Some(child) = self.context.snapshot.children[slot.index()].as_ref().filter(|c| c.widget.is_visible()) else {
            return RequestedSize::new(0, 0);
        };
        let mode = self.context.mode(child.id)?;
        let for_size = for_size.filter(|_| mode != WidgetRequestMode::ConstantSize);
        let key = (child.id, axis, for_size);
        if let Some((_, size)) = self.cache.iter().find(|(k, _)| *k == key) { return Ok(*size); }
        let size = (self.provider)(&FrameMeasureQuery { id: child.id, slot, object: child.object.downgrade(), axis, for_size, mode })?;
        self.cache.push((key, size));
        Ok(size)
    }
    fn minimum_preferred_size(&mut self) -> Result<(u32, u32), ToolkitError> {
        let child = self.context.snapshot.children[FrameSlot::Content.index()].as_ref()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "frame measure: missing child"))?;
        let (h, v) = (WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical);
        if self.context.mode(child.id)? == WidgetRequestMode::HeightForWidth {
            let w = self.query(FrameSlot::Content, h, None)?.minimum();
            Ok((w, self.query(FrameSlot::Content, v, Some(w))?.minimum()))
        } else {
            let ht = self.query(FrameSlot::Content, v, None)?.minimum();
            Ok((self.query(FrameSlot::Content, h, Some(ht))?.minimum(), ht))
        }
    }
    fn label_height(&mut self, width_limit: u32) -> Result<(u32, u32), ToolkitError> {
        let inset = u32::try_from(self.context.layout.caption_inset).unwrap_or(0).saturating_mul(2);
        let avail = if width_limit > inset { width_limit - inset } else { width_limit };
        let nat = self.query(FrameSlot::Label, WidgetLayoutAxis::Horizontal, None)?.natural();
        let w = avail.min(nat).max(1.min(width_limit));
        Ok((w, self.query(FrameSlot::Label, WidgetLayoutAxis::Vertical, Some(w))?.minimum()))
    }
    fn compute_child(&mut self, bounds: PixelRect) -> Result<FrameComputedChild, ToolkitError> {
        let ctx = self.context;
        ctx.frame.dispatch_compute_child_allocation(bounds, &mut || {
            let vis = self.visible(FrameSlot::Content);
            let child_min = if ctx.snapshot.aspect.is_some_and(|p| p.obey_child()) && vis { Some(self.minimum_preferred_size()?) } else { None };
            let res_h = if ctx.snapshot.children[FrameSlot::Label.index()].is_some() { self.label_height(bounds.width())?.1 } else { 0 };
            let (rectangle, aspect_ratio) = ctx.layout.compute_child_box(bounds, res_h, vis, child_min)?;
            Ok(FrameComputedChild { rectangle, reserved_label_height: res_h, aspect_ratio })
        })
    }
}

pub struct FrameMeasureContext {
    frame: Frame,
    snapshot: FrameSnapshot,
    specs: Vec<FrameChildMeasureSpec>,
    layout: FrameLayout,
    metrics: FrameBoxMetrics,
}

impl FrameMeasureContext {
    pub fn new(frame: &Frame, specs: &[FrameChildMeasureSpec], metrics: FrameBoxMetrics, dir: WidgetLayoutDirection) -> Result<Self, ToolkitError> {
        let snapshot = frame.snapshot();
        let caption_inset = frame.caption_edge_inset();
        let layout = FrameLayout::with_caption_inset(snapshot.label_alignment, snapshot.aspect, metrics, dir, caption_inset)?;
        Ok(Self { frame: frame.clone(), snapshot, specs: specs.to_vec(), layout, metrics })
    }
    fn mode(&self, id: FrameChildId) -> Result<WidgetRequestMode, ToolkitError> {
        self.specs.iter().find(|s| s.id == id).map(|s| s.mode)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "frame measure: missing child"))
    }
    fn op<'a>(&'a self, provider: MeasureProvider<'a>) -> Operation<'a> { Operation { context: self, provider, cache: Vec::new() } }

    pub fn compute_child_allocation(&self, bounds: PixelRect, provider: &mut impl FnMut(&FrameMeasureQuery) -> Result<RequestedSize, ToolkitError>) -> Result<FrameComputedChild, ToolkitError> {
        self.op(provider).compute_child(bounds)
    }

    pub fn measure(&self, axis: WidgetLayoutAxis, for_size: Option<u32>, provider: &mut impl FnMut(&FrameMeasureQuery) -> Result<RequestedSize, ToolkitError>) -> Result<RequestedSize, ToolkitError> {
        if for_size.is_some_and(|s| s > MAX_PIXEL_COUNT) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "frame measure: invalid constraint"));
        }
        let for_size = for_size.filter(|_| axis == WidgetLayoutAxis::Vertical);
        let label_c = for_size.filter(|s| *s > 0);
        let content_c = match for_size {
            Some(s) => {
                let adj = u32::try_from((i64::from(s) - i64::from(self.metrics.extents.axis(WidgetLayoutAxis::Horizontal)?)).max(0)).map_err(|_| overflow())?;
                (adj > 0).then_some(adj)
            }
            None => None,
        };
        let mut op = self.op(provider);
        let content = op.visible(FrameSlot::Content).then(|| op.query(FrameSlot::Content, axis, content_c)).transpose()?;
        let label = op.visible(FrameSlot::Label).then(|| op.query(FrameSlot::Label, axis, label_c)).transpose()?;
        self.layout.measure(axis, content, label)
    }

    pub fn allocate(&self, bounds: PixelRect, provider: &mut impl FnMut(&FrameMeasureQuery) -> Result<RequestedSize, ToolkitError>) -> Result<FrameAllocation, ToolkitError> {
        let mut op = self.op(provider);
        let computed = op.compute_child(bounds)?;
        let title = if op.visible(FrameSlot::Label) {
            let w = u32::try_from(computed.rectangle.width)
                .map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "frame layout: negative extent"))?;
            Some(op.label_height(w)?)
        } else { None };
        let vis = op.visible(FrameSlot::Content);
        self.layout.allocate(computed, title, vis)
    }
}
