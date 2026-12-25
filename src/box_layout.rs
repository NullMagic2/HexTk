//! Bounded local box measurement, allocation, and Orientable interface.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize, distribute_natural_allocation};

pub const BOX_PADDING_EDGES: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxOrientation { Horizontal, Vertical }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoxChild {
    horizontal: RequestedSize,
    vertical: RequestedSize,
    padding: u32,
    visible: bool,
    expand: bool,
    fill: bool,
}

impl BoxChild {
    pub fn new(horizontal: RequestedSize, vertical: RequestedSize, padding: u32, visible: bool, expand: bool, fill: bool) -> Result<Self, ToolkitError> {
        validate_size(padding)?;
        Ok(Self { horizontal, vertical, padding, visible, expand, fill })
    }
    pub const fn horizontal(self) -> RequestedSize { self.horizontal }
    pub const fn vertical(self) -> RequestedSize { self.vertical }
    pub const fn padding(self) -> u32 { self.padding }
    pub const fn is_visible(self) -> bool { self.visible }
    pub const fn expands(self) -> bool { self.expand }
    pub const fn fills(self) -> bool { self.fill }
    fn axes(self, o: BoxOrientation) -> (RequestedSize, RequestedSize) {
        match o { BoxOrientation::Horizontal => (self.horizontal, self.vertical), BoxOrientation::Vertical => (self.vertical, self.horizontal) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoxMeasurement { pub horizontal: RequestedSize, pub vertical: RequestedSize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChildAllocation { pub slot: PixelRect, pub content: PixelRect }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoxAllocation { pub children: Vec<Option<ChildAllocation>>, pub unused_main: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoxLayout { orientation: BoxOrientation, spacing: u32, outer_padding: u32, homogeneous: bool }

impl BoxLayout {
    pub fn new(orientation: BoxOrientation, spacing: u32, outer_padding: u32, homogeneous: bool) -> Result<Self, ToolkitError> {
        validate_size(spacing)?;
        validate_size(outer_padding)?;
        Ok(Self { orientation, spacing, outer_padding, homogeneous })
    }

    pub fn measure(&self, children: &[BoxChild]) -> Result<BoxMeasurement, ToolkitError> {
        let (mut mmin, mut mnat, mut cmin, mut cnat, mut count) = (0, 0, 0, 0, 0u32);
        for c in children.iter().copied().filter(|c| c.visible) {
            let (main, cross) = c.axes(self.orientation);
            let pad = mul(c.padding, BOX_PADDING_EDGES)?;
            let (min, nat) = (add(main.minimum(), pad)?, add(main.natural(), pad)?);
            if self.homogeneous { mmin = mmin.max(min); mnat = mnat.max(nat); }
            else { mmin = add(mmin, min)?; mnat = add(mnat, nat)?; }
            cmin = cmin.max(cross.minimum());
            cnat = cnat.max(cross.natural());
            count += 1;
        }
        if self.homogeneous { mmin = mul(mmin, count)?; mnat = mul(mnat, count)?; }
        let pad = mul(self.outer_padding, BOX_PADDING_EDGES)?;
        let overhead = add(mul(self.spacing, count.saturating_sub(1))?, pad)?;
        let main = RequestedSize::new(add(mmin, overhead)?, add(mnat, overhead)?)?;
        let cross = RequestedSize::new(add(cmin, pad)?, add(cnat, pad)?)?;
        Ok(match self.orientation {
            BoxOrientation::Horizontal => BoxMeasurement { horizontal: main, vertical: cross },
            BoxOrientation::Vertical => BoxMeasurement { horizontal: cross, vertical: main },
        })
    }

    pub fn allocate(&self, children: &[BoxChild], rect: PixelRect) -> Result<BoxAllocation, ToolkitError> {
        validate_size(rect.width())?;
        validate_size(rect.height())?;
        let measured = self.measure(children)?;
        if rect.width() < measured.horizontal.minimum() || rect.height() < measured.vertical.minimum() {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "box layout: below minimum"));
        }
        let visible: Vec<_> = children.iter().enumerate().filter(|(_, c)| c.visible).collect();
        let count = visible.len() as u32;
        let pad = mul(self.outer_padding, BOX_PADDING_EDGES)?;
        let (mext, cext) = match self.orientation {
            BoxOrientation::Horizontal => (rect.width(), rect.height()),
            BoxOrientation::Vertical => (rect.height(), rect.width()),
        };
        let (imain, icross) = (mext - pad, cext - pad);
        let avail = imain - mul(self.spacing, count.saturating_sub(1))?;
        let mut slots = Vec::with_capacity(visible.len());
        let mut unused_main = avail;
        if count > 0 && self.homogeneous {
            slots.extend((0..count).map(|p| avail / count + u32::from(p < avail % count)));
            unused_main = 0;
        } else if count > 0 {
            let (mut reqs, mut msum) = (Vec::with_capacity(visible.len()), 0);
            for (_, c) in &visible {
                let (m, _) = c.axes(self.orientation);
                let cp = mul(c.padding, BOX_PADDING_EDGES)?;
                let min = add(m.minimum(), cp)?;
                msum = add(msum, min)?;
                reqs.push(RequestedSize::new(min, add(m.natural(), cp)?)?);
            }
            unused_main = distribute_natural_allocation(avail - msum, &mut reqs)?;
            slots.extend(reqs.iter().map(|r| r.minimum()));
            let exp = visible.iter().filter(|(_, c)| c.expand).count() as u32;
            if exp > 0 {
                let (share, rem, mut p) = (unused_main / exp, unused_main % exp, 0);
                for (slot, (_, c)) in slots.iter_mut().zip(&visible) {
                    if c.expand { *slot = add(*slot, share + u32::from(p < rem))?; p += 1; }
                }
                unused_main = 0;
            }
        }
        let mut allocs = vec![None; children.len()];
        let mut cursor = self.outer_padding;
        for (pos, ((idx, c), sext)) in visible.iter().zip(slots).enumerate() {
            let (m, _) = c.axes(self.orientation);
            let cavail = sext - mul(c.padding, BOX_PADDING_EDGES)?;
            let cext = if c.fill { cavail } else { m.natural().min(cavail) };
            let coff = c.padding + (cavail - cext) / BOX_PADDING_EDGES;
            allocs[*idx] = Some(ChildAllocation {
                slot: self.axis_rect(rect, cursor, sext, icross)?,
                content: self.axis_rect(rect, add(cursor, coff)?, cext, icross)?,
            });
            cursor = add(cursor, sext)?;
            if pos + 1 < visible.len() { cursor = add(cursor, self.spacing)?; }
        }
        Ok(BoxAllocation { children: allocs, unused_main })
    }

    fn axis_rect(&self, parent: PixelRect, moff: u32, mext: u32, cext: u32) -> Result<PixelRect, ToolkitError> {
        let (ox, oy, w, h) = match self.orientation {
            BoxOrientation::Horizontal => (moff, self.outer_padding, mext, cext),
            BoxOrientation::Vertical => (self.outer_padding, moff, cext, mext),
        };
        let ovf = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "geometry: coordinate overflow");
        PixelRect::new(parent.x().checked_add(i64::from(ox)).ok_or_else(ovf)?, parent.y().checked_add(i64::from(oy)).ok_or_else(ovf)?, w, h)
    }
}

fn validate_size(v: u32) -> Result<(), ToolkitError> {
    if v > MAX_PIXEL_COUNT { Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "box layout: size out of range")) } else { Ok(()) }
}
fn bounded(v: Option<u32>) -> Result<u32, ToolkitError> {
    v.filter(|v| *v <= MAX_PIXEL_COUNT).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "box layout: size overflow"))
}
fn add(a: u32, b: u32) -> Result<u32, ToolkitError> { bounded(a.checked_add(b)) }
fn mul(a: u32, b: u32) -> Result<u32, ToolkitError> { bounded(a.checked_mul(b)) }

pub trait Orientable {
    type Error;
    fn get_orientation(&self) -> BoxOrientation;
    fn set_orientation(&self, orientation: BoxOrientation) -> Result<(), Self::Error>;
}

impl Orientable for crate::widget_box::WidgetBox {
    type Error = ToolkitError;
    fn get_orientation(&self) -> BoxOrientation { self.snapshot().orientation }
    fn set_orientation(&self, o: BoxOrientation) -> Result<(), Self::Error> { crate::widget_box::WidgetBox::set_orientation(self, o).map(|_| ()) }
}

impl Orientable for crate::separator::Separator {
    type Error = ToolkitError;
    fn get_orientation(&self) -> BoxOrientation { self.orientation() }
    fn set_orientation(&self, o: BoxOrientation) -> Result<(), Self::Error> { crate::separator::Separator::set_orientation(self, o).map(|_| ()) }
}
