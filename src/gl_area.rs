//! Owned GL framebuffer widget integrated with the widget draw path and DMA-BUF export.

use crate::color::RgbProfile;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_gl::{GdkGlBufferOptions, GdkGlContext, GdkGlFramebuffer, GdkGlSession};
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::image::{ImagePixels, ImageSnapshot};
use crate::signal::{HandlerId, Signal};
use crate::surface::CpuSurface;
use crate::widget::{WidgetClass, WidgetDraw, WidgetNativeClassFuture, WidgetState};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

const VERSION_RADIX: i32 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GlAreaSignal { CreateContext, Resize, Render }

#[derive(Clone)]
pub struct GlAreaRender { pub area: GlArea, pub context: GdkGlContext, pub framebuffer: GdkGlFramebuffer }

#[derive(Clone)]
pub struct GlAreaResize { pub render: GlAreaRender, pub width: i32, pub height: i32 }

#[doc(hidden)]
pub struct AreaInner {
    widget: WidgetState,
    session: GdkGlSession,
    auto_render: Cell<bool>,
    alpha: Cell<bool>,
    depth: Cell<bool>,
    stencil: Cell<bool>,
    use_es: Cell<bool>,
    required_version: Cell<i32>,
    context: RefCell<Option<GdkGlContext>>,
    buffers: RefCell<Option<GdkGlFramebuffer>>,
    error: RefCell<Option<Rc<ToolkitError>>>,
    runtime_error: RefCell<Option<Rc<ToolkitError>>>,
    output: RefCell<Option<Arc<ImagePixels>>>,
    needs_render: Cell<bool>,
    needs_resize: Cell<bool>,
    buffers_dirty: Cell<bool>,
    emissions: RefCell<Vec<(GlAreaSignal, Rc<Cell<bool>>)>>,
    create: Signal<GlArea, Option<GdkGlContext>>,
    create_after: Signal<GlArea, Option<GdkGlContext>>,
    render: Signal<GlAreaRender, bool>,
    render_after: Signal<GlAreaRender, bool>,
    resize: Signal<GlAreaResize>,
    resize_after: Signal<GlAreaResize>,
    event_window: RefCell<Option<crate::gdk_window::GdkWindow>>,
}

#[derive(Clone)]
pub struct GlArea(Rc<AreaInner>);

impl crate::widget_object::WidgetObject for GlArea {
    fn widget_state(&self) -> WidgetState { self.widget() }
}

crate::impl_rc_handle!(GlArea => AreaInner);
pub type WeakGlArea = crate::handle::WeakHandle<GlArea>;

impl GlArea {
    pub fn new(session: GdkGlSession) -> Result<Self, ToolkitError> {
        let wc = Rc::new(AreaWidgetClass(RefCell::new(Weak::new())));
        let widget = WidgetState::with_builtin_class(wc.clone(), "GtkGLArea", "widget");
        widget.set_has_window(false).map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Native, format!("gl area: native: {e:?}")))?;
        widget.set_app_paintable(true)?;
        let area = Self(Rc::new(AreaInner {
            widget, session, auto_render: Cell::new(true), alpha: Cell::new(false), depth: Cell::new(false),
            stencil: Cell::new(false), use_es: Cell::new(false), required_version: Cell::new(0),
            context: RefCell::new(None), buffers: RefCell::new(None), error: RefCell::new(None),
            runtime_error: RefCell::new(None), output: RefCell::new(None), needs_render: Cell::new(true),
            needs_resize: Cell::new(true), buffers_dirty: Cell::new(true), emissions: RefCell::new(Vec::new()),
            create: Signal::new(), create_after: Signal::new(), render: Signal::new(), render_after: Signal::new(),
            resize: Signal::new(), resize_after: Signal::new(), event_window: RefCell::new(None),
        }));
        *wc.0.borrow_mut() = Rc::downgrade(&area.0);
        area.0.widget.style_class().set_accessible_role(crate::accessibility::AccessibleRole::DRAWING_AREA);
        let weak = area.downgrade();
        area.0.widget.connect_notify(Some("scale-factor"), move |_| { if let Some(a) = weak.upgrade() { a.0.needs_resize.set(true); } });
        Ok(area)
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn downgrade(&self) -> WeakGlArea { crate::handle::RcHandle::downgrade(self) }
    pub fn get_auto_render(&self) -> bool { self.0.auto_render.get() }
    pub fn get_has_alpha(&self) -> bool { self.0.alpha.get() }
    pub fn get_has_depth_buffer(&self) -> bool { self.0.depth.get() }
    pub fn get_has_stencil_buffer(&self) -> bool { self.0.stencil.get() }
    pub fn get_use_es(&self) -> bool { self.0.use_es.get() }
    pub fn get_required_version(&self) -> (i32, i32) { let v = self.0.required_version.get(); (v / VERSION_RADIX, v % VERSION_RADIX) }
    pub fn get_context(&self) -> Option<GdkGlContext> { self.0.context.borrow().clone() }
    pub fn get_error(&self) -> Option<Rc<ToolkitError>> { self.0.error.borrow().clone() }
    pub fn set_error(&self, error: Option<Rc<ToolkitError>>) { if !self.0.widget.is_destroyed() { drop(self.0.error.replace(error)); } }

    fn set_bool(&self, prop: &'static str, slot: &Cell<bool>, v: bool) -> bool {
        if self.0.widget.is_destroyed() || slot.replace(v) == v { return false; }
        self.0.widget.notify_property(prop);
        true
    }
    pub fn set_required_version(&self, major: i32, minor: i32) -> Result<(), ToolkitError> {
        self.0.widget.ensure_live()?;
        if self.0.widget.get_realized() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::AlreadyAttached, "gl area: already realized")); }
        let v = major.checked_mul(VERSION_RADIX).and_then(|v| v.checked_add(minor))
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Render, ErrorKind::Io, "gl area: invalid version"))?;
        self.0.required_version.set(v);
        Ok(())
    }
    pub fn set_use_es(&self, use_es: bool) -> Result<(), ToolkitError> {
        self.0.widget.ensure_live()?;
        if self.0.widget.get_realized() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::AlreadyAttached, "gl area: already realized")); }
        self.set_bool("use-es", &self.0.use_es, use_es);
        Ok(())
    }
    pub fn set_auto_render(&self, auto: bool) { if self.set_bool("auto-render", &self.0.auto_render, auto) && auto { let _ = self.0.widget.queue_draw(); } }
    pub fn set_has_alpha(&self, a: bool) { if self.set_bool("has-alpha", &self.0.alpha, a) { self.retire_buffers(); } }
    pub fn set_has_depth_buffer(&self, d: bool) { if self.set_bool("has-depth-buffer", &self.0.depth, d) { self.0.buffers_dirty.set(true); } }
    pub fn set_has_stencil_buffer(&self, s: bool) { if self.set_bool("has-stencil-buffer", &self.0.stencil, s) { self.0.buffers_dirty.set(true); } }
    pub fn queue_render(&self) -> Result<(), ToolkitError> { self.0.needs_render.set(true); self.0.widget.queue_draw()?; Ok(()) }

    pub fn make_current(&self) -> Result<(), ToolkitError> {
        if !self.0.widget.get_realized() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gl area: not realized")); }
        if let Some(ctx) = self.get_context() { ctx.make_current(&self.0.session)?; }
        Ok(())
    }

    pub fn attach_buffers(&self) -> Result<Option<GdkGlFramebuffer>, ToolkitError> {
        let Some(ctx) = self.get_context() else { return Ok(None); };
        self.make_current()?;
        let opts = self.buffer_options()?;
        let current = self.0.buffers.borrow().clone();
        let buffers = match current {
            Some(b) if !self.0.buffers_dirty.get() && !self.0.needs_resize.get() && b.options() == opts => b,
            _ => {
                let b = GdkGlFramebuffer::new(&ctx, &self.0.session, opts)?;
                drop(self.0.buffers.replace(Some(b.clone())));
                self.0.buffers_dirty.set(false);
                self.0.needs_render.set(true);
                b
            }
        };
        buffers.attach(&self.0.session)?;
        Ok(Some(buffers))
    }

    pub fn create_context_default(&self) -> Result<GdkGlContext, ToolkitError> {
        if !self.0.widget.get_realized() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gl area: not realized")); }
        let ctx = self.0.session.create_context(self.0.widget.get_window().as_ref(), None)?;
        ctx.set_use_es(i32::from(self.get_use_es()))?;
        let (maj, min) = self.get_required_version();
        ctx.set_required_version(maj, min)?;
        ctx.realize(&self.0.session)?;
        Ok(ctx)
    }

    pub fn stop_emission(&self, kind: GlAreaSignal) -> bool {
        if let Some((_, s)) = self.0.emissions.borrow().iter().rev().find(|(k, _)| *k == kind) { s.set(true); true } else { false }
    }
    pub fn connect_create_context(&self, after: bool, cb: impl Fn(&GlArea) -> Option<GdkGlContext> + 'static) -> HandlerId {
        (if after { &self.0.create_after } else { &self.0.create }).connect(cb)
    }
    pub fn connect_render(&self, after: bool, cb: impl Fn(&GlAreaRender) -> bool + 'static) -> HandlerId {
        (if after { &self.0.render_after } else { &self.0.render }).connect(cb)
    }
    pub fn connect_resize(&self, after: bool, cb: impl Fn(&GlAreaResize) + 'static) -> HandlerId {
        (if after { &self.0.resize_after } else { &self.0.resize }).connect(cb)
    }
    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.create.disconnect(h) || self.0.create_after.disconnect(h) || self.0.render.disconnect(h)
            || self.0.render_after.disconnect(h) || self.0.resize.disconnect(h) || self.0.resize_after.disconnect(h)
    }
    pub fn set_handler_blocked(&self, h: HandlerId, b: bool) -> bool {
        self.0.create.set_blocked(h, b) || self.0.create_after.set_blocked(h, b) || self.0.render.set_blocked(h, b)
            || self.0.render_after.set_blocked(h, b) || self.0.resize.set_blocked(h, b) || self.0.resize_after.set_blocked(h, b)
    }

    pub fn render_frame(&self) -> Result<Option<Arc<ImagePixels>>, Rc<ToolkitError>> {
        if let Some(e) = self.get_error() { return Err(e); }
        let Some((bufs, rendered)) = self.run_gl_pass().map_err(Rc::new)? else { return Ok(None); };
        self.ensure_cpu_output(&bufs, rendered).map_err(Rc::new)
    }

    fn run_gl_pass(&self) -> Result<Option<(GdkGlFramebuffer, bool)>, ToolkitError> {
        if !self.0.widget.get_realized() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gl area: not realized")); }
        let Some(bufs) = self.attach_buffers()? else { return Ok(None); };
        let opts = bufs.options();
        let ev = GlAreaRender { area: self.clone(), context: bufs.context(), framebuffer: bufs.clone() };
        let mut rendered = false;
        if self.0.needs_render.get() || self.get_auto_render() {
            if self.0.needs_resize.get() {
                self.emit_resize(&GlAreaResize { render: ev.clone(), width: opts.width as i32, height: opts.height as i32 })?;
                self.0.needs_resize.set(false);
            }
            self.emit_render(&ev)?;
            rendered = true;
        }
        self.0.needs_render.set(false);
        self.make_current()?;
        Ok(Some((bufs, rendered)))
    }

    fn ensure_cpu_output(&self, bufs: &GdkGlFramebuffer, rendered: bool) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        if rendered || self.0.output.borrow().is_none() {
            *self.0.output.borrow_mut() = Some(Arc::new(ImagePixels::new(bufs.read_pixels(&self.0.session)?, RgbProfile::Srgb)));
            self.make_current()?;
        }
        Ok(self.0.output.borrow().clone())
    }

    fn buffer_options(&self) -> Result<GdkGlBufferOptions, ToolkitError> {
        let inv = || ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidGeometry, "gl area: invalid allocation");
        let a = self.0.widget.allocation();
        if a.width <= 0 || a.height <= 0 { return Err(inv()); }
        let scale = self.0.widget.get_scale_factor().map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Native, format!("gl area: native: {e:?}")))?;
        let phys = scale.snap_rect(PixelRect::new(0, 0, a.width as u32, a.height as u32).map_err(|_| inv())?).map_err(|_| inv())?;
        Ok(GdkGlBufferOptions { width: phys.width(), height: phys.height(), alpha: self.get_has_alpha(), depth: self.get_has_depth_buffer(), stencil: self.get_has_stencil_buffer() })
    }

    fn emission<T>(&self, kind: GlAreaSignal, body: impl FnOnce(&dyn Fn() -> bool) -> T) -> T {
        let stopped = Rc::new(Cell::new(false));
        self.0.emissions.borrow_mut().push((kind, stopped.clone()));
        let res = body(&|| stopped.get() || self.0.widget.is_destroyed());
        self.0.emissions.borrow_mut().retain(|(_, f)| !Rc::ptr_eq(f, &stopped));
        res
    }

    fn initialize_context(&self) {
        self.set_error(None);
        drop(self.0.context.borrow_mut().take());
        let ctx = self.emission(GlAreaSignal::CreateContext, |stop| {
            let first = |sig: &Signal<GlArea, Option<GdkGlContext>>| {
                let (mut out, ids) = (None, sig.snapshot_ids());
                sig.emit_in(self, &ids, |_, c| { out = c; out.is_some() }, stop);
                out
            };
            let mut ctx = first(&self.0.create);
            if ctx.is_none() && !stop() {
                match self.create_context_default() { Ok(c) => ctx = Some(c), Err(e) => self.set_error(Some(Rc::new(e))) }
            }
            if ctx.is_none() && !stop() { ctx = first(&self.0.create_after); }
            ctx
        });
        if let Some(c) = &ctx { if let Err(e) = self.0.session.admit(c) { self.set_error(Some(Rc::new(e))); return; } }
        *self.0.context.borrow_mut() = ctx;
        if self.get_context().is_none() && self.get_error().is_none() {
            self.set_error(Some(Rc::new(ToolkitError::new(ErrorDomain::Render, ErrorKind::Unavailable, "gl area: no context"))));
        }
        self.0.needs_resize.set(true);
    }

    fn emit_resize(&self, ev: &GlAreaResize) -> Result<(), ToolkitError> {
        self.emission(GlAreaSignal::Resize, |stop| {
            let (after_ids, ids) = (self.0.resize_after.snapshot_ids(), self.0.resize.snapshot_ids());
            self.0.resize.emit_in(ev, &ids, |_, ()| false, stop);
            if !stop() { ev.render.framebuffer.viewport(&self.0.session)?; }
            if !stop() { self.0.resize_after.emit_in(ev, &after_ids, |_, ()| false, stop); }
            Ok(())
        })
    }

    fn emit_render(&self, ev: &GlAreaRender) -> Result<(), ToolkitError> {
        self.emission(GlAreaSignal::Render, |stop| {
            let (after_ids, ids, mut handled) = (self.0.render_after.snapshot_ids(), self.0.render.snapshot_ids(), false);
            self.0.render.emit_in(ev, &ids, |_, done| { handled = done; done }, stop);
            if !handled && !stop() { self.0.render_after.emit_in(ev, &after_ids, |_, done| done, stop); }
            Ok(())
        })
    }

    fn retire_buffers(&self) {
        let a = self.0.buffers.borrow_mut().take();
        self.0.buffers_dirty.set(true);
        let b = self.0.output.borrow_mut().take();
        drop((a, b));
    }
    fn retire_context(&self) {
        self.retire_buffers();
        let ctx = self.0.context.borrow_mut().take();
        if let Some(c) = &ctx {
            if self.0.session.get_current().is_some_and(|cur| cur.same_context(c)) {
                if let Err(e) = self.0.session.clear_current() { *self.0.runtime_error.borrow_mut() = Some(Rc::new(e)); }
            }
        }
        self.set_error(None);
        drop(ctx);
    }

    fn draw_error_screen(&self, draw: &WidgetDraw, error: &ToolkitError) -> Result<(), ToolkitError> {
        let fail = || ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidGeometry, "gl area: invalid allocation");
        let (w, a) = (self.widget(), self.widget().allocation());
        let layout = w.create_pango_layout(Some(error.detail())).map_err(|_| fail())?;
        let mut opts = layout.options();
        opts.width = Some(f64::from(a.width.max(0)));
        opts.alignment = crate::text_layout::TextLineAlignment::Center;
        layout.set_options(opts).map_err(|_| fail())?;
        let h = layout.prepare().map_err(|_| fail())?.layout.height().ceil() as i32;
        opts.origin = crate::vector_path::PathPoint::new(f64::from(a.x), f64::from(a.y + (a.height - h) / 2)).map_err(|_| fail())?;
        layout.set_options(opts).map_err(|_| fail())?;
        let color = w.get_style_context().map_err(|_| fail())?.capture().map_err(|_| fail())?.computed().color;
        let fills: Vec<_> = layout.prepare().map_err(|_| fail())?.layout
            .vector_fills(crate::vector_path::FlattenOptions::default(), color).map_err(|_| fail())?
            .into_iter().map(|fill| crate::vector_render::VectorClippedFill { fill, clip: None }).collect();
        draw.context.paint_vector_fills(&fills).map_err(|_| fail())
    }
    fn event_window(&self) -> Option<crate::gdk_window::GdkWindow> { self.0.event_window.borrow().clone() }
}

struct AreaWidgetClass(RefCell<Weak<AreaInner>>);
impl AreaWidgetClass { fn area(&self) -> Option<GlArea> { self.0.borrow().upgrade().map(GlArea) } }

impl WidgetClass for AreaWidgetClass {
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        w.realize_default()?;
        let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let win = crate::container::create_widget_child_window(w, &parent, w.allocation(), crate::gdk_event::GdkEventMask::default(), true)?;
        if let Some(area) = self.area() { area.0.event_window.replace(Some(win)); area.initialize_context(); }
        Ok(())
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_default().await?;
            if let Some(win) = self.area().and_then(|a| a.event_window()) { win.show().await?; }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let unmapped = w.unmap_default().await?;
            let hidden = match self.area().and_then(|a| a.event_window()) { Some(win) => Some(win.hide().await?), None => None };
            Ok(hidden.or(unmapped))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(area) = self.area() {
                area.retire_context();
                if let Some(win) = area.0.event_window.borrow_mut().take() { first = crate::container::destroy_widget_child_window(w, &win).await?; }
            }
            Ok(first.or(w.unrealize_default().await?))
        })
    }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(a)?;
        if let Some(area) = self.area() {
            if w.get_realized() {
                if let Some(win) = area.event_window() {
                    crate::container::wait_window(&win, win.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))
                        .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
                }
                area.0.needs_resize.set(true);
            }
        }
        Ok(())
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(area) = self.area() else { return Ok(false); };
        if let Some(err) = area.get_error() {
            if let Err(f) = area.draw_error_screen(draw, &err) { *area.0.runtime_error.borrow_mut() = Some(Rc::new(f)); }
            return Ok(false);
        }
        let (bufs, rendered) = match area.run_gl_pass() {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(false),
            Err(f) => { *area.0.runtime_error.borrow_mut() = Some(Rc::new(f)); return Ok(false); }
        };
        let a = draw.widget.allocation();
        if a.width <= 0 || a.height <= 0 { return Ok(true); }
        if draw.context.records_gpu_commands()
            && let Ok(Some(dmabuf)) = bufs.export_dmabuf(&area.0.session)
            && let Ok(bounds) = PixelRect::new(i64::from(a.x), i64::from(a.y), a.width as u32, a.height as u32)
        {
            let _ = area.make_current();
            if let Err(e) = draw.context.paint_dmabuf(&dmabuf, bounds, true) { *area.0.runtime_error.borrow_mut() = Some(Rc::new(e)); }
            return Ok(true);
        }
        let pixels = match area.ensure_cpu_output(&bufs, rendered) {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(false),
            Err(f) => { *area.0.runtime_error.borrow_mut() = Some(Rc::new(f)); return Ok(false); }
        };
        if let Err(e) = paint_output(draw, &pixels, a) { *area.0.runtime_error.borrow_mut() = Some(Rc::new(e)); }
        Ok(true)
    }
    fn destroy(&self, _: &WidgetState) { if let Some(area) = self.area() { area.retire_context(); } }
}

fn paint_output(draw: &WidgetDraw, pixels: &Arc<ImagePixels>, a: GdkRectangle) -> Result<(), ToolkitError> {
    if a.width <= 0 || a.height <= 0 { return Ok(()); }
    let (w, h) = (a.width as u32, a.height as u32);
    let inv = || ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidGeometry, "gl area: invalid allocation");
    let dims = PixelDimensions::new(w, h).map_err(|_| inv())?;
    let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), w, h).map_err(|_| inv())?;
    let src = pixels.dimensions();
    if src == dims { return draw.context.paint_image(&ImageSnapshot::from_pixels(pixels.clone()), bounds).map(drop).map_err(|_| inv()); }
    if let Ok(Some((_, phys))) = draw.context.direct_physical_target(bounds) && (phys.width(), phys.height()) == (src.width(), src.height()) {
        return draw.context.paint_physical_image(&ImageSnapshot::from_pixels(pixels.clone()), bounds).map(drop).map_err(|_| inv());
    }
    let (sl, sw) = (pixels.surface().pixels(), src.width() as usize);
    let mut scaled = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        let row = &sl[(u64::from(y) * u64::from(src.height()) / u64::from(h)) as usize * sw..][..sw];
        for x in 0..w { scaled.push(row[(u64::from(x) * u64::from(src.width()) / u64::from(w)) as usize]); }
    }
    let surf = CpuSurface::from_pixels(dims, scaled).map_err(|_| inv())?;
    draw.context.paint_image(&ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(surf, pixels.profile()))), bounds).map(drop).map_err(|_| inv())
}
