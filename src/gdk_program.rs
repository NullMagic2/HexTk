//! Program options, backend admission, and native program defaults.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;

const WAYLAND_BACKEND: &str = "wayland";
const X11_BACKEND: &str = "x11";
const WIN32_BACKEND: &str = "win32";
const ALL_BACKENDS: &str = "*";

fn err_invalid_text() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "gdk program: invalid text") }
fn err_no_backend() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
pub(crate) enum GdkBackendKind { Wayland, X11, Win32 }

impl GdkBackendKind {
    pub const fn as_str(self) -> &'static str {
        match self { Self::Wayland => WAYLAND_BACKEND, Self::X11 => X11_BACKEND, Self::Win32 => WIN32_BACKEND }
    }
}

pub(crate) fn resolve_allowed_backends(allowed: &str, env_value: Option<&str>) -> Result<Vec<GdkBackendKind>, ToolkitError> {
    let allow_any = allowed.split(',').any(|t| t.trim() == ALL_BACKENDS);
    let allows = |k: GdkBackendKind| allow_any || allowed.split(',').any(|t| t.trim().eq_ignore_ascii_case(k.as_str()));
    let list = match env_value {
        Some("help") => { let _ = writeln!(std::io::stderr().lock(), "Supported GDK backends: wayland, x11, win32"); allowed }
        Some(l) => l,
        None => allowed,
    };
    let mut out = Vec::new();
    let mut push = |k: GdkBackendKind| { if allows(k) && !out.contains(&k) { out.push(k); } };
    for raw in list.split(',') {
        let tok = raw.trim();
        if tok == ALL_BACKENDS {
            #[cfg(target_os = "windows")]
            push(GdkBackendKind::Win32);
            #[cfg(target_os = "linux")]
            push(GdkBackendKind::Wayland);
            #[cfg(unix)]
            push(GdkBackendKind::X11);
        } else if tok.eq_ignore_ascii_case(WIN32_BACKEND) {
            #[cfg(target_os = "windows")]
            push(GdkBackendKind::Win32);
        } else if tok.eq_ignore_ascii_case(WAYLAND_BACKEND) {
            #[cfg(target_os = "linux")]
            push(GdkBackendKind::Wayland);
        } else if tok.eq_ignore_ascii_case(X11_BACKEND) {
            #[cfg(unix)]
            push(GdkBackendKind::X11);
        }
    }
    if out.is_empty() { Err(err_no_backend()) } else { Ok(out) }
}

const GDK_GL_OPTIONS: [(&str, GdkGlFlags); 8] = [
    ("disable", GdkGlFlags::DISABLE), ("always", GdkGlFlags::ALWAYS),
    ("software-draw", GdkGlFlags::SOFTWARE_DRAW), ("software-draw-gl", GdkGlFlags::SOFTWARE_DRAW_GL),
    ("software-draw-surface", GdkGlFlags::SOFTWARE_DRAW_SURFACE), ("texture-rectangle", GdkGlFlags::TEXTURE_RECTANGLE),
    ("legacy", GdkGlFlags::LEGACY), ("gles", GdkGlFlags::GLES),
];

const GDK_DEBUG_OPTIONS: [(GdkDebugFlag, &str); 14] = [
    (GdkDebugFlag::Events, "events"), (GdkDebugFlag::Misc, "misc"),
    (GdkDebugFlag::DragAndDrop, "dnd"), (GdkDebugFlag::InputMethod, "xim"),
    (GdkDebugFlag::NoGrabs, "nograbs"), (GdkDebugFlag::Input, "input"),
    (GdkDebugFlag::Cursor, "cursor"), (GdkDebugFlag::Multihead, "multihead"),
    (GdkDebugFlag::Xinerama, "xinerama"), (GdkDebugFlag::Draw, "draw"),
    (GdkDebugFlag::EventLoop, "eventloop"), (GdkDebugFlag::Frames, "frames"),
    (GdkDebugFlag::Settings, "settings"), (GdkDebugFlag::OpenGl, "opengl"),
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GdkProgramSnapshot {
    pub program_name: Option<String>,
    pub application_name: Option<String>,
    pub program_class: Option<String>,
    pub display_argument: Option<String>,
    pub allowed_backends: String,
    pub show_events: bool,
    pub debug_flags: Vec<GdkDebugFlag>,
    pub startup: GdkStartupPolicy,
    pub core_devices_only: bool,
    pub initialized: bool,
}

struct ProgramInner {
    state: RefCell<GdkProgramSnapshot>,
    class_from_arguments: Cell<bool>,
    native_windows_reported: Cell<bool>,
}

#[derive(Clone)]
pub struct GdkProgram(Rc<ProgramInner>);

impl std::fmt::Debug for GdkProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GdkProgram").field("snapshot", &self.snapshot()).finish()
    }
}

impl Default for GdkProgram {
    fn default() -> Self { Self::new(None).expect("empty program configuration") }
}

impl GdkProgram {
    pub fn set_allowed_backends(&self, backends: &str) -> Result<(), ToolkitError> {
        validate_text(backends)?;
        self.0.state.borrow_mut().allowed_backends = backends.to_owned();
        Ok(())
    }

    pub fn new(program_name: Option<&str>) -> Result<Self, ToolkitError> {
        program_name.map_or(Ok(()), validate_text)?;
        Ok(Self(Rc::new(ProgramInner {
            state: RefCell::new(GdkProgramSnapshot {
                program_name: program_name.map(str::to_owned), application_name: None,
                program_class: program_name.map(default_class), display_argument: None,
                allowed_backends: ALL_BACKENDS.to_owned(), show_events: false, debug_flags: Vec::new(),
                startup: GdkStartupPolicy::default(), core_devices_only: false, initialized: false,
            }),
            class_from_arguments: Cell::new(false), native_windows_reported: Cell::new(false),
        })))
    }

    pub(crate) fn from_process() -> Result<Self, ToolkitError> {
        let arg = std::env::args_os().next();
        let name = arg.as_deref().map(|a| {
            std::path::Path::new(a).file_name().unwrap_or(a).to_str().ok_or_else(err_invalid_text)
        }).transpose()?;
        Self::new(name)
    }

    pub fn get_application_name(&self) -> Option<String> {
        let s = self.0.state.borrow();
        s.application_name.as_ref().or(s.program_name.as_ref()).cloned()
    }

    pub fn snapshot(&self) -> GdkProgramSnapshot { self.0.state.borrow().clone() }
    pub(crate) fn shares_authority_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub(crate) fn get_display_arg_name(&self) -> Option<String> { self.0.state.borrow().display_argument.clone() }
    pub(crate) fn debug_flags(&self) -> Vec<GdkDebugFlag> { self.0.state.borrow().debug_flags.clone() }

    pub fn disable_multidevice(&self) -> bool {
        let mut s = self.0.state.borrow_mut();
        if s.initialized { return false; }
        s.core_devices_only = true;
        true
    }

    pub(crate) fn parse_args(&self, arguments: &mut Vec<String>) -> Result<usize, ToolkitError> {
        if self.0.state.borrow().initialized { return Ok(0); }
        for arg in arguments.iter() { validate_text(arg)?; }
        self.pre_parse_env()?;
        {
            let mut s = self.0.state.borrow_mut();
            if s.program_name.is_none() {
                s.program_name = Some(arguments.first().map_or_else(|| "<unknown>".to_owned(), |n| path_basename(n)));
            }
        }
        let (mut display, mut parsed, mut sep, mut stop, mut unknown, mut i) =
            (None, vec![false; arguments.len()], None, false, false, 1);
        while i < arguments.len() {
            let arg = arguments[i].as_str();
            if arg.len() > 1 && arg.starts_with('-') && !stop {
                match arg.strip_prefix("--") {
                    Some("") => { sep = Some(i); stop = true; }
                    Some(opt) => {
                        let (name, inline) = opt.split_once('=').map_or((opt, None), |(n, v)| (n, Some(v)));
                        if matches!(name, "class" | "name" | "display" | "gdk-debug" | "gdk-no-debug") {
                            parsed[i] = true;
                            let value = match inline {
                                Some(v) => v,
                                None => {
                                    i += 1;
                                    let v = arguments.get(i).ok_or_else(|| {
                                        ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "gdk program: missing option value")
                                    })?;
                                    parsed[i] = true;
                                    v.as_str()
                                }
                            };
                            if name == "display" { display = Some(value.to_owned()); }
                            else { self.apply_option(name, value)?; }
                        } else {
                            unknown = true;
                        }
                    }
                    None => unknown = true,
                }
            } else if unknown || arg.starts_with('-') {
                sep = None;
            }
            i += 1;
        }
        if let Some(s) = sep { parsed[s] = true; }
        if let Some(d) = display { self.0.state.borrow_mut().display_argument = Some(d); }
        let before = arguments.len();
        let mut flags = parsed.into_iter();
        arguments.retain(|_| !flags.next().unwrap_or(false));
        Ok(before - arguments.len())
    }

    fn apply_option(&self, name: &str, value: &str) -> Result<(), ToolkitError> {
        let mut s = self.0.state.borrow_mut();
        match name {
            "class" => {
                if !self.0.class_from_arguments.replace(true) { s.program_class = Some(value.to_owned()); }
            }
            "name" => s.program_name = Some(value.to_owned()),
            "gdk-debug" | "gdk-no-debug" => {
                let flags = parse_debug_flags(value);
                if flags.is_empty() && !value.is_empty() {
                    return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unsupported, "gdk program: unsupported debug flag"));
                }
                if name == "gdk-debug" {
                    for f in flags { if !s.debug_flags.contains(&f) { s.debug_flags.push(f); } }
                } else {
                    s.debug_flags.retain(|f| !flags.contains(f));
                }
                s.show_events = s.debug_flags.contains(&GdkDebugFlag::Events);
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn prepare_opening(&self) -> Result<Vec<GdkBackendKind>, ToolkitError> {
        self.mark_opened()?;
        let env = match std::env::var("GDK_BACKEND") {
            Ok(v) => Some(v),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => return Err(err_no_backend()),
        };
        resolve_allowed_backends(&self.snapshot().allowed_backends, env.as_deref())
    }

    pub(crate) fn preferred_env_display_name(&self) -> Option<String> {
        let env_backend = std::env::var("GDK_BACKEND").ok();
        let backends = resolve_allowed_backends(&self.snapshot().allowed_backends, env_backend.as_deref())
            .unwrap_or_else(|_| {
                #[cfg(target_os = "windows")]
                { vec![GdkBackendKind::Win32] }
                #[cfg(not(target_os = "windows"))]
                { vec![GdkBackendKind::Wayland, GdkBackendKind::X11] }
            });
        for b in backends {
            match b {
                GdkBackendKind::Win32 => return Some(WIN32_BACKEND.to_owned()),
                GdkBackendKind::Wayland => {
                    if let Ok(name) = std::env::var("WAYLAND_DISPLAY") && !name.is_empty() { return Some(name); }
                }
                GdkBackendKind::X11 => {
                    if let Ok(name) = std::env::var("DISPLAY") && !name.is_empty() { return Some(name); }
                }
            }
        }
        None
    }

    pub(crate) fn mark_opened(&self) -> Result<(), ToolkitError> {
        if !self.0.state.borrow().initialized { self.pre_parse_env()?; }
        Ok(())
    }

    fn pre_parse_env(&self) -> Result<(), ToolkitError> {
        let read = |n| std::env::var_os(n).map(|v| v.to_string_lossy().into_owned());
        let (debug, gl, rendering) = (read("GDK_DEBUG"), read("GDK_GL"), read("GDK_RENDERING"));
        for v in [&debug, &gl, &rendering].into_iter().flatten() { validate_text(v)?; }
        let trace = match read("GTK_TRACE_FD") {
            Some(v) => trace_descriptor(&v).ok().map(GdkTraceRequest::Descriptor),
            None => std::env::var_os("GTK_TRACE").map(|_| GdkTraceRequest::Session),
        };
        let mut s = self.0.state.borrow_mut();
        s.program_class = s.program_name.as_deref().map(default_class);
        if let Some(v) = &debug {
            s.debug_flags = parse_debug_flags(v);
            s.show_events = s.debug_flags.contains(&GdkDebugFlag::Events);
        }
        if let Some(v) = &gl {
            s.startup.gl = GdkGlFlags(parse_flag_bits(v, &GDK_GL_OPTIONS.map(|(n, f)| (n, f.bits()))));
        }
        if let Some(m) = match rendering.as_deref() {
            Some("similar") => Some(GdkRenderingMode::Similar),
            Some("image") => Some(GdkRenderingMode::Image),
            Some("recording") => Some(GdkRenderingMode::Recording),
            _ => None,
        } { s.startup.rendering = m; }
        s.startup.trace = trace;
        s.initialized = true;
        drop(s);
        if std::env::var_os("GDK_NATIVE_WINDOWS").is_some() && !self.0.native_windows_reported.replace(true) {
            let _ = writeln!(std::io::stderr().lock(),
                "Gdk-WARNING **: GDK_NATIVE_WINDOWS is not supported in GTK3; use gdk_window_ensure_native() for native windows.");
        }
        Ok(())
    }

    pub(crate) fn show_native_event(&self, event: &crate::x11::X11Event) {
        if !self.0.state.borrow().show_events { return; }
        let _ = writeln!(std::io::stderr().lock(),
            "Hex Toolkit X11 event {:?}: sequence={:?} synthetic={}",
            std::mem::discriminant(&event.kind), event.sequence, event.synthetic);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDebugFlag {
    Events, Misc, DragAndDrop, InputMethod, NoGrabs, Input, Cursor,
    Multihead, Xinerama, Draw, EventLoop, Frames, Settings, OpenGl,
}

fn parse_debug_flags(value: &str) -> Vec<GdkDebugFlag> {
    let keys: [(&str, u32); 14] = std::array::from_fn(|i| (GDK_DEBUG_OPTIONS[i].1, 1 << i));
    let selected = parse_flag_bits(value, &keys);
    GDK_DEBUG_OPTIONS.into_iter().enumerate().filter(|(i, _)| selected & (1 << i) != 0).map(|(_, (f, _))| f).collect()
}

fn parse_flag_bits(value: &str, keys: &[(&str, u32)]) -> u32 {
    if value.eq_ignore_ascii_case("help") {
        let mut out = std::io::stderr().lock();
        let _ = write!(out, "Supported debug values:");
        for (n, _) in keys { let _ = write!(out, " {n}"); }
        let _ = writeln!(out, " all help");
        return 0;
    }
    let norm = |b: u8| if b == b'_' { b'-' } else { b.to_ascii_lowercase() };
    let same = |a: &str, b: &str| a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| norm(x) == norm(y));
    let (mut selected, mut invert) = (0u32, false);
    for tok in value.split([':', ';', ',', ' ', '\t']) {
        if same("all", tok) { invert = true; }
        else { for (k, bits) in keys { if same(k, tok) { selected |= *bits; } } }
    }
    if invert { keys.iter().fold(0, |m, (_, b)| m | b) & !selected } else { selected }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkGlFlags(u32);

impl GdkGlFlags {
    pub(crate) const DISABLE: Self = Self(1 << 0);
    const ALWAYS: Self = Self(1 << 1);
    const SOFTWARE_DRAW_GL: Self = Self(1 << 2);
    const SOFTWARE_DRAW_SURFACE: Self = Self(1 << 3);
    const SOFTWARE_DRAW: Self = Self(Self::SOFTWARE_DRAW_GL.0 | Self::SOFTWARE_DRAW_SURFACE.0);
    const TEXTURE_RECTANGLE: Self = Self(1 << 4);
    pub(crate) const LEGACY: Self = Self(1 << 5);
    pub(crate) const GLES: Self = Self(1 << 6);

    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn bits(self) -> u32 { self.0 }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkRenderingMode { #[default] Similar, Image, Recording }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkTraceRequest { Descriptor(i32), Session }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkStartupPolicy { pub gl: GdkGlFlags, pub rendering: GdkRenderingMode, pub trace: Option<GdkTraceRequest> }

fn trace_descriptor(value: &str) -> Result<i32, ToolkitError> {
    let v = value.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, digits) = match v.as_bytes().first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    let mut num = 0i64;
    for b in digits.bytes().take_while(u8::is_ascii_digit) {
        num = num.checked_mul(10).and_then(|n| n.checked_add(i64::from(b - b'0'))).ok_or_else(err_invalid_text)?;
    }
    i32::try_from(if neg { -num } else { num }).map_err(|_| err_invalid_text())
}

#[doc(hidden)]
pub(crate) struct GdkInitializationInner {
    manager: crate::gdk_desktop::GdkNativeDisplayManager,
    running: Cell<bool>,
}

#[derive(Clone)]
pub(crate) struct GdkInitialization(Rc<GdkInitializationInner>);

crate::impl_rc_handle!(GdkInitialization => GdkInitializationInner);
pub(crate) type WeakGdkInitialization = crate::handle::WeakHandle<GdkInitialization>;

struct RunningGuard<'a>(&'a Cell<bool>);
impl Drop for RunningGuard<'_> { fn drop(&mut self) { self.0.set(false); } }

impl GdkInitialization {
    pub fn new(manager: &crate::gdk_desktop::GdkNativeDisplayManager) -> Self {
        if let Some(existing) = manager.initialization_authority() { return existing; }
        let init = Self(Rc::new(GdkInitializationInner { manager: manager.clone(), running: Cell::new(false) }));
        manager.register_initialization_authority(init.downgrade());
        init
    }

    pub fn downgrade(&self) -> WeakGdkInitialization { crate::handle::RcHandle::downgrade(self) }
    pub fn program(&self) -> GdkProgram { self.0.manager.program() }

    pub async fn init_check(
        &self, arguments: &mut Vec<String>, cookie: Option<crate::x11::X11Cookie>, timeout: std::time::Duration,
    ) -> Result<crate::gdk_desktop::GdkNativeDisplay, ToolkitError> {
        if self.0.running.replace(true) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "gdk initialization: already running"));
        }
        let _guard = RunningGuard(&self.0.running);
        let program = self.program();
        if let Err(err) = program.parse_args(arguments) {
            let _ = writeln!(std::io::stderr().lock(), "GDK argument parsing: {err}");
            program.mark_opened().map_err(|e| {
                ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk initialization: program: {e:?}"))
            })?;
        }
        let manager = self.0.manager.clone();
        if let Some(display) = manager.get_default_display() { return Ok(display); }
        let name = program.get_display_arg_name().or_else(|| program.preferred_env_display_name()).ok_or_else(|| {
            let inner = ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: missing display name");
            ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk initialization: program: {inner:?}"))
        })?;
        let opening = crate::gdk_desktop::GdkDisplayOpening::new();
        let display = manager.open_display_with_opening(&name, cookie, timeout, &opening).await.map_err(|e| {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk initialization: native: {e:?}"))
        })?;
        if display.is_closed() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "gdk initialization: closed during opening"));
        }
        Ok(display)
    }
}

fn path_basename(path: &str) -> String {
    if path.is_empty() { return ".".to_owned(); }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() { "/".to_owned() } else { trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned() }
}

fn validate_text(text: &str) -> Result<(), ToolkitError> {
    if text.contains('\0') { Err(err_invalid_text()) } else { Ok(()) }
}

fn default_class(name: &str) -> String {
    let mut class = name.to_owned();
    if let Some(first) = class.get_mut(..1) { first.make_ascii_uppercase(); }
    class
}

#[cfg(test)]
mod tests {
    use super::{ErrorDomain, ErrorKind, GdkBackendKind, ToolkitError, resolve_allowed_backends};

    #[test]
    fn backend_resolution_respects_order_and_intersection() {
        #[cfg(target_os = "linux")]
        {
            assert_eq!(resolve_allowed_backends("*", None).unwrap(), vec![GdkBackendKind::Wayland, GdkBackendKind::X11]);
            assert_eq!(resolve_allowed_backends("*", Some("x11")).unwrap(), vec![GdkBackendKind::X11]);
            assert_eq!(resolve_allowed_backends("*", Some("wayland")).unwrap(), vec![GdkBackendKind::Wayland]);
            assert_eq!(resolve_allowed_backends("*", Some("x11,wayland")).unwrap(), vec![GdkBackendKind::X11, GdkBackendKind::Wayland]);
            assert_eq!(resolve_allowed_backends("x11", Some("wayland,x11")).unwrap(), vec![GdkBackendKind::X11]);
            assert_eq!(
                resolve_allowed_backends("wayland", Some("x11")),
                Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
            );
            assert_eq!(
                resolve_allowed_backends("*", Some("win32")),
                Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
            );
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(resolve_allowed_backends("*", None).unwrap(), vec![GdkBackendKind::Win32]);
            assert_eq!(resolve_allowed_backends("*", Some("win32")).unwrap(), vec![GdkBackendKind::Win32]);
            assert_eq!(resolve_allowed_backends("win32", Some("wayland,win32")).unwrap(), vec![GdkBackendKind::Win32]);
        }
        assert_eq!(GdkBackendKind::Win32.as_str(), "win32");
        assert_eq!(
            resolve_allowed_backends("*", Some("unknown")),
            Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
        );
    }
}
