//! Oriented `Separator` (`HSeparator`, `VSeparator`) with CSS sizing and vector drawing.

use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::layout::MAX_PIXEL_COUNT;
use crate::vector_path::FlattenOptions;
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill};
use crate::widget::{WidgetClass, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeparatorGeometry {
    pub orientation: BoxOrientation,
    pub bounds: PixelRect,
}

fn style_error(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("separator: style: {:?}", e.to_string()))
}
fn paint_error(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("separator: paint: {:?}", e.to_string()))
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    orientation: Cell<BoxOrientation>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner { fn drop(&mut self) { self.widget.destroy(); } }

#[derive(Clone)]
pub struct Separator { inner: Rc<Inner> }

crate::impl_rc_handle!(Separator => Inner, inner);
pub type WeakSeparator = crate::handle::WeakHandle<Separator>;

impl Default for Separator { fn default() -> Self { Self::new(BoxOrientation::Horizontal) } }
impl WidgetObject for Separator { fn widget_state(&self) -> WidgetState { self.widget() } }

impl Separator {
    pub fn new(orientation: BoxOrientation) -> Self {
        let s = Self::new_named(orientation, "GtkSeparator");
        s.set_body(OwnedWidget::new);
        s
    }

    pub(crate) fn for_menu_item() -> Self {
        let s = Self::new_named(BoxOrientation::Horizontal, "GtkSeparatorMenuItem");
        s.set_body(OwnedWidget::new);
        s
    }

    fn new_named(orientation: BoxOrientation, nominal: &str) -> Self {
        let s = Self {
            inner: Rc::new_cyclic(|weak: &Weak<Inner>| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(SeparatorWidgetClass(weak.clone())), nominal, "separator"),
                orientation: Cell::new(orientation),
                class_error: RefCell::new(None),
            }),
        };
        s.widget().set_has_window(false).expect("fresh windowless Separator");
        if nominal != "GtkSeparatorMenuItem" { s.orientation_style().expect("fixed Separator orientation class"); }
        s
    }

    fn set_body(&self, wrap: impl Fn(Separator) -> OwnedWidget + 'static) {
        let body = self.downgrade();
        self.widget().set_owned_body_capture(move || body.upgrade().map(&wrap)).expect("fresh Separator body");
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakSeparator { crate::handle::RcHandle::downgrade(self) }
    pub fn orientation(&self) -> BoxOrientation { self.inner.orientation.get() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }

    pub fn set_orientation(&self, orientation: BoxOrientation) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.orientation() == orientation { return Ok(()); }
        self.inner.orientation.set(orientation);
        self.orientation_style()?;
        self.widget().queue_resize()?;
        self.widget().notify_property("orientation");
        Ok(())
    }

    pub fn geometry(&self, bounds: PixelRect, requests: BoxMeasurement) -> Result<SeparatorGeometry, ToolkitError> {
        if bounds.width() > MAX_PIXEL_COUNT || bounds.height() > MAX_PIXEL_COUNT {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "separator: extent limit"));
        }
        if bounds.width() < requests.horizontal.minimum() || bounds.height() < requests.vertical.minimum() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "separator: below minimum"));
        }
        Ok(SeparatorGeometry { orientation: self.orientation(), bounds })
    }

    fn orientation_style(&self) -> Result<(), ToolkitError> {
        let ctx = self.widget().get_style_context().map_err(style_error)?;
        let (old, new) = match self.orientation() {
            BoxOrientation::Horizontal => ("vertical", "horizontal"),
            BoxOrientation::Vertical => ("horizontal", "vertical"),
        };
        ctx.remove_class(old);
        ctx.add_class(new).map_err(style_error)
    }

    pub(crate) fn styled_request(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let capture = self.widget().get_style_context().map_err(style_error)?.capture().map_err(style_error)?;
        let st = capture.computed();
        let (min, pad, mar) = match axis {
            WidgetLayoutAxis::Horizontal => (st.minimum_width, [st.padding.left, st.padding.right], [st.margin.left, st.margin.right]),
            WidgetLayoutAxis::Vertical => (st.minimum_height, [st.padding.top, st.padding.bottom], [st.margin.top, st.margin.bottom]),
        };
        let total = (i64::from(min) + 2 * i64::from(st.border_width) + i64::from(pad[0]) + i64::from(pad[1])
            + i64::from(mar[0]) + i64::from(mar[1])).max(0);
        let size = u32::try_from(total).ok().filter(|s| *s <= MAX_PIXEL_COUNT)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "separator: extent limit"))?;
        Ok(WidgetAxisSize { minimum: size as i32, natural: size as i32 })
    }

    pub fn draw_styled(&self, context: &crate::widget::WidgetDrawContext) -> Result<(), ToolkitError> {
        let capture = self.widget().get_style_context().map_err(style_error)?.capture().map_err(style_error)?;
        let st = capture.computed();
        st.check_uniform_border_paint().map_err(|err| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("separator: css: {err:?}")))?;
        let alloc = self.widget().allocation();
        let inset = |ext: i32, a: i32, b: i32| {
            u32::try_from(i64::from(ext) - i64::from(a) - i64::from(b))
                .map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "separator: below minimum"))
        };
        let (width, height) = (inset(alloc.width, st.margin.left, st.margin.right)?, inset(alloc.height, st.margin.top, st.margin.bottom)?);
        if width == 0 || height == 0 { return Ok(()); }
        let bounds = PixelRect::new(i64::from(alloc.x) + i64::from(st.margin.left), i64::from(alloc.y) + i64::from(st.margin.top), width, height).map_err(paint_error)?;
        if bounds.intersection(context.clip).is_none() { return Ok(()); }
        let clip = VectorClipRect::from_rect(bounds).map_err(paint_error)?;
        let mut paints: Vec<VectorClippedPaintFill> = st.background_fills(bounds, Some(clip)).map_err(paint_error)?;
        let border = st.border_width.min(width / 2).min(height / 2);
        if border != 0 {
            let (x, y) = (bounds.x(), bounds.y());
            let (iy, ih) = (y + i64::from(border), height - border * 2);
            for rect in [
                PixelRect::new(x, y, width, border),
                PixelRect::new(x, bounds.bottom() - i64::from(border), width, border),
                PixelRect::new(x, iy, border, ih),
                PixelRect::new(bounds.right() - i64::from(border), iy, border, ih),
            ] {
                let rect = rect.map_err(paint_error)?;
                if rect.width() == 0 || rect.height() == 0 { continue; }
                let fill = crate::widget_paint::rectangle_fill(rect, st.background, FlattenOptions::default()).map_err(paint_error)?;
                let mut pf = VectorPaintFill::from(fill);
                pf.paint = VectorPaint::Solid(st.border);
                paints.push(pf.with_clip(clip));
            }
        }
        context.paint_vector_paints(&paints).map_err(paint_error)
    }
}

struct SeparatorWidgetClass(Weak<Inner>);

impl SeparatorWidgetClass {
    fn separator(&self) -> Option<Separator> { self.0.upgrade().map(|inner| Separator { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let Some(sep) = self.separator() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        sep.styled_request(axis).unwrap_or_else(|err| {
            sep.inner.class_error.replace(Some(err));
            WidgetAxisSize { minimum: -1, natural: -1 }
        })
    }
}

impl WidgetClass for SeparatorWidgetClass {
    fn can_draw_directly(&self) -> bool { true }
    fn get_request_mode(&self, _w: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    fn get_preferred_width(&self, _w: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height(&self, _w: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _b: i32) -> Result<(), ToolkitError> {
        if alloc.width < 0 || alloc.height < 0 {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        }
        w.set_allocation(alloc)?;
        w.set_clip(alloc)
    }
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> bool {
        if let Some(sep) = self.separator() {
            if let Err(err) = sep.draw_styled(&draw.context) { sep.inner.class_error.replace(Some(err)); }
        }
        false
    }
}

macro_rules! oriented_separator {
    ($name:ident, $orientation:expr, $nominal:literal) => {
        #[derive(Clone)]
        pub struct $name(Separator);
        impl $name {
            pub fn new() -> Self {
                let s = Separator::new_named($orientation, $nominal);
                s.set_body(|s| OwnedWidget::new($name(s)));
                Self(s)
            }
        }
        impl Default for $name { fn default() -> Self { Self::new() } }
        impl std::ops::Deref for $name { type Target = Separator; fn deref(&self) -> &Self::Target { &self.0 } }
        impl WidgetObject for $name { fn widget_state(&self) -> WidgetState { self.widget() } }
    };
}
oriented_separator!(HSeparator, BoxOrientation::Horizontal, "GtkHSeparator");
oriented_separator!(VSeparator, BoxOrientation::Vertical, "GtkVSeparator");
