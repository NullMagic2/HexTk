//! Detached surfaceless EGL contexts, FBO rendering, DMA-BUF export, and CPU readback.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::GdkDisplay;
use crate::gdk_program::{GdkGlFlags, GdkProgram};
use crate::gdk_window::GdkWindow;
use crate::identity::OwnerId;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const VERSION_RADIX: i32 = 100;
const DESKTOP_MIN_VERSION: i32 = 302;
const ES_MIN_VERSION: i32 = 200;

fn gl_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GdkGlApi { Desktop, Es }

#[derive(Clone, Copy)]
struct ContextOptions { major: i32, minor: i32, use_es: i32, force_legacy: bool }

impl Default for ContextOptions {
    fn default() -> Self { Self { major: 0, minor: 0, use_es: -1, force_legacy: false } }
}

impl ContextOptions {
    fn required_version(self) -> (i32, i32) {
        let def = if self.use_es > 0 { (2, 0) } else { (3, 2) };
        (if self.major > 0 { self.major } else { def.0 }, if self.minor > 0 { self.minor } else { def.1 })
    }
}

fn program_gl_flags(program: Option<&GdkProgram>) -> GdkGlFlags {
    program.map_or_else(GdkGlFlags::default, |p| p.snapshot().startup.gl)
}

fn same_authority(a: Option<&GdkProgram>, b: Option<&GdkProgram>) -> bool {
    match (a, b) { (Some(a), Some(b)) => a.shares_authority_with(b), _ => true }
}

fn gl_disabled() -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, ErrorKind::Unavailable, "gdk gl: unavailable: \"GL disabled by the program startup policy\"")
}

struct SessionInner {
    owner: OwnerId,
    display: GdkDisplay,
    program: Option<GdkProgram>,
    driver: RefCell<Option<Arc<driver::Display>>>,
    current: RefCell<Option<GdkGlContext>>,
}

#[derive(Clone)]
pub struct GdkGlSession(Rc<SessionInner>);

impl GdkGlSession {
    pub fn new(display: &GdkDisplay) -> Result<Self, ToolkitError> { Self::create(display, None) }
    pub fn with_program(display: &GdkDisplay, program: &GdkProgram) -> Result<Self, ToolkitError> {
        Self::create(display, Some(program.clone()))
    }

    fn create(display: &GdkDisplay, program: Option<GdkProgram>) -> Result<Self, ToolkitError> {
        if display.is_closed() { return Err(gl_err(ErrorKind::Unavailable, "gdk gl: display closed")); }
        Ok(Self(Rc::new(SessionInner {
            owner: OwnerId::new(), display: display.clone(), program,
            driver: RefCell::new(None), current: RefCell::new(None),
        })))
    }

    pub fn create_context(&self, window: Option<&GdkWindow>, shared: Option<&GdkGlContext>) -> Result<GdkGlContext, ToolkitError> {
        if self.0.display.is_closed() { return Err(gl_err(ErrorKind::Unavailable, "gdk gl: display closed")); }
        if let Some(w) = window {
            if w.get_display() != self.0.display { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: wrong display")); }
            if w.is_destroyed() { return Err(gl_err(ErrorKind::Destroyed, "gdk gl: window destroyed")); }
        }
        if let Some(s) = shared { self.admit(s)?; }
        let win_prog = window.and_then(|w| w.native_display().native_desktop()).map(|d| d.program());
        let shr_prog = shared.and_then(|s| s.0.program.clone());
        let program = self.0.program.clone().or_else(|| win_prog.clone()).or_else(|| shr_prog.clone());
        if !same_authority(self.0.program.as_ref(), win_prog.as_ref()) || !same_authority(program.as_ref(), shr_prog.as_ref()) {
            return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: wrong program"));
        }
        let flags = program_gl_flags(program.as_ref());
        if flags.contains(GdkGlFlags::DISABLE) { return Err(gl_disabled()); }
        let mut options = ContextOptions::default();
        if flags.contains(GdkGlFlags::GLES) { options.use_es = 1; }
        options.force_legacy = flags.contains(GdkGlFlags::LEGACY);
        Ok(GdkGlContext(Rc::new(ContextInner {
            session: self.0.owner, window: window.cloned(), shared: shared.cloned(), program,
            options: Cell::new(options), native: RefCell::new(None),
        })))
    }

    pub fn get_current(&self) -> Option<GdkGlContext> {
        let cur = self.0.current.borrow().clone()
            .filter(|c| c.0.native.borrow().as_ref().is_some_and(|n| n.is_current()));
        if cur.is_none() { drop(self.0.current.borrow_mut().take()); }
        cur
    }

    pub fn clear_current(&self) -> Result<(), ToolkitError> {
        if let Some(cur) = self.get_current() {
            if let Some(native) = cur.0.native.borrow().as_ref() { native.clear_current()?; }
            drop(self.0.current.borrow_mut().take());
        }
        Ok(())
    }

    pub(crate) fn admit(&self, context: &GdkGlContext) -> Result<(), ToolkitError> {
        if context.0.session != self.0.owner { return Err(gl_err(ErrorKind::Io, "gdk gl: wrong session")); }
        if self.0.display.is_closed() { return Err(gl_err(ErrorKind::Unavailable, "gdk gl: display closed")); }
        Ok(())
    }

    fn driver(&self) -> Result<Arc<driver::Display>, ToolkitError> {
        if let Some(d) = self.0.driver.borrow().clone() { return Ok(d); }
        let d = driver::Display::open()?;
        *self.0.driver.borrow_mut() = Some(d.clone());
        Ok(d)
    }
}

struct ContextInner {
    session: OwnerId,
    window: Option<GdkWindow>,
    shared: Option<GdkGlContext>,
    program: Option<GdkProgram>,
    options: Cell<ContextOptions>,
    native: RefCell<Option<Rc<driver::Context>>>,
}

#[derive(Clone)]
pub struct GdkGlContext(Rc<ContextInner>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GdkGlBufferOptions {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    pub depth: bool,
    pub stencil: bool,
}

#[derive(Clone)]
pub struct GdkGlFramebuffer {
    context: GdkGlContext,
    native: Rc<driver::Framebuffer>,
    options: GdkGlBufferOptions,
}

impl GdkGlFramebuffer {
    pub fn new(context: &GdkGlContext, session: &GdkGlSession, options: GdkGlBufferOptions) -> Result<Self, ToolkitError> {
        context.make_current(session)?;
        let native = driver::Framebuffer::create(context.realized()?, options)?;
        Ok(Self { context: context.clone(), native: Rc::new(native), options })
    }

    pub fn context(&self) -> GdkGlContext { self.context.clone() }
    pub fn options(&self) -> GdkGlBufferOptions { self.options }
    pub fn attach(&self, session: &GdkGlSession) -> Result<(), ToolkitError> { self.context.make_current(session)?; self.native.attach() }
    pub fn viewport(&self, session: &GdkGlSession) -> Result<(), ToolkitError> { self.attach(session)?; self.native.viewport() }
    pub fn read_pixels(&self, session: &GdkGlSession) -> Result<crate::surface::CpuSurface, ToolkitError> { self.attach(session)?; self.native.read_pixels() }
    pub fn export_dmabuf(&self, session: &GdkGlSession) -> Result<Option<crate::dmabuf::DmabufFrame>, ToolkitError> { self.attach(session)?; self.native.export_dmabuf() }
}

impl GdkGlContext {
    pub fn same_context(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn set_use_es(&self, use_es: i32) -> Result<(), ToolkitError> {
        self.configure(|o| { o.use_es = use_es; Ok(()) })
    }

    pub fn set_required_version(&self, major: i32, minor: i32) -> Result<(), ToolkitError> {
        self.configure(|o| {
            if major == 0 && minor == 0 { o.major = 0; o.minor = 0; return Ok(()); }
            let req = major.checked_mul(VERSION_RADIX).and_then(|v| v.checked_add(minor))
                .ok_or_else(|| gl_err(ErrorKind::Io, "gdk gl: invalid version"))?;
            let ver = req.max(if o.use_es > 0 { ES_MIN_VERSION } else { DESKTOP_MIN_VERSION });
            (o.major, o.minor) = (ver / VERSION_RADIX, ver % VERSION_RADIX);
            Ok(())
        })
    }

    pub fn realize(&self, session: &GdkGlSession) -> Result<(), ToolkitError> {
        session.admit(self)?;
        self.realize_inner(session)
    }

    pub fn make_current(&self, session: &GdkGlSession) -> Result<(), ToolkitError> {
        session.admit(self)?;
        self.realize_inner(session)?;
        let native = self.realized()?;
        let prev = session.get_current().as_ref().map(GdkGlContext::realized).transpose()?;
        native.make_current()?;
        drop(session.0.current.borrow_mut().replace(self.clone()));
        if let Some(prev) = prev.as_deref() { prev.retire_other_api(native.api())?; }
        Ok(())
    }

    fn configure(&self, edit: impl FnOnce(&mut ContextOptions) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        if self.0.native.borrow().is_some() { return Err(gl_err(ErrorKind::AlreadyAttached, "gdk gl: already realized")); }
        let mut o = self.0.options.get();
        edit(&mut o)?;
        self.0.options.set(o);
        Ok(())
    }

    fn realized(&self) -> Result<Rc<driver::Context>, ToolkitError> {
        self.0.native.borrow().clone().ok_or_else(|| gl_err(ErrorKind::InvalidArgument, "gdk gl: not realized"))
    }

    fn realize_inner(&self, session: &GdkGlSession) -> Result<(), ToolkitError> {
        if self.0.native.borrow().is_some() { return Ok(()); }
        if self.0.window.as_ref().is_some_and(GdkWindow::is_destroyed) {
            return Err(gl_err(ErrorKind::Destroyed, "gdk gl: window destroyed"));
        }
        let flags = program_gl_flags(self.0.program.as_ref());
        if flags.contains(GdkGlFlags::DISABLE) { return Err(gl_disabled()); }
        let mut o = self.0.options.get();
        if o.use_es < 0 && flags.contains(GdkGlFlags::GLES) { o.use_es = 1; }
        o.force_legacy |= flags.contains(GdkGlFlags::LEGACY);
        let shared = match &self.0.shared {
            Some(s) => { s.realize_inner(session)?; Some(s.realized()?) }
            None => None,
        };
        let native = driver::Context::create(session.driver()?, o, shared.as_deref())?;
        o.use_es = i32::from(native.api() == GdkGlApi::Es);
        self.0.options.set(o);
        *self.0.native.borrow_mut() = Some(Rc::new(native));
        Ok(())
    }
}

#[allow(unsafe_code)]
mod driver {
    use super::{ContextOptions, ErrorDomain, ErrorKind, GdkGlApi, GdkGlBufferOptions, ToolkitError, gl_err};
    use libloading::Library;
    use std::cell::{Cell, RefCell};
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;
    use std::rc::Rc;
    use std::sync::{Arc, Condvar, Mutex, Weak};

    const EGL_FALSE: u32 = 0;
    const EGL_NONE: i32 = 0x3038;
    const EGL_EXTENSIONS: i32 = 0x3055;
    const EGL_CLIENT_APIS: i32 = 0x308d;
    const EGL_PLATFORM_SURFACELESS_MESA: u32 = 0x31dd;
    const EGL_OPENGL_API: u32 = 0x30a2;
    const EGL_OPENGL_ES_API: u32 = 0x30a0;
    const EGL_SURFACE_TYPE: i32 = 0x3033;
    const EGL_PBUFFER_BIT: i32 = 0x0001;
    const EGL_RENDERABLE_TYPE: i32 = 0x3040;
    const EGL_OPENGL_BIT: i32 = 0x0008;
    const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
    const EGL_OPENGL_ES3_BIT: i32 = 0x0040;
    const EGL_RED_SIZE: i32 = 0x3024;
    const EGL_GREEN_SIZE: i32 = 0x3023;
    const EGL_BLUE_SIZE: i32 = 0x3022;
    const EGL_ALPHA_SIZE: i32 = 0x3021;
    const EGL_WIDTH: i32 = 0x3057;
    const EGL_HEIGHT: i32 = 0x3056;
    const EGL_DRAW: i32 = 0x3059;
    const EGL_READ: i32 = 0x305a;
    const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
    const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30fb;
    const EGL_CONTEXT_FLAGS_KHR: i32 = 0x30fc;
    const EGL_CONTEXT_OPENGL_PROFILE_MASK: i32 = 0x30fd;
    const EGL_CONTEXT_OPENGL_DEBUG: i32 = 0x31b0;
    const EGL_CONTEXT_OPENGL_FORWARD_COMPATIBLE: i32 = 0x31b1;
    const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: i32 = 0x0001;
#[cfg(unix)]
    const EGL_GL_TEXTURE_2D_KHR: u32 = 0x30b1;
    #[cfg(unix)]
    const EGL_GL_TEXTURE_LEVEL_KHR: i32 = 0x30bc;
    const GL_VERSION: u32 = 0x1f02;
    const GL_FRAMEBUFFER: u32 = 0x8d40;
    const GL_RENDERBUFFER: u32 = 0x8d41;
    const GL_COLOR_ATTACHMENT0: u32 = 0x8ce0;
    const GL_DEPTH_ATTACHMENT: u32 = 0x8d00;
    const GL_STENCIL_ATTACHMENT: u32 = 0x8d20;
    const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8cd5;
    const GL_TEXTURE_2D: u32 = 0x0de1;
    const GL_RGBA8: u32 = 0x8058;
    const GL_DEPTH_COMPONENT24: u32 = 0x81a6;
    const GL_DEPTH24_STENCIL8: u32 = 0x88f0;
    const GL_RGBA: u32 = 0x1908;
    const GL_UNSIGNED_BYTE: u32 = 0x1401;
    const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
    const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
    const GL_NEAREST: i32 = 0x2600;
    const GL_PACK_ALIGNMENT: u32 = 0x0d05;
    const GL_PACK_ROW_LENGTH: u32 = 0x0d02;
    const GL_PACK_SKIP_ROWS: u32 = 0x0d03;
    const GL_PACK_SKIP_PIXELS: u32 = 0x0d04;
    const GL_PACK_SWAP_BYTES: u32 = 0x0d00;
    const GL_PIXEL_PACK_BUFFER: u32 = 0x88eb;
    const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88ec;
    const GL_PIXEL_PACK_BUFFER_BINDING: u32 = 0x88ed;
    const GL_PIXEL_UNPACK_BUFFER_BINDING: u32 = 0x88ef;

    type Handle = *mut c_void;
    type FnPtr = unsafe extern "system" fn();
    type GetPlatformDisplay = unsafe extern "system" fn(u32, Handle, *const isize) -> Handle;
    type GetPlatformDisplayExt = unsafe extern "system" fn(u32, Handle, *const i32) -> Handle;
    type GlGetString = unsafe extern "system" fn(u32) -> *const u8;
    type GlGetInteger = unsafe extern "system" fn(u32, *mut i32);

    #[derive(Clone, Copy)]
    #[cfg_attr(not(unix), allow(dead_code))]
    struct DmabufExportDispatch {
        create_image: unsafe extern "system" fn(Handle, Handle, u32, Handle, *const i32) -> Handle,
        destroy_image: unsafe extern "system" fn(Handle, Handle) -> u32,
        export_query: unsafe extern "system" fn(Handle, Handle, *mut i32, *mut i32, *mut u64) -> u32,
        export_image: unsafe extern "system" fn(Handle, Handle, *mut i32, *mut i32, *mut i32) -> u32,
    }

    struct Dispatch {
        get_error: unsafe extern "system" fn() -> i32,
        query_string: unsafe extern "system" fn(Handle, i32) -> *const c_char,
        get_proc_address: unsafe extern "system" fn(*const c_char) -> Option<FnPtr>,
        initialize: unsafe extern "system" fn(Handle, *mut i32, *mut i32) -> u32,
        terminate: unsafe extern "system" fn(Handle) -> u32,
        bind_api: unsafe extern "system" fn(u32) -> u32,
        query_api: unsafe extern "system" fn() -> u32,
        choose_config: unsafe extern "system" fn(Handle, *const i32, *mut Handle, i32, *mut i32) -> u32,
        create_context: unsafe extern "system" fn(Handle, Handle, Handle, *const i32) -> Handle,
        destroy_context: unsafe extern "system" fn(Handle, Handle) -> u32,
        create_pbuffer: unsafe extern "system" fn(Handle, Handle, *const i32) -> Handle,
        destroy_surface: unsafe extern "system" fn(Handle, Handle) -> u32,
        make_current: unsafe extern "system" fn(Handle, Handle, Handle, Handle) -> u32,
        get_current_context: unsafe extern "system" fn() -> Handle,
        get_current_display: unsafe extern "system" fn() -> Handle,
        get_current_surface: unsafe extern "system" fn(i32) -> Handle,
    }

    impl Dispatch {
        fn load(lib: &Library) -> Result<Self, ToolkitError> {
            macro_rules! egl { ($n:literal) => { symbol(lib, concat!($n, "\0"))? }; }
            unsafe {
                Ok(Self {
                    get_error: egl!("eglGetError"), query_string: egl!("eglQueryString"),
                    get_proc_address: egl!("eglGetProcAddress"), initialize: egl!("eglInitialize"),
                    terminate: egl!("eglTerminate"), bind_api: egl!("eglBindAPI"), query_api: egl!("eglQueryAPI"),
                    choose_config: egl!("eglChooseConfig"), create_context: egl!("eglCreateContext"),
                    destroy_context: egl!("eglDestroyContext"), create_pbuffer: egl!("eglCreatePbufferSurface"),
                    destroy_surface: egl!("eglDestroySurface"), make_current: egl!("eglMakeCurrent"),
                    get_current_context: egl!("eglGetCurrentContext"), get_current_display: egl!("eglGetCurrentDisplay"),
                    get_current_surface: egl!("eglGetCurrentSurface"),
                })
            }
        }
        fn error(&self, op: &'static str) -> ToolkitError {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk gl: native (operation={op:?}, code={:?})", unsafe { (self.get_error)() }))
        }
    }

    unsafe fn symbol<T: Copy>(lib: &Library, name: &'static str) -> Result<T, ToolkitError> {
        unsafe { lib.get::<T>(name.as_bytes()) }.map(|s| *s)
            .map_err(|_| ToolkitError::message(ErrorDomain::Native, ErrorKind::NotFound, format!("gdk gl: missing procedure: {:?}", name.trim_end_matches('\0'))))
    }

    enum LeaseState { Empty, Live(Weak<Display>) }
    static DISPLAY_LEASE: (Mutex<LeaseState>, Condvar) = (Mutex::new(LeaseState::Empty), Condvar::new());

    pub(super) struct Display {
        handle: usize,
        dispatch: Dispatch,
        dmabuf_export: Option<DmabufExportDispatch>,
        desktop: bool,
        es: bool,
        core_attrs: bool,
        registered: bool,
        desktop_lib: Option<Library>,
        es_lib: Option<Library>,
        _library: Library,
    }

    impl Display {
        pub(super) fn open() -> Result<Arc<Self>, ToolkitError> {
            let (mutex, cv) = &DISPLAY_LEASE;
            let mut st = mutex.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                match &*st {
                    LeaseState::Live(w) => if let Some(d) = w.upgrade() { return Ok(d); } else { st = cv.wait(st).unwrap_or_else(|e| e.into_inner()); }
                    LeaseState::Empty => {
                        let mut d = Self::load()?;
                        d.registered = true;
                        let d = Arc::new(d);
                        *st = LeaseState::Live(Arc::downgrade(&d));
                        return Ok(d);
                    }
                }
            }
        }

        fn load() -> Result<Self, ToolkitError> {
            if !cfg!(all(target_os = "linux", target_arch = "x86_64", target_pointer_width = "64")) {
                return Err(gl_err(ErrorKind::Unsupported, "gdk gl: unsupported platform"));
            }
            let lib = unsafe { Library::new("libEGL.so.1") }
                .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Unavailable, format!("gdk gl: unavailable: {:?}", e.to_string())))?;
            let dispatch = Dispatch::load(&lib)?;
            let exts = unsafe { driver_string((dispatch.query_string)(ptr::null_mut(), EGL_EXTENSIONS))? };
            if !exts.split_ascii_whitespace().any(|v| v == "EGL_MESA_platform_surfaceless") {
                return Err(gl_err(ErrorKind::Unsupported, "EGL_MESA_platform_surfaceless"));
            }
            let dpy = if let Ok(f) = unsafe { lib.get::<GetPlatformDisplay>(b"eglGetPlatformDisplay\0") } {
                unsafe { f(EGL_PLATFORM_SURFACELESS_MESA, ptr::null_mut(), ptr::null()) }
            } else {
                let p = unsafe { (dispatch.get_proc_address)(c"eglGetPlatformDisplayEXT".as_ptr()) }
                    .ok_or_else(|| gl_err(ErrorKind::NotFound, "eglGetPlatformDisplayEXT"))?;
                let f: GetPlatformDisplayExt = unsafe { std::mem::transmute(p) };
                unsafe { f(EGL_PLATFORM_SURFACELESS_MESA, ptr::null_mut(), ptr::null()) }
            };
            if dpy.is_null() { return Err(dispatch.error("eglGetPlatformDisplay")); }
            let mut ver = (0, 0);
            if unsafe { (dispatch.initialize)(dpy, &mut ver.0, &mut ver.1) } == EGL_FALSE { return Err(dispatch.error("eglInitialize")); }
            let mut res = Self {
                handle: dpy as usize, dispatch, dmabuf_export: None, desktop: false, es: false,
                core_attrs: ver >= (1, 5), registered: false, desktop_lib: None, es_lib: None, _library: lib,
            };
            if ver < (1, 4) { return Err(gl_err(ErrorKind::Unsupported, "EGL 1.4")); }
            let exts = unsafe { driver_string((res.dispatch.query_string)(dpy, EGL_EXTENSIONS))? };
            let has = |n: &str| exts.split_ascii_whitespace().any(|v| v == n);
            if ver < (1, 5) && !has("EGL_KHR_create_context") { return Err(gl_err(ErrorKind::Unsupported, "EGL_KHR_create_context")); }
            if has("EGL_MESA_image_dma_buf_export") && (has("EGL_KHR_gl_texture_2D_image") || has("EGL_KHR_image")) {
                unsafe {
                    let g = |n: &CStr| (res.dispatch.get_proc_address)(n.as_ptr());
                    if let (Some(c), Some(d), Some(q), Some(e)) = (g(c"eglCreateImageKHR"), g(c"eglDestroyImageKHR"), g(c"eglExportDMABUFImageQueryMESA"), g(c"eglExportDMABUFImageMESA")) {
                        res.dmabuf_export = Some(DmabufExportDispatch {
                            create_image: std::mem::transmute::<FnPtr, _>(c), destroy_image: std::mem::transmute::<FnPtr, _>(d),
                            export_query: std::mem::transmute::<FnPtr, _>(q), export_image: std::mem::transmute::<FnPtr, _>(e),
                        });
                    }
                }
            }
            let apis = unsafe { driver_string((res.dispatch.query_string)(dpy, EGL_CLIENT_APIS))? };
            res.desktop = apis.split_ascii_whitespace().any(|v| v == "OpenGL");
            res.es = apis.split_ascii_whitespace().any(|v| v == "OpenGL_ES");
            res.desktop_lib = unsafe { Library::new("libOpenGL.so.0") }.ok().or_else(|| unsafe { Library::new("libGL.so.1") }.ok());
            res.es_lib = unsafe { Library::new("libGLESv2.so.2") }.ok();
            Ok(res)
        }

        fn handle(&self) -> Handle { self.handle as Handle }
        fn bind(&self, api: GdkGlApi) -> Result<(), ToolkitError> {
            if unsafe { (self.dispatch.bind_api)(api_token(api)) } == EGL_FALSE { return Err(self.dispatch.error("eglBindAPI")); }
            Ok(())
        }
        fn gl_library(&self, api: GdkGlApi) -> Option<&Library> {
            match api { GdkGlApi::Desktop => self.desktop_lib.as_ref(), GdkGlApi::Es => self.es_lib.as_ref() }
        }
    }

    impl Drop for Display {
        fn drop(&mut self) {
            let retire = || unsafe { (self.dispatch.terminate)(self.handle()); };
            if self.registered {
                let (m, cv) = &DISPLAY_LEASE;
                let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
                retire();
                *st = LeaseState::Empty;
                cv.notify_all();
            } else { retire(); }
        }
    }

    struct ApiRestore<'a>(&'a Display, u32);
    impl Drop for ApiRestore<'_> { fn drop(&mut self) { unsafe { (self.0.dispatch.bind_api)(self.1); } } }

    pub(super) struct Context {
        display: Arc<Display>, handle: Handle, pbuffer: Handle, api: GdkGlApi, legacy: bool,
    }

    impl Context {
        pub(super) fn create(display: Arc<Display>, options: ContextOptions, shared: Option<&Self>) -> Result<Self, ToolkitError> {
            let api = if let Some(s) = shared {
                if !Arc::ptr_eq(&display, &s.display) { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: wrong display")); }
                if (options.use_es == 0 && s.api == GdkGlApi::Es) || (options.use_es > 0 && s.api == GdkGlApi::Desktop) {
                    return Err(gl_err(ErrorKind::Unsupported, "incompatible sharing APIs"));
                }
                s.api
            } else if options.use_es > 0 || (options.use_es < 0 && !display.desktop) { GdkGlApi::Es } else { GdkGlApi::Desktop };
            if !match api { GdkGlApi::Desktop => display.desktop, GdkGlApi::Es => display.es } {
                return Err(gl_err(ErrorKind::Unsupported, "requested client API"));
            }
            let restore = ApiRestore(&display, unsafe { (display.dispatch.query_api)() });
            display.bind(api)?;
            let mut actual = options;
            actual.use_es = i32::from(api == GdkGlApi::Es);
            let (major, minor) = actual.required_version();
            let renderable = match api { GdkGlApi::Desktop => EGL_OPENGL_BIT, GdkGlApi::Es if major >= 3 => EGL_OPENGL_ES3_BIT, GdkGlApi::Es => EGL_OPENGL_ES2_BIT };
            let cfg_attrs = [EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, renderable,
                EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8, EGL_NONE];
            let (mut config, mut found) = (ptr::null_mut(), 0);
            if unsafe { (display.dispatch.choose_config)(display.handle(), cfg_attrs.as_ptr(), &mut config, 1, &mut found) } == EGL_FALSE {
                return Err(display.dispatch.error("eglChooseConfig"));
            }
            if config.is_null() || found < 1 { return Err(gl_err(ErrorKind::Unsupported, "matching window pbuffer config")); }
            let legacy_attrs = [EGL_NONE];
            let es_attrs = [EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor, EGL_CONTEXT_FLAGS_KHR, 0, EGL_NONE];
            let desk_attrs = [EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor, EGL_CONTEXT_FLAGS_KHR, 0, EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT, EGL_NONE];
            let core_es = [EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor, EGL_CONTEXT_OPENGL_DEBUG, 0, EGL_NONE];
            let core_desk = [EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor, EGL_CONTEXT_OPENGL_DEBUG, 0, EGL_CONTEXT_OPENGL_FORWARD_COMPATIBLE, 0, EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT, EGL_NONE];
            let share = shared.map_or(ptr::null_mut(), |c| c.handle);
            let mut legacy = (api == GdkGlApi::Desktop && options.force_legacy) || shared.is_some_and(|c| c.legacy);
            let req: &[i32] = if legacy { &legacy_attrs } else if display.core_attrs { if api == GdkGlApi::Es { &core_es } else { &core_desk } } else if api == GdkGlApi::Es { &es_attrs } else { &desk_attrs };
            let mut handle = unsafe { (display.dispatch.create_context)(display.handle(), config, share, req.as_ptr()) };
            if handle.is_null() && api == GdkGlApi::Desktop && !legacy {
                let _ = display.dispatch.error("eglCreateContext(core)");
                handle = unsafe { (display.dispatch.create_context)(display.handle(), config, share, legacy_attrs.as_ptr()) };
                legacy = true;
            }
            if handle.is_null() { return Err(display.dispatch.error("eglCreateContext")); }
            let pb_attrs = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
            let pbuffer = unsafe { (display.dispatch.create_pbuffer)(display.handle(), config, pb_attrs.as_ptr()) };
            if pbuffer.is_null() {
                let err = display.dispatch.error("eglCreatePbufferSurface");
                unsafe { (display.dispatch.destroy_context)(display.handle(), handle); }
                return Err(err);
            }
            drop(restore);
            Ok(Self { display, handle, pbuffer, api, legacy })
        }

        pub(super) fn api(&self) -> GdkGlApi { self.api }
        pub(super) fn is_current(&self) -> bool {
            unsafe { (self.display.dispatch.query_api)() == api_token(self.api) && (self.display.dispatch.get_current_context)() == self.handle }
        }
        pub(super) fn clear_current(&self) -> Result<(), ToolkitError> {
            if !self.is_current() { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: not current")); }
            if unsafe { (self.display.dispatch.make_current)(self.display.handle(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) } == EGL_FALSE {
                return Err(self.display.dispatch.error("eglMakeCurrent(clear)"));
            }
            Ok(())
        }
        pub(super) fn make_current(&self) -> Result<(), ToolkitError> {
            if self.is_current() { return Ok(()); }
            let old = unsafe { (self.display.dispatch.query_api)() };
            self.display.bind(self.api)?;
            if unsafe { (self.display.dispatch.make_current)(self.display.handle(), self.pbuffer, self.pbuffer, self.handle) } == EGL_FALSE {
                let err = self.display.dispatch.error("eglMakeCurrent");
                unsafe { (self.display.dispatch.bind_api)(old); }
                return Err(err);
            }
            Ok(())
        }
        pub(super) fn retire_other_api(&self, selected: GdkGlApi) -> Result<(), ToolkitError> {
            if self.api != selected {
                let _r = ApiRestore(&self.display, api_token(selected));
                self.display.bind(self.api)?;
                if self.is_current() { self.clear_current()?; }
            }
            Ok(())
        }
        fn version(&self) -> Result<(i32, i32), ToolkitError> {
            if !self.is_current() { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: not current")); }
            let get_str: GlGetString = unsafe { gl_symbol(&self.display, self.api, "glGetString\0")? };
            gl_version(&unsafe { driver_string(get_str(GL_VERSION).cast())? })
        }
    }

    impl Drop for Context {
        fn drop(&mut self) {
            let _r = ApiRestore(&self.display, unsafe { (self.display.dispatch.query_api)() });
            if self.display.bind(self.api).is_ok() && self.is_current() { let _ = self.clear_current(); }
            unsafe {
                (self.display.dispatch.destroy_context)(self.display.handle(), self.handle);
                (self.display.dispatch.destroy_surface)(self.display.handle(), self.pbuffer);
            }
        }
    }

    struct FboDispatch {
        gen_fb: unsafe extern "system" fn(i32, *mut u32),
        del_fb: unsafe extern "system" fn(i32, *const u32),
        bind_fb: unsafe extern "system" fn(u32, u32),
        gen_rb: unsafe extern "system" fn(i32, *mut u32),
        del_rb: unsafe extern "system" fn(i32, *const u32),
        bind_rb: unsafe extern "system" fn(u32, u32),
        rb_storage: unsafe extern "system" fn(u32, u32, i32, i32),
        gen_tex: unsafe extern "system" fn(i32, *mut u32),
        del_tex: unsafe extern "system" fn(i32, *const u32),
        bind_tex: unsafe extern "system" fn(u32, u32),
        tex_param: unsafe extern "system" fn(u32, u32, i32),
        tex_image: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
        fb_tex: unsafe extern "system" fn(u32, u32, u32, u32, i32),
        fb_rb: unsafe extern "system" fn(u32, u32, u32, u32),
        check_fb: unsafe extern "system" fn(u32) -> u32,
        get_int: GlGetInteger,
        pixel_store: unsafe extern "system" fn(u32, i32),
        bind_buf: unsafe extern "system" fn(u32, u32),
        read_pixels: unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void),
        viewport: unsafe extern "system" fn(i32, i32, i32, i32),
        #[cfg_attr(not(unix), allow(dead_code))]
        flush: unsafe extern "system" fn(),
        get_error: unsafe extern "system" fn() -> u32,
    }

    impl FboDispatch {
        fn load(ctx: &Context) -> Result<Self, ToolkitError> {
            macro_rules! gl { ($n:literal) => { gl_symbol(&ctx.display, ctx.api, concat!($n, "\0"))? }; }
            unsafe {
                Ok(Self {
                    gen_fb: gl!("glGenFramebuffers"), del_fb: gl!("glDeleteFramebuffers"), bind_fb: gl!("glBindFramebuffer"),
                    gen_rb: gl!("glGenRenderbuffers"), del_rb: gl!("glDeleteRenderbuffers"), bind_rb: gl!("glBindRenderbuffer"),
                    rb_storage: gl!("glRenderbufferStorage"), gen_tex: gl!("glGenTextures"), del_tex: gl!("glDeleteTextures"),
                    bind_tex: gl!("glBindTexture"), tex_param: gl!("glTexParameteri"), tex_image: gl!("glTexImage2D"),
                    fb_tex: gl!("glFramebufferTexture2D"), fb_rb: gl!("glFramebufferRenderbuffer"), check_fb: gl!("glCheckFramebufferStatus"),
                    get_int: gl!("glGetIntegerv"), pixel_store: gl!("glPixelStorei"), bind_buf: gl!("glBindBuffer"),
                    read_pixels: gl!("glReadPixels"), viewport: gl!("glViewport"), flush: gl!("glFlush"), get_error: gl!("glGetError"),
                })
            }
        }
        fn result(&self) -> Result<(), ToolkitError> {
            match unsafe { (self.get_error)() } {
                0 => Ok(()),
                c => Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk gl: gl: {c:?}"))),
            }
        }
    }

    unsafe fn gl_symbol<T: Copy>(dpy: &Display, api: GdkGlApi, name: &'static str) -> Result<T, ToolkitError> {
        let desc = name.trim_end_matches('\0');
        let miss = || ToolkitError::message(ErrorDomain::Native, ErrorKind::NotFound, format!("gdk gl: missing procedure: {desc:?}"));
        let cstr = CStr::from_bytes_with_nul(name.as_bytes()).map_err(|_| miss())?;
        if let Some(lib) = dpy.gl_library(api) && let Ok(sym) = unsafe { lib.get::<T>(cstr.to_bytes_with_nul()) } {
            return Ok(*sym);
        }
        let proc = unsafe { (dpy.dispatch.get_proc_address)(cstr.as_ptr()) }.ok_or_else(miss)?;
        Ok(unsafe { std::mem::transmute_copy(&proc) })
    }

    struct CurrentRestore<'a> { ctx: &'a Context, api: u32, dpy: Handle, prev: Handle, draw: Handle, read: Handle }
    impl<'a> CurrentRestore<'a> {
        fn enter(ctx: &'a Context) -> Result<Self, ToolkitError> {
            let d = &ctx.display.dispatch;
            let api = unsafe { (d.query_api)() };
            let r = ApiRestore(&ctx.display, api);
            ctx.display.bind(ctx.api)?;
            let out = Self {
                ctx, api,
                dpy: unsafe { (d.get_current_display)() }, prev: unsafe { (d.get_current_context)() },
                draw: unsafe { (d.get_current_surface)(EGL_DRAW) }, read: unsafe { (d.get_current_surface)(EGL_READ) },
            };
            ctx.make_current()?;
            std::mem::forget(r);
            Ok(out)
        }
    }
    impl Drop for CurrentRestore<'_> {
        fn drop(&mut self) {
            let d = &self.ctx.display.dispatch;
            unsafe {
                (d.bind_api)(api_token(self.ctx.api));
                (d.make_current)(if self.prev.is_null() { self.ctx.display.handle() } else { self.dpy }, self.draw, self.read, self.prev);
                (d.bind_api)(self.api);
            }
        }
    }

    pub(super) struct Framebuffer {
        context: Rc<Context>,
        gl: FboDispatch,
        options: GdkGlBufferOptions,
        fbo: u32,
        color: u32,
        depth_stencil: u32,
        exported: RefCell<Option<(usize, crate::dmabuf::DmabufFrame)>>,
        #[cfg_attr(not(unix), allow(dead_code))]
        export_gen: Cell<u64>,
        #[cfg_attr(not(unix), allow(dead_code))]
        export_unsupported: Cell<bool>,
    }

    impl Framebuffer {
        pub(super) fn create(context: Rc<Context>, options: GdkGlBufferOptions) -> Result<Self, ToolkitError> {
            if !context.is_current() { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: not current")); }
            if options.width == 0 || options.height == 0 || options.width > i32::MAX as u32 || options.height > i32::MAX as u32
                || u64::from(options.width) * u64::from(options.height) > crate::surface::MAX_SURFACE_PIXELS
            {
                return Err(gl_err(ErrorKind::InvalidGeometry, "gdk gl: invalid dimensions"));
            }
            if context.version()? < (3, 0) { return Err(gl_err(ErrorKind::Unsupported, "GL3 framebuffer storage/readback")); }
            let gl = FboDispatch::load(&context)?;
            let mut r = Self {
                context, gl, options, fbo: 0, color: 0, depth_stencil: 0,
                exported: RefCell::new(None), export_gen: Cell::new(0), export_unsupported: Cell::new(false),
            };
            let (gl, w, h) = (&r.gl, options.width as i32, options.height as i32);
            unsafe {
                (gl.gen_fb)(1, &mut r.fbo);
                (gl.bind_fb)(GL_FRAMEBUFFER, r.fbo);
                (gl.gen_tex)(1, &mut r.color);
                (gl.bind_tex)(GL_TEXTURE_2D, r.color);
                (gl.tex_param)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
                (gl.tex_param)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
                let mut old_unpack = 0;
                (gl.get_int)(GL_PIXEL_UNPACK_BUFFER_BINDING, &mut old_unpack);
                (gl.bind_buf)(GL_PIXEL_UNPACK_BUFFER, 0);
                (gl.tex_image)(GL_TEXTURE_2D, 0, GL_RGBA8 as i32, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, ptr::null());
                (gl.bind_buf)(GL_PIXEL_UNPACK_BUFFER, old_unpack as u32);
                (gl.fb_tex)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, r.color, 0);
                if options.depth || options.stencil {
                    (gl.gen_rb)(1, &mut r.depth_stencil);
                    (gl.bind_rb)(GL_RENDERBUFFER, r.depth_stencil);
                    (gl.rb_storage)(GL_RENDERBUFFER, if options.stencil { GL_DEPTH24_STENCIL8 } else { GL_DEPTH_COMPONENT24 }, w, h);
                    if options.depth { (gl.fb_rb)(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, r.depth_stencil); }
                    if options.stencil { (gl.fb_rb)(GL_FRAMEBUFFER, GL_STENCIL_ATTACHMENT, GL_RENDERBUFFER, r.depth_stencil); }
                }
            }
            if r.fbo == 0 || r.color == 0 || ((options.depth || options.stencil) && r.depth_stencil == 0) {
                gl.result()?;
                return Err(gl_err(ErrorKind::Unsupported, "GL framebuffer object names"));
            }
            let st = unsafe { (gl.check_fb)(GL_FRAMEBUFFER) };
            if st != GL_FRAMEBUFFER_COMPLETE {
                return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk gl: framebuffer incomplete: {st:?}")));
            }
            gl.result()?;
            Ok(r)
        }

        pub(super) fn attach(&self) -> Result<(), ToolkitError> {
            if !self.context.is_current() { return Err(gl_err(ErrorKind::InvalidArgument, "gdk gl: not current")); }
            unsafe { (self.gl.bind_fb)(GL_FRAMEBUFFER, self.fbo); }
            self.gl.result()
        }

        pub(super) fn viewport(&self) -> Result<(), ToolkitError> {
            self.attach()?;
            unsafe { (self.gl.viewport)(0, 0, self.options.width as i32, self.options.height as i32); }
            self.gl.result()
        }

        pub(super) fn read_pixels(&self) -> Result<crate::surface::CpuSurface, ToolkitError> {
            use crate::geometry::PixelDimensions;
            use crate::surface::{CpuSurface, RGBA_CHANNEL_COUNT, RgbaPixel};
            self.attach()?;
            let (w, h) = (self.options.width as usize, self.options.height as usize);
            let mut bytes = vec![0_u8; w * h * RGBA_CHANNEL_COUNT];
            let gl = &self.gl;
            let params = [GL_PACK_ALIGNMENT, GL_PACK_ROW_LENGTH, GL_PACK_SKIP_ROWS, GL_PACK_SKIP_PIXELS];
            let (mut old_buf, mut prev, mut old_swap) = (0, [0; 4], 0);
            unsafe {
                (gl.get_int)(GL_PIXEL_PACK_BUFFER_BINDING, &mut old_buf);
                (gl.bind_buf)(GL_PIXEL_PACK_BUFFER, 0);
                for (i, &p) in params.iter().enumerate() {
                    (gl.get_int)(p, &mut prev[i]);
                    (gl.pixel_store)(p, i32::from(p == GL_PACK_ALIGNMENT));
                }
                if self.context.api == GdkGlApi::Desktop {
                    (gl.get_int)(GL_PACK_SWAP_BYTES, &mut old_swap);
                    (gl.pixel_store)(GL_PACK_SWAP_BYTES, 0);
                }
                (gl.read_pixels)(0, 0, w as i32, h as i32, GL_RGBA, GL_UNSIGNED_BYTE, bytes.as_mut_ptr().cast());
                for (p, v) in params.into_iter().zip(prev) { (gl.pixel_store)(p, v); }
                if self.context.api == GdkGlApi::Desktop { (gl.pixel_store)(GL_PACK_SWAP_BYTES, old_swap); }
                (gl.bind_buf)(GL_PIXEL_PACK_BUFFER, old_buf as u32);
            }
            gl.result()?;
            let mut pixels = Vec::with_capacity(w * h);
            for y in (0..h).rev() {
                for px in bytes[y * w * 4..(y + 1) * w * 4].chunks_exact(4) {
                    let a = if self.options.alpha { px[3] } else { u8::MAX };
                    let s = |c: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
                    pixels.push(RgbaPixel::new(s(px[0]), s(px[1]), s(px[2]), a));
                }
            }
            let dim = PixelDimensions::new(self.options.width, self.options.height).map_err(|_| gl_err(ErrorKind::InvalidGeometry, "gdk gl: invalid dimensions"))?;
            CpuSurface::from_pixels(dim, pixels).map_err(|_| gl_err(ErrorKind::InvalidGeometry, "gdk gl: invalid dimensions"))
        }

        #[cfg(not(unix))]
        pub(super) fn export_dmabuf(&self) -> Result<Option<crate::dmabuf::DmabufFrame>, ToolkitError> {
            Ok(None)
        }

        #[cfg(unix)]
        pub(super) fn export_dmabuf(&self) -> Result<Option<crate::dmabuf::DmabufFrame>, ToolkitError> {
            use crate::dmabuf::{DRM_FORMAT_MOD_INVALID, DmabufFrame, DmabufPlane, fourcc_without_alpha};
            use std::os::fd::{FromRawFd, OwnedFd};
            self.attach()?;
            unsafe { (self.gl.flush)(); }
            let generation = self.export_gen.get().wrapping_add(1);
            self.export_gen.set(generation);
            if let Some((_, cached)) = self.exported.borrow().as_ref() { return Ok(Some(cached.clone().with_generation(generation))); }
            if self.export_unsupported.get() { return Ok(None); }
            let Some(exp) = self.context.display.dmabuf_export else { self.export_unsupported.set(true); return Ok(None); };
            let dpy = self.context.display.handle();
            let attrs = [EGL_GL_TEXTURE_LEVEL_KHR, 0, EGL_NONE];
            let img = unsafe { (exp.create_image)(dpy, self.context.handle, EGL_GL_TEXTURE_2D_KHR, self.color as usize as Handle, attrs.as_ptr()) };
            if img.is_null() { self.export_unsupported.set(true); return Ok(None); }
            let fail = || { unsafe { (exp.destroy_image)(dpy, img) }; self.export_unsupported.set(true); Ok(None) };
            let (mut fourcc, mut nplanes, mut mods) = (0i32, 0i32, [DRM_FORMAT_MOD_INVALID; 4]);
            if unsafe { (exp.export_query)(dpy, img, &mut fourcc, &mut nplanes, ptr::null_mut()) } == EGL_FALSE || !(1..=4).contains(&nplanes) { return fail(); }
            let _ = unsafe { (exp.export_query)(dpy, img, &mut fourcc, &mut nplanes, mods.as_mut_ptr()) };
            let (mut fds, mut strides, mut offsets) = ([-1i32; 4], [0i32; 4], [0i32; 4]);
            let ok = unsafe { (exp.export_image)(dpy, img, fds.as_mut_ptr(), strides.as_mut_ptr(), offsets.as_mut_ptr()) };
            let owned: [Option<Arc<OwnedFd>>; 4] = fds.map(|fd| (fd >= 0).then(|| Arc::new(unsafe { OwnedFd::from_raw_fd(fd) })));
            if ok == EGL_FALSE || owned[0].is_none() { return fail(); }
            let mut planes = Vec::with_capacity(nplanes as usize);
            for i in 0..nplanes as usize {
                let Some(fd) = owned[i].clone().or_else(|| owned[0].clone()) else { return fail() };
                if strides[i] <= 0 || offsets[i] < 0 { return fail(); }
                planes.push(DmabufPlane::from_shared_fd(fd, offsets[i] as u32, strides[i] as u32));
            }
            let fmt = if self.options.alpha { fourcc as u32 } else { fourcc_without_alpha(fourcc as u32) };
            let Ok(frame) = DmabufFrame::new(self.options.width, self.options.height, fmt, mods[0], planes) else { return fail() };
            let frame = frame.with_y_inverted(true).with_generation(generation);
            *self.exported.borrow_mut() = Some((img as usize, frame.clone()));
            Ok(Some(frame))
        }
    }

    impl Drop for Framebuffer {
        fn drop(&mut self) {
            if let Ok(_r) = CurrentRestore::enter(&self.context) {
                unsafe {
                    if let Some((img, _)) = self.exported.borrow_mut().take() && let Some(exp) = self.context.display.dmabuf_export {
                        (exp.destroy_image)(self.context.display.handle(), img as Handle);
                    }
                    if self.color != 0 { (self.gl.del_tex)(1, &self.color); }
                    if self.depth_stencil != 0 { (self.gl.del_rb)(1, &self.depth_stencil); }
                    if self.fbo != 0 { (self.gl.del_fb)(1, &self.fbo); }
                }
            }
        }
    }

    fn api_token(api: GdkGlApi) -> u32 { match api { GdkGlApi::Desktop => EGL_OPENGL_API, GdkGlApi::Es => EGL_OPENGL_ES_API } }

    unsafe fn driver_string(v: *const c_char) -> Result<String, ToolkitError> {
        let bad = || gl_err(ErrorKind::InvalidText, "gdk gl: invalid driver string");
        if v.is_null() { return Err(bad()); }
        String::from_utf8(unsafe { CStr::from_ptr(v) }.to_bytes().to_vec()).map_err(|_| bad())
    }

    fn gl_version(text: &str) -> Result<(i32, i32), ToolkitError> {
        let bad = || gl_err(ErrorKind::InvalidText, "gdk gl: invalid driver string");
        let t = text.strip_prefix("OpenGL ES-CM ").or_else(|| text.strip_prefix("OpenGL ES-CL ")).or_else(|| text.strip_prefix("OpenGL ES ")).unwrap_or(text);
        let mut parts = t.split_ascii_whitespace().next().ok_or_else(bad)?.split('.');
        let major: i32 = parts.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let minor: i32 = parts.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        if major <= 0 || !(0..super::VERSION_RADIX).contains(&minor) { return Err(bad()); }
        Ok((major, minor))
    }
}
