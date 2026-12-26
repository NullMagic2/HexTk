//! GTK URI launching: GIO default handlers, desktop files, and the OpenURI portal.

use crate::desktop_bus::{BusMessage, BusMessageKind, BusValue, DesktopBusConnection};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::future::Future;
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_URI_RESPONSE_TIMEOUT: Duration = Duration::from_secs(300);
const RECEIVE_SLICE: Duration = Duration::from_millis(100);
const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const REQUEST_PREFIX: &str = "/org/freedesktop/portal/desktop/request/";
const BUS_NAME: &str = "org.freedesktop.DBus";
const DESKTOP_GROUP: &str = "Desktop Entry";
const MIMEAPPS: &str = "mimeapps.list";
const TEXT_MIME: &str = "text/plain";
const OCTET_MIME: &str = "application/octet-stream";

const TERMINALS: [(&str, Option<&str>); 12] = [
    ("xdg-terminal-exec", None), ("kgx", Some("-e")), ("gnome-terminal", Some("--")),
    ("mate-terminal", Some("-x")), ("xfce4-terminal", Some("-x")), ("tilix", Some("-e")),
    ("konsole", Some("-e")), ("nxterm", Some("-e")), ("color-xterm", Some("-e")),
    ("rxvt", Some("-e")), ("dtterm", Some("-e")), ("xterm", Some("-e")),
];

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}
fn err_msg(kind: ErrorKind, msg: String) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, kind, msg)
}
fn bad_entry(what: impl std::fmt::Debug) -> ToolkitError {
    err_msg(ErrorKind::InvalidArgument, format!("uri launch: invalid desktop entry: {what:?}"))
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UriParent(String);

impl UriParent {
    pub fn x11(window: &crate::gdk_window::GdkWindow) -> Result<Self, ToolkitError> {
        if window.is_destroyed() || window.get_display().is_closed() {
            return Err(err(ErrorKind::Stale, "uri launch: stale parent"));
        }
        Ok(Self(format!("x11:{:x}", window.native_window().id())))
    }
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn win32(window: &crate::gdk_window::GdkWindow) -> Result<Self, ToolkitError> {
        if window.is_destroyed() || window.get_display().is_closed() {
            return Err(err(ErrorKind::Stale, "uri launch: stale parent"));
        }
        let hwnd = window
            .native_display()
            .worker()
            .win32_surface(window.native_window().id())
            .map_or(0, |h| h.hwnd);
        Ok(Self(format!("win32:{hwnd:x}")))
    }
    pub fn as_str(&self) -> &str { &self.0 }
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn win32_hwnd(&self) -> usize {
        let raw = self.0.trim();
        let Some(rest) = raw.strip_prefix("win32:") else {
            return 0;
        };
        let hex = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")).unwrap_or(rest);
        usize::from_str_radix(hex, 16).unwrap_or(0)
    }
    #[cfg(not(target_os = "windows"))]
    fn unrealized_x11() -> Self { Self("x11:0".to_owned()) }
    #[cfg(target_os = "windows")]
    fn unrealized_win32() -> Self { Self("win32:0".to_owned()) }
}

#[derive(Clone, Debug)]
pub struct UriLaunchRequest {
    uri: String,
    parent: UriParent,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    ask: bool,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    activation_token: Option<String>,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    timeout: Duration,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    await_response: bool,
}

impl UriLaunchRequest {
    fn from_uri(uri: &str) -> Self {
        Self {
            uri: uri.to_owned(), parent: UriParent::default(), ask: false,
            activation_token: None, timeout: DEFAULT_URI_RESPONSE_TIMEOUT, await_response: true,
        }
    }

    pub fn new(uri: &str) -> Result<Self, ToolkitError> {
        let Some((scheme, _)) = uri.split_once(':') else {
            return Err(err(ErrorKind::InvalidText, "uri launch: invalid uri"));
        };
        if uri.chars().any(|c| c.is_control() || c.is_whitespace()) || !valid_scheme(scheme) {
            return Err(err(ErrorKind::InvalidText, "uri launch: invalid uri"));
        }
        if scheme.eq_ignore_ascii_case("file") {
            return Err(err(ErrorKind::Unsupported, "uri launch: unsupported file uri"));
        }
        Ok(Self::from_uri(uri))
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn forwarded(uri: &str) -> Result<Self, ToolkitError> {
        if uri.contains('\0') { return Err(err(ErrorKind::InvalidText, "uri launch: invalid uri")); }
        if uri.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case("file")) {
            return Err(err(ErrorKind::Unsupported, "uri launch: unsupported file uri"));
        }
        Ok(Self::from_uri(uri))
    }

    pub fn uri(&self) -> &str { &self.uri }
    pub fn parent(&self) -> &UriParent { &self.parent }
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub(crate) fn with_parent(mut self, parent: UriParent) -> Self { self.parent = parent; self }
    pub fn with_timeout(mut self, timeout: Duration) -> Self { self.timeout = timeout; self }
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub(crate) fn with_response_wait(mut self, await_response: bool) -> Self {
        self.await_response = await_response;
        self
    }

    pub fn launch(self) -> Result<UriLaunchFuture, ToolkitError> {
        let completion = Arc::new(Mutex::new(Completion::default()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (output, cancel) = (completion.clone(), cancelled.clone());
        crate::concurrency::submit_net(move || {
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| launch(&self, &cancel)))
                .unwrap_or_else(|_| Err(err(ErrorKind::InvalidArgument, "uri launch: worker panicked")));
            let waker = { let mut s = lock(&output); s.result = Some(result); s.waker.take() };
            if let Some(w) = waker { w.wake(); }
        })
        .map_err(|e| err_msg(ErrorKind::Io, format!("uri launch: io: {e}")))?;
        Ok(UriLaunchFuture { completion, cancelled })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UriLaunchResponse { Success, UserCancelled, Other(u32) }

#[derive(Default)]
struct Completion {
    result: Option<Result<UriLaunchResponse, ToolkitError>>,
    waker: Option<Waker>,
}

fn lock(c: &Mutex<Completion>) -> MutexGuard<'_, Completion> {
    c.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct UriLaunchFuture {
    completion: Arc<Mutex<Completion>>,
    cancelled: Arc<AtomicBool>,
}

impl UriLaunchFuture {
    pub fn ready(result: Result<UriLaunchResponse, ToolkitError>) -> Self {
        Self {
            completion: Arc::new(Mutex::new(Completion { result: Some(result), waker: None })),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn cancel(&self) -> bool { !self.cancelled.swap(true, Ordering::AcqRel) }
}

impl Future for UriLaunchFuture {
    type Output = Result<UriLaunchResponse, ToolkitError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = lock(&self.completion);
        match s.result.take() {
            Some(r) => Poll::Ready(r),
            None => { s.waker = Some(cx.waker().clone()); Poll::Pending }
        }
    }
}

impl Drop for UriLaunchFuture { fn drop(&mut self) { self.cancel(); } }

fn returned(msg: BusMessage) -> Result<BusMessage, ToolkitError> {
    match msg.kind {
        BusMessageKind::MethodReturn => Ok(msg),
        BusMessageKind::Error => Err(crate::desktop_bus::remote_bus_error(msg).into()),
        _ => Err(err(ErrorKind::Native, "method return kind")),
    }
}

fn dict(key: &str, value: BusValue) -> BusValue {
    BusValue::DictEntry(Box::new(BusValue::String(key.to_owned())), Box::new(BusValue::Variant(Box::new(value))))
}

fn random_token() -> Result<String, ToolkitError> {
    let mut rnd = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut rnd))
        .map_err(|e| err_msg(ErrorKind::Io, format!("uri launch: io: {e:?}")))?;
    let mut tok = String::from("hex_toolkit_");
    for b in rnd { let _ = write!(tok, "{b:02x}"); }
    Ok(tok)
}

fn owner_changed(m: &BusMessage, owner: &str) -> bool {
    m.kind == BusMessageKind::Signal
        && m.sender.as_deref() == Some(BUS_NAME)
        && m.path.as_deref() == Some("/org/freedesktop/DBus")
        && m.interface.as_deref() == Some(BUS_NAME)
        && m.member.as_deref() == Some("NameOwnerChanged")
        && matches!(m.body.as_slice(), [BusValue::String(n), BusValue::String(o), BusValue::String(new)]
            if n == PORTAL_NAME && o == owner && new != owner)
}

fn is_response(m: &BusMessage, owner: &str) -> bool {
    m.kind == BusMessageKind::Signal
        && m.sender.as_deref() == Some(owner)
        && m.interface.as_deref() == Some(REQUEST_IFACE)
        && m.member.as_deref() == Some("Response")
}

fn read_response(m: &BusMessage) -> Result<PortalOutcome, ToolkitError> {
    let [BusValue::U32(code), BusValue::Array { element_signature, values }] = m.body.as_slice() else {
        return Err(err(ErrorKind::Native, "portal Response signature"));
    };
    if element_signature != "{sv}" {
        return Err(err(ErrorKind::Native, "portal Response signature"));
    }
    let results = values.iter().filter_map(|e| match e {
        BusValue::DictEntry(k, v) => match (&**k, &**v) {
            (BusValue::String(k), BusValue::Variant(v)) => Some((k.clone(), (**v).clone())),
            _ => None,
        },
        _ => None,
    }).collect();
    Ok(PortalOutcome::Response(*code, results))
}

pub(crate) struct PortalCall {
    pub interface: &'static str,
    pub method: &'static str,
    pub minimum_version: u32,
    pub arguments: Vec<BusValue>,
    pub options: Vec<BusValue>,
    pub timeout: Option<Duration>,
    pub await_response: bool,
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) enum PortalOutcome {
    Unavailable(ToolkitError),
    Failed(ToolkitError),
    Response(u32, Vec<(String, BusValue)>),
}

pub(crate) fn portal_option(key: &str, value: BusValue) -> BusValue { dict(key, value) }

#[cfg(target_os = "windows")]
fn launch(req: &UriLaunchRequest, cancelled: &AtomicBool) -> Result<UriLaunchResponse, ToolkitError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(err(ErrorKind::Unavailable, "uri launch: cancelled"));
    }
    let owner_hwnd = req.parent.win32_hwnd();
    crate::win32::shell::open_uri_native(&req.uri, owner_hwnd)?;
    Ok(UriLaunchResponse::Success)
}

#[cfg(not(target_os = "windows"))]
fn launch(req: &UriLaunchRequest, cancelled: &AtomicBool) -> Result<UriLaunchResponse, ToolkitError> {
    let mut options = Vec::new();
    if req.ask { options.push(dict("ask", BusValue::Bool(true))); }
    if let Some(t) = &req.activation_token {
        options.push(dict("activation_token", BusValue::String(t.clone())));
    }
    let minimum_version = if req.activation_token.is_some() { 4 } else if req.ask { 3 } else { 1 };
    let call = PortalCall {
        interface: "org.freedesktop.portal.OpenURI", method: "OpenURI", minimum_version,
        arguments: vec![BusValue::String(req.parent.as_str().to_owned()), BusValue::String(req.uri.clone())],
        options, timeout: Some(req.timeout), await_response: req.await_response,
    };
    match portal_request(call, cancelled) {
        PortalOutcome::Unavailable(e) | PortalOutcome::Failed(e) => Err(e),
        PortalOutcome::Response(0, _) => Ok(UriLaunchResponse::Success),
        PortalOutcome::Response(1, _) => Ok(UriLaunchResponse::UserCancelled),
        PortalOutcome::Response(other, _) => Ok(UriLaunchResponse::Other(other)),
    }
}

pub(crate) fn portal_request(call: PortalCall, cancelled: &AtomicBool) -> PortalOutcome {
    let check = || {
        if cancelled.load(Ordering::Acquire) { Err(err(ErrorKind::Unavailable, "uri launch: cancelled")) }
        else { Ok(()) }
    };
    let prepared = (|| {
        check()?;
        let mut bus = DesktopBusConnection::connect_session()?;
        check()?;
        bus.add_match(&format!("type='signal',sender='{BUS_NAME}',interface='{BUS_NAME}',member='NameOwnerChanged',arg0='{PORTAL_NAME}'"))?;
        check()?;
        if bus.get_name_owner(PORTAL_NAME).is_err() {
            let reply = returned(bus.call(
                BUS_NAME, "/org/freedesktop/DBus", BUS_NAME, "StartServiceByName",
                vec![BusValue::String(PORTAL_NAME.to_owned()), BusValue::U32(0)],
            )?)?;
            if !matches!(reply.body.as_slice(), [BusValue::U32(1 | 2)]) {
                return Err(err(ErrorKind::Native, "StartServiceByName result"));
            }
        }
        check()?;
        let owner = bus.get_name_owner(PORTAL_NAME)?;
        check()?;
        bus.add_match(&format!("type='signal',sender='{owner}',interface='{REQUEST_IFACE}',member='Response'"))?;
        check()?;
        let reply = returned(bus.call(
            &owner, PORTAL_PATH, "org.freedesktop.DBus.Properties", "Get",
            vec![BusValue::String(call.interface.to_owned()), BusValue::String("version".to_owned())],
        )?)?;
        let [BusValue::Variant(v)] = reply.body.as_slice() else {
            return Err(err(ErrorKind::Native, "portal version variant"));
        };
        let BusValue::U32(ver) = **v else { return Err(err(ErrorKind::Native, "portal version type")); };
        if ver == 0 || ver < call.minimum_version {
            return Err(err_msg(ErrorKind::Unsupported, format!("uri launch: unsupported portal version: {ver:?}")));
        }
        if bus.take_pending().iter().any(|m| owner_changed(m, &owner)) {
            return Err(err(ErrorKind::InvalidArgument, "uri launch: portal owner changed"));
        }
        check()?;
        Ok((bus, owner))
    })();
    let (mut bus, owner) = match prepared { Ok(p) => p, Err(e) => return PortalOutcome::Unavailable(e) };
    let token = match random_token() { Ok(t) => t, Err(e) => return PortalOutcome::Unavailable(e) };
    let sender = bus.unique_name().trim_start_matches(':').replace('.', "_");
    let predicted = format!("{REQUEST_PREFIX}{sender}/{token}");
    let mut options = vec![dict("handle_token", BusValue::String(token))];
    options.extend(call.options);
    let mut body = call.arguments;
    body.push(BusValue::Array { element_signature: "{sv}".to_owned(), values: options });
    let mut msg = BusMessage::new(BusMessageKind::MethodCall, body);
    msg.destination = Some(owner.clone());
    msg.path = Some(PORTAL_PATH.to_owned());
    msg.interface = Some(call.interface.to_owned());
    msg.member = Some(call.method.to_owned());
    let mut req_path: Option<String> = None;
    let outcome = (|| {
        check()?;
        let serial = bus.send(msg)?;
        let deadline = call.timeout.and_then(|t| Instant::now().checked_add(t));
        let mut early: Vec<BusMessage> = Vec::new();
        loop {
            check()?;
            let rem = deadline.map_or(RECEIVE_SLICE, |d| d.saturating_duration_since(Instant::now()));
            if rem.is_zero() { return Err(err(ErrorKind::InvalidArgument, "uri launch: timed out")); }
            let Some(m) = bus.receive(RECEIVE_SLICE.min(rem))? else { continue };
            if owner_changed(&m, &owner) {
                return Err(err(ErrorKind::InvalidArgument, "uri launch: portal owner changed"));
            }
            let is_reply = matches!(m.kind, BusMessageKind::MethodReturn | BusMessageKind::Error)
                && m.reply_serial == Some(serial)
                && m.destination.as_deref() == Some(bus.unique_name())
                && (m.sender.as_deref() == Some(owner.as_str())
                    || (m.kind == BusMessageKind::Error && m.sender.as_deref() == Some(BUS_NAME)));
            if is_reply {
                if req_path.is_some() { return Err(err(ErrorKind::Native, "duplicate portal reply")); }
                let reply = returned(m)?;
                let [BusValue::ObjectPath(path)] = reply.body.as_slice() else {
                    return Err(err(ErrorKind::Native, "portal request handle"));
                };
                if !path.starts_with(REQUEST_PREFIX) {
                    return Err(err(ErrorKind::Native, "portal request namespace"));
                }
                req_path = Some(path.clone());
                if !call.await_response { return Ok(PortalOutcome::Response(0, Vec::new())); }
                if let Some(resp) = early.iter().find(|e| e.path.as_deref() == Some(path.as_str())) {
                    return read_response(resp);
                }
            } else if is_response(&m, &owner) {
                match req_path.as_deref() {
                    None => early.push(m),
                    Some(p) if m.path.as_deref() == Some(p) => return read_response(&m),
                    Some(_) => {}
                }
            }
        }
    })();
    match outcome {
        Ok(o) => o,
        Err(e) => {
            let path = req_path.as_deref().unwrap_or(&predicted);
            let _ = bus.call(&owner, path, REQUEST_IFACE, "Close", Vec::new());
            PortalOutcome::Failed(e)
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopDirectories {
    pub config: Vec<PathBuf>,
    pub data: Vec<PathBuf>,
    pub desktops: Vec<String>,
}

impl DesktopDirectories {
    pub fn from_environment() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let single = |name: &str, fb: &str| {
            std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
                .or_else(|| home.as_ref().map(|h| h.join(fb)))
        };
        let list = |name: &str, fb: &str| {
            std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| fb.to_owned())
                .split(':').filter(|e| !e.is_empty()).map(PathBuf::from).collect::<Vec<_>>()
        };
        let mut config: Vec<_> = single("XDG_CONFIG_HOME", ".config").into_iter().collect();
        config.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
        let mut data: Vec<_> = single("XDG_DATA_HOME", ".local/share").into_iter().collect();
        data.extend(list("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"));
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
            .split(':').filter(|n| !n.is_empty()).map(str::to_ascii_lowercase).collect();
        Self { config, data, desktops }
    }
}

type KeyGroups = Vec<(String, Vec<(String, String)>)>;

fn read_key_file(path: &Path) -> Option<KeyGroups> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut groups: KeyGroups = Vec::new();
    for line in text.lines() {
        let l = line.trim_start();
        if l.is_empty() || l.starts_with('#') { continue; }
        if let Some(name) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            groups.push((name.to_owned(), Vec::new()));
        } else if let (Some((k, v)), Some(g)) = (l.split_once('='), groups.last_mut()) {
            g.1.push((k.trim_end().to_owned(), v.trim_start().to_owned()));
        }
    }
    Some(groups)
}

fn key_file_value<'a>(groups: &'a [(String, Vec<(String, String)>)], group: &str, key: &str) -> Option<&'a str> {
    groups.iter().filter(|(n, _)| n == group).flat_map(|(_, e)| e.iter())
        .find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn key_file_strings(value: &str, list: bool) -> Vec<String> {
    let mut items = vec![String::new()];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let cur = items.last_mut().expect("non-empty");
        match c {
            '\\' => match chars.next() {
                Some('s') => cur.push(' '),
                Some('n') => cur.push('\n'),
                Some('t') => cur.push('\t'),
                Some('r') => cur.push('\r'),
                Some(o) => cur.push(o),
                None => {}
            },
            ';' if list => items.push(String::new()),
            o => cur.push(o),
        }
    }
    if list { items.retain(|s| !s.is_empty()); }
    items
}

fn key_bool(v: Option<&str>) -> bool { v.is_some_and(|v| v.trim() == "true") }

#[derive(Default)]
struct MimeTweaks {
    defaults: BTreeMap<String, Vec<String>>,
    additions: BTreeMap<String, Vec<String>>,
    removals: BTreeMap<String, Vec<String>>,
}

impl MimeTweaks {
    fn read(&mut self, path: &Path, defaults_only: bool) {
        let Some(groups) = read_key_file(path) else { return };
        for (group, entries) in &groups {
            let target = match group.as_str() {
                "Default Applications" => &mut self.defaults,
                "Added Associations" if !defaults_only => &mut self.additions,
                "Removed Associations" if !defaults_only => &mut self.removals,
                _ => continue,
            };
            for (mime, val) in entries {
                let list = target.entry(mime.clone()).or_default();
                for id in key_file_strings(val, true) {
                    if !list.contains(&id) { list.push(id); }
                }
            }
        }
    }
}

struct DesktopFileDir {
    tweaks: MimeTweaks,
    apps: BTreeMap<String, PathBuf>,
    mime_index: RefCell<Option<BTreeMap<String, Vec<String>>>>,
}

impl DesktopFileDir {
    fn new(base: &Path, desktops: &[String], data: bool) -> Self {
        let dir = if data { base.join("applications") } else { base.to_path_buf() };
        let mut tweaks = MimeTweaks::default();
        for d in desktops { tweaks.read(&dir.join(format!("{d}-{MIMEAPPS}")), false); }
        tweaks.read(&dir.join(MIMEAPPS), false);
        let mut apps = BTreeMap::new();
        if data {
            tweaks.read(&dir.join("defaults.list"), true);
            scan_desktop_files(&dir, "", 8, &mut apps);
        }
        Self { tweaks, apps, mime_index: RefCell::new(None) }
    }

    fn mime_apps(&self, mime: &str) -> Vec<String> {
        let mut idx = self.mime_index.borrow_mut();
        let idx = idx.get_or_insert_with(|| {
            let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (id, path) in &self.apps {
                let Some(groups) = read_key_file(path) else { continue };
                if let Some(types) = key_file_value(&groups, DESKTOP_GROUP, "MimeType") {
                    for m in key_file_strings(types, true) { map.entry(m).or_default().push(id.clone()); }
                }
            }
            map
        });
        idx.get(mime).cloned().unwrap_or_default()
    }
}

fn scan_desktop_files(dir: &Path, prefix: &str, depth: usize, apps: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 { scan_desktop_files(&path, &format!("{prefix}{name}-"), depth - 1, apps); }
        } else if name.ends_with(".desktop") {
            apps.entry(format!("{prefix}{name}")).or_insert(path);
        }
    }
}

#[derive(Clone, Debug)]
struct DesktopApp {
    id: String,
    path: PathBuf,
    name: Option<String>,
    localized_names: Vec<(String, String)>,
    icon: Option<String>,
    exec: Option<String>,
    working_directory: Option<String>,
    terminal: bool,
    no_fuse: bool,
    dbus_activatable: bool,
    no_display: bool,
    only_show_in: Vec<String>,
    not_show_in: Vec<String>,
}

impl DesktopApp {
    fn load(id: &str, path: &Path) -> Option<Self> {
        let groups = read_key_file(path)?;
        let val = |k| key_file_value(&groups, DESKTOP_GROUP, k);
        let str_val = |k| val(k).and_then(|r| key_file_strings(r, false).pop());
        if val("Type") != Some("Application") || key_bool(val("Hidden")) { return None; }
        if let Some(p) = str_val("TryExec") { find_program(&p)?; }
        let exec = str_val("Exec").filter(|e| !e.is_empty());
        if let Some(e) = &exec { find_program(&shell_parse_argv(e).ok()?[0])?; }
        let localized_names = groups.iter().filter(|(n, _)| n == DESKTOP_GROUP)
            .flat_map(|(_, e)| e.iter())
            .filter_map(|(k, r)| Some((k.strip_prefix("Name[")?.strip_suffix(']')?.to_owned(), key_file_strings(r, false).pop()?)))
            .collect();
        Some(Self {
            id: id.to_owned(), path: path.to_path_buf(), name: str_val("Name"), localized_names,
            icon: str_val("Icon"), exec, working_directory: str_val("Path").filter(|p| !p.is_empty()),
            terminal: key_bool(val("Terminal")), no_fuse: key_bool(val("X-GIO-NoFuse")),
            dbus_activatable: key_bool(val("DBusActivatable")), no_display: key_bool(val("NoDisplay")),
            only_show_in: val("OnlyShowIn").map_or_else(Vec::new, |r| key_file_strings(r, true)),
            not_show_in: val("NotShowIn").map_or_else(Vec::new, |r| key_file_strings(r, true)),
        })
    }

    fn should_show(&self, desktops: &[String]) -> bool {
        if self.no_display { return false; }
        let named = |list: &[String], d: &str| list.iter().any(|e| e.eq_ignore_ascii_case(d));
        for d in desktops {
            if named(&self.only_show_in, d) { return true; }
            if named(&self.not_show_in, d) { return false; }
        }
        self.only_show_in.is_empty()
    }

    fn binary(&self) -> Option<String> {
        let bin = self.exec.as_deref()?.trim_start_matches(' ').split(' ').next().unwrap_or_default();
        (!bin.is_empty()).then(|| bin.to_owned())
    }

    fn localized_name(&self, langs: &[String]) -> Option<String> {
        langs.iter()
            .find_map(|l| self.localized_names.iter().find(|(loc, _)| loc == l).map(|(_, n)| n.clone()))
            .or_else(|| self.name.clone())
    }

    fn supports_uris(&self) -> bool {
        self.exec.as_deref().is_some_and(|e| e.contains("%u") || e.contains("%U"))
    }
}

fn find_program(program: &str) -> Option<PathBuf> {
    let executable = |p: &Path| {
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) }
        #[cfg(not(unix))]
        { std::fs::metadata(p).is_ok_and(|m| m.is_file()) }
    };
    if program.contains('/') || (cfg!(windows) && program.contains('\\')) {
        let p = PathBuf::from(program);
        return executable(&p).then_some(p);
    }
    let search = std::env::var_os("PATH")?;
    std::env::split_paths(&search).map(|d| d.join(program)).find(|c| executable(c))
}

#[derive(Default)]
struct MimeDatabase {
    aliases: BTreeMap<String, String>,
    parents: BTreeMap<String, Vec<String>>,
    literal_globs: Vec<(u32, String, String, bool)>,
    globs: Vec<(u32, String, String, bool)>,
    magic: Vec<MagicSection>,
}

struct MagicSection { priority: u32, mime: String, matchlets: Vec<Matchlet> }
struct Matchlet { indent: usize, offset: usize, value: Vec<u8>, mask: Option<Vec<u8>>, range: usize }

impl MimeDatabase {
    fn load(dirs: &DesktopDirectories) -> Self {
        let mut db = Self::default();
        for base in &dirs.data {
            let mime = base.join("mime");
            for (file, is_alias) in [("aliases", true), ("subclasses", false)] {
                let Ok(text) = std::fs::read_to_string(mime.join(file)) else { continue };
                for (a, b) in text.lines().filter_map(|l| l.split_once(' ')) {
                    if is_alias { db.aliases.entry(a.to_owned()).or_insert_with(|| b.to_owned()); }
                    else {
                        let ps = db.parents.entry(a.to_owned()).or_default();
                        if !ps.iter().any(|p| p == b) { ps.push(b.to_owned()); }
                    }
                }
            }
            if let Ok(t) = std::fs::read_to_string(mime.join("globs2")) { db.read_globs(&t); }
            if let Ok(b) = std::fs::read(mime.join("magic")) { db.read_magic(&b); }
        }
        db.magic.sort_by(|l, r| r.priority.cmp(&l.priority));
        db
    }

    fn read_globs(&mut self, text: &str) {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.splitn(4, ':');
            let (Some(w), Some(mime), Some(glob)) = (f.next(), f.next(), f.next()) else { continue };
            let Ok(w) = w.parse::<u32>() else { continue };
            if glob == "__NOGLOBS__" {
                self.literal_globs.retain(|(_, m, _, _)| m != mime);
                self.globs.retain(|(_, m, _, _)| m != mime);
                continue;
            }
            let cs = f.next().is_some_and(|fl| fl.split(',').any(|x| x == "cs"));
            let entry = (w, mime.to_owned(), glob.to_owned(), cs);
            if glob.contains(['*', '?', '[']) { self.globs.push(entry); } else { self.literal_globs.push(entry); }
        }
    }

    fn read_magic(&mut self, bytes: &[u8]) {
        let Some(mut rest) = bytes.strip_prefix(b"MIME-Magic\0\n") else { return };
        while let Some(stripped) = rest.strip_prefix(b"[") {
            let Some(end) = stripped.iter().position(|&b| b == b'\n') else { return };
            let header = String::from_utf8_lossy(&stripped[..end]);
            rest = &stripped[end + 1..];
            let Some((prio, mime)) = header.trim_end_matches(']').split_once(':') else { return };
            let mut sec = MagicSection {
                priority: prio.parse().unwrap_or(0),
                mime: mime.split(':').next().unwrap_or(mime).to_owned(),
                matchlets: Vec::new(),
            };
            while !rest.is_empty() && rest[0] != b'[' {
                let Some((m, rem)) = parse_matchlet(rest) else { return };
                rest = rem;
                sec.matchlets.extend(m);
            }
            self.magic.push(sec);
        }
    }

    fn unalias<'a>(&'a self, mime: &'a str) -> &'a str {
        self.aliases.get(mime).map_or(mime, String::as_str)
    }

    fn is_subclass(&self, mime: &str, base: &str, depth: usize) -> bool {
        let (mime, base) = (self.unalias(mime), self.unalias(base));
        if mime == base
            || base.strip_suffix("/*").is_some_and(|m| mime.split_once('/').is_some_and(|(c, _)| c == m))
            || (base == TEXT_MIME && mime.starts_with("text/"))
            || (base == OCTET_MIME && !mime.starts_with("inode/"))
        {
            return true;
        }
        depth > 0 && self.parents.get(mime).is_some_and(|ps| ps.iter().any(|p| self.is_subclass(p, base, depth - 1)))
    }

    fn types_for_name(&self, name: &str) -> Vec<String> {
        let lower = name.to_lowercase();
        let hit = |g: &str, cs: bool, f: &dyn Fn(&str, &str) -> bool| {
            if cs { f(g, name) } else { f(&g.to_lowercase(), &lower) }
        };
        let mut found: Vec<(u32, String)> = self.literal_globs.iter()
            .filter(|(_, _, g, cs)| hit(g, *cs, &|a, b| a == b))
            .map(|(w, m, _, _)| (*w, m.clone())).collect();
        if found.is_empty() {
            let mut longest = 0;
            for (w, m, g, cs) in &self.globs {
                let Some(sfx) = g.strip_prefix('*').filter(|s| !s.contains(['*', '?', '['])) else { continue };
                if sfx.len() >= longest && hit(sfx, *cs, &|s, n| n.ends_with(s)) {
                    if sfx.len() > longest { found.clear(); longest = sfx.len(); }
                    found.push((*w, m.clone()));
                }
            }
        }
        if found.is_empty() {
            for (w, m, g, cs) in &self.globs {
                if hit(g, *cs, &|p, n| glob_match(p.as_bytes(), n.as_bytes())) { found.push((*w, m.clone())); }
            }
        }
        found.sort_by(|l, r| r.0.cmp(&l.0));
        let mut types = Vec::new();
        for (_, m) in found {
            let m = self.unalias(&m).to_owned();
            if !types.contains(&m) { types.push(m); }
        }
        types
    }

    fn sniff(&self, data: &[u8]) -> Option<(u32, &str)> {
        self.magic.iter().find(|s| magic_matches(&s.matchlets, 0, data)).map(|s| (s.priority, s.mime.as_str()))
    }

    fn guess(&self, name: &str, data: Option<&[u8]>) -> (String, bool) {
        let names = self.types_for_name(name);
        if names.len() == 1 { return (names[0].clone(), false); }
        let sniffed = data.map(|d| {
            let (prio, mime) = self.sniff(d).unwrap_or_else(|| {
                let is_text = d.iter().all(|&b| !b.is_ascii_control() || b.is_ascii_whitespace() || b == 0x0b || b == 0x08);
                (0, if is_text { TEXT_MIME } else { OCTET_MIME })
            });
            (prio, if mime == "application/x-desktop" { TEXT_MIME } else { mime }.to_owned())
        });
        if names.is_empty() {
            return match sniffed {
                Some((_, m)) => { let unc = m == OCTET_MIME; (m, unc) }
                None => (OCTET_MIME.to_owned(), true),
            };
        }
        if let Some((prio, mime)) = sniffed.as_ref().filter(|(_, m)| m != OCTET_MIME) {
            if *prio >= 80 { return (mime.clone(), false); }
            if let Some(n) = names.iter().find(|n| self.is_subclass(n, mime, self.parents.len())) {
                return (n.clone(), false);
            }
        }
        (names[0].clone(), true)
    }

    fn types_with_parents(&self, content_type: &str) -> Vec<String> {
        let mut types = vec![self.unalias(content_type).to_owned()];
        let mut i = 0;
        while i < types.len() {
            let cur = self.unalias(&types[i]).to_owned();
            for p in self.parents.get(&cur).into_iter().flatten() {
                let p = self.unalias(p).to_owned();
                if !types.contains(&p) { types.push(p); }
            }
            i += 1;
        }
        types
    }
}

fn parse_matchlet(bytes: &[u8]) -> Option<(Option<Matchlet>, &[u8])> {
    let num = |b: &[u8]| -> (usize, usize) {
        let n = b.iter().take_while(|c| c.is_ascii_digit()).count();
        (std::str::from_utf8(&b[..n]).ok().and_then(|t| t.parse().ok()).unwrap_or(0), n)
    };
    let (indent, u) = num(bytes);
    let b = bytes[u..].strip_prefix(b">")?;
    let (offset, u) = num(b);
    let b = b[u..].strip_prefix(b"=")?;
    let len = usize::from(u16::from_be_bytes([*b.first()?, *b.get(1)?]));
    let value = b.get(2..2 + len)?.to_vec();
    let (mut rest, mut mask, mut range, mut word) = (&b[2 + len..], None, 1, 1);
    loop {
        match rest.first()? {
            b'&' => { mask = Some(rest.get(1..1 + len)?.to_vec()); rest = &rest[1 + len..]; }
            b'~' => { let (s, u) = num(&rest[1..]); word = s; rest = &rest[1 + u..]; }
            b'+' => { let (s, u) = num(&rest[1..]); range = s.max(1); rest = &rest[1 + u..]; }
            b'\n' => break,
            _ => return None,
        }
    }
    let swap = |v: Vec<u8>| -> Vec<u8> {
        if cfg!(target_endian = "little") && word > 1 && v.len() % word == 0 {
            v.chunks(word).flat_map(|c| c.iter().rev().copied().collect::<Vec<_>>()).collect()
        } else { v }
    };
    Some((Some(Matchlet { indent, offset, value: swap(value), mask: mask.map(swap), range }), &rest[1..]))
}

fn magic_matches(ms: &[Matchlet], indent: usize, data: &[u8]) -> bool {
    let mut i = 0;
    while i < ms.len() {
        let end = ms[i + 1..].iter().position(|n| n.indent <= indent).map_or(ms.len(), |p| i + 1 + p);
        if ms[i].indent == indent && matchlet_matches(&ms[i], data) {
            let children = &ms[i + 1..end];
            if children.is_empty() || magic_matches(children, indent + 1, data) { return true; }
        }
        i = end;
    }
    false
}

fn matchlet_matches(m: &Matchlet, data: &[u8]) -> bool {
    (m.offset..m.offset + m.range).any(|start| {
        let Some(win) = data.get(start..start + m.value.len()) else { return false };
        win.iter().enumerate().all(|(i, &b)| {
            let mask = m.mask.as_ref().map_or(0xff, |mk| mk[i]);
            b & mask == m.value[i] & mask
        })
    })
}

fn glob_match(pat: &[u8], name: &[u8]) -> bool {
    match pat.first() {
        None => name.is_empty(),
        Some(b'*') => (0..=name.len()).any(|s| glob_match(&pat[1..], &name[s..])),
        Some(b'?') => !name.is_empty() && glob_match(&pat[1..], &name[1..]),
        Some(b'[') => {
            let Some(close) = pat.iter().skip(2).position(|&b| b == b']') else {
                return name.first() == Some(&b'[') && glob_match(&pat[1..], &name[1..]);
            };
            let (neg, cls) = match pat[1..close + 2].split_first() {
                Some((b'!', rest)) => (true, rest),
                _ => (false, &pat[1..close + 2]),
            };
            let Some(&b) = name.first() else { return false };
            let (mut hit, mut i) = (false, 0);
            while i < cls.len() {
                if i + 2 < cls.len() && cls[i + 1] == b'-' { hit |= (cls[i]..=cls[i + 2]).contains(&b); i += 3; }
                else { hit |= cls[i] == b; i += 1; }
            }
            hit != neg && glob_match(&pat[close + 3..], &name[1..])
        }
        Some(&lit) => name.first() == Some(&lit) && glob_match(&pat[1..], &name[1..]),
    }
}

pub fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") { return None; }
    let rest = rest.strip_prefix("//")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") { return None; }
    let bytes = path.split(['?', '#']).next().unwrap_or(path).as_bytes();
    let (mut decoded, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let b = u8::from_str_radix(std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?, 16).ok()?;
            if b == 0 || b == b'/' { return None; }
            decoded.push(b);
            i += 3;
        } else { decoded.push(bytes[i]); i += 1; }
    }
    #[cfg(unix)]
    { use std::os::unix::ffi::OsStringExt; Some(PathBuf::from(std::ffi::OsString::from_vec(decoded))) }
    #[cfg(not(unix))]
    {
        let text = String::from_utf8(decoded).ok()?;
        let trimmed = if text.as_bytes().get(2) == Some(&b':') && text.starts_with('/') { &text[1..] } else { text.as_str() };
        Some(PathBuf::from(trimmed))
    }
}

pub fn query_file_content_type(directories: &DesktopDirectories, path: &Path) -> std::io::Result<String> {
    std::fs::metadata(path)?;
    local_content_type(&MimeDatabase::load(directories), path)
        .ok_or_else(|| std::io::ErrorKind::InvalidInput.into())
}

fn local_content_type(db: &MimeDatabase, path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let k = meta.file_type();
    #[cfg(unix)]
    let fixed = {
        use std::os::unix::fs::FileTypeExt;
        if k.is_dir() { Some("inode/directory") }
        else if k.is_char_device() { Some("inode/chardevice") }
        else if k.is_block_device() { Some("inode/blockdevice") }
        else if k.is_fifo() { Some("inode/fifo") }
        else if k.is_socket() { Some("inode/socket") }
        else if meta.len() == 0 { Some("application/x-zerosize") }
        else { None }
    };
    #[cfg(not(unix))]
    let fixed = if k.is_dir() { Some("inode/directory") }
        else if meta.len() == 0 { Some("application/x-zerosize") }
        else { None };
    if let Some(f) = fixed { return Some(f.to_owned()); }
    let name = path.file_name()?.to_string_lossy().into_owned();
    let (guess, uncertain) = db.guess(&name, None);
    if !uncertain { return Some(guess); }
    let mut data = Vec::new();
    let ok = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut data)).is_ok();
    Some(if ok { db.guess(&name, Some(&data)).0 } else { guess })
}

struct AppLookup { dirs: Vec<DesktopFileDir>, mime: MimeDatabase }

impl AppLookup {
    fn new(d: &DesktopDirectories) -> Self {
        let mut dirs: Vec<_> = d.config.iter().map(|b| DesktopFileDir::new(b, &d.desktops, false)).collect();
        dirs.extend(d.data.iter().map(|b| DesktopFileDir::new(b, &d.desktops, true)));
        Self { dirs, mime: MimeDatabase::load(d) }
    }

    fn masked(&self, dir: usize, id: &str) -> bool { self.dirs[..dir].iter().any(|d| d.apps.contains_key(id)) }
    fn get_app(&self, id: &str) -> Option<DesktopApp> {
        DesktopApp::load(id, self.dirs.iter().find_map(|d| d.apps.get(id))?)
    }

    fn default_for_type(&self, content_type: &str, must_uris: bool) -> Option<DesktopApp> {
        let mut blocklist = Vec::new();
        for mime in self.mime.types_with_parents(content_type) {
            let mut results = Vec::new();
            for dir in &self.dirs {
                for id in dir.tweaks.defaults.get(&mime).into_iter().flatten() {
                    if !results.contains(id) { results.push(id.clone()); }
                }
            }
            self.mime_lookup(&mime, &mut results, &mut blocklist);
            if let Some(app) = results.iter().filter_map(|id| self.get_app(id))
                .find(|a| !must_uris || a.supports_uris())
            {
                return Some(app);
            }
        }
        None
    }

    fn mime_lookup(&self, mime: &str, hits: &mut Vec<String>, blocklist: &mut Vec<String>) {
        for (i, dir) in self.dirs.iter().enumerate() {
            let ok = |id: &String, h: &[String], bl: &[String]| !self.masked(i, id) && !bl.contains(id) && !h.contains(id);
            for id in dir.tweaks.additions.get(mime).into_iter().flatten() {
                if ok(id, hits, blocklist) { hits.push(id.clone()); }
            }
            for id in dir.tweaks.removals.get(mime).into_iter().flatten() {
                if ok(id, hits, blocklist) { blocklist.push(id.clone()); }
            }
            for id in dir.mime_apps(mime) {
                if ok(&id, hits, blocklist) { hits.push(id); }
            }
        }
    }

    fn desktop_ids_for_type(&self, content_type: &str, fallback: bool) -> Vec<String> {
        let mut types = vec![content_type.to_owned()];
        if fallback {
            for m in self.mime.types_with_parents(content_type) {
                if !types.contains(&m) { types.push(m); }
            }
        }
        let (mut hits, mut bl) = (Vec::new(), Vec::new());
        for m in &types { self.mime_lookup(m, &mut hits, &mut bl); }
        hits
    }

    fn default_for_uri(&self, uri: &str) -> Option<DesktopApp> {
        let scheme = uri.split_once(':')?.0;
        let scheme_mime = format!("x-scheme-handler/{}", scheme.to_ascii_lowercase());
        if let Some(app) = self.default_for_type(&scheme_mime, false) { return Some(app); }
        let ct = local_content_type(&self.mime, &file_uri_path(uri)?)?;
        self.default_for_type(&ct, false)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopApplication {
    pub id: String,
    pub name: String,
    pub executable: Option<String>,
    pub icon: Option<String>,
    pub should_show: bool,
    pub opens_files: bool,
}

pub struct DesktopAppRegistry {
    lookup: AppLookup,
    desktops: Vec<String>,
    languages: Vec<String>,
    user_config: Option<PathBuf>,
}

impl DesktopAppRegistry {
    pub fn new(directories: &DesktopDirectories) -> Self {
        let languages = crate::localization::MessageLanguages::from_environment()
            .map(|l| l.names().to_vec()).unwrap_or_default();
        Self {
            lookup: AppLookup::new(directories), desktops: directories.desktops.clone(),
            languages, user_config: directories.config.first().cloned(),
        }
    }

    fn application(&self, app: DesktopApp) -> Option<DesktopApplication> {
        Some(DesktopApplication {
            should_show: app.should_show(&self.desktops),
            opens_files: app.exec.as_deref().is_some_and(|e| ["%f", "%F", "%u", "%U"].iter().any(|c| e.contains(c))),
            executable: app.binary(),
            name: app.localized_name(&self.languages).filter(|n| !n.is_empty())?,
            icon: app.icon, id: app.id,
        })
    }

    pub fn applications(&self) -> Vec<DesktopApplication> {
        let (mut seen, mut out) = (BTreeSet::new(), Vec::new());
        for dir in &self.lookup.dirs {
            for (id, path) in &dir.apps {
                if seen.insert(id.clone()) {
                    if let Some(app) = DesktopApp::load(id, path).and_then(|a| self.application(a)) {
                        out.push(app);
                    }
                }
            }
        }
        out
    }

    pub fn launch_application(&self, id: &str, environment: &UriLaunchEnvironment) -> Result<(), ToolkitError> {
        let app = self.lookup.get_app(id).ok_or_else(|| bad_entry(id))?;
        launch_app_optional(&app, None, environment)
    }

    pub fn default_for_type(&self, content_type: &str) -> Option<String> {
        self.lookup.default_for_type(content_type, false).map(|a| a.id)
    }

    pub fn recommended_for_type(&self, content_type: &str) -> Vec<String> {
        self.loadable(self.lookup.desktop_ids_for_type(content_type, false))
    }

    pub fn fallback_for_type(&self, content_type: &str) -> Vec<String> {
        let rec = self.lookup.desktop_ids_for_type(content_type, false);
        self.loadable(self.lookup.desktop_ids_for_type(content_type, true).into_iter().filter(|id| !rec.contains(id)).collect())
    }

    fn loadable(&self, ids: Vec<String>) -> Vec<String> {
        ids.into_iter().filter(|id| self.lookup.get_app(id).is_some()).collect()
    }

    pub(crate) fn set_as_last_used_for_type(&self, id: &str, content_type: &str) -> std::io::Result<()> {
        let Some(dir) = &self.user_config else { return Err(std::io::ErrorKind::NotFound.into()); };
        if self.lookup.get_app(id).is_none() || content_type.is_empty() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let path = dir.join(MIMEAPPS);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut added = vec![id.to_owned()];
        added.extend(key_line_list(&lines, "Added Associations", content_type).into_iter().filter(|x| x != id));
        set_key_line(&mut lines, "Added Associations", content_type, Some(&added));
        let rem: Vec<String> = key_line_list(&lines, "Removed Associations", content_type).into_iter().filter(|x| x != id).collect();
        set_key_line(&mut lines, "Removed Associations", content_type, (!rem.is_empty()).then_some(rem.as_slice()));
        let mut out = lines.join("\n");
        out.push('\n');
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".{MIMEAPPS}.{}", std::process::id()));
        std::fs::write(&tmp, out)?;
        std::fs::rename(&tmp, &path)
    }
}

fn key_group_range(lines: &[String], group: &str) -> Option<std::ops::Range<usize>> {
    let hdr = format!("[{group}]");
    let start = lines.iter().position(|l| l.trim() == hdr)? + 1;
    let end = lines[start..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |o| start + o);
    Some(start..end)
}

fn key_line_index(lines: &[String], group: &str, key: &str) -> Option<usize> {
    key_group_range(lines, group)?.find(|&i| lines[i].split_once('=').is_some_and(|(k, _)| k.trim() == key))
}

fn key_line_list(lines: &[String], group: &str, key: &str) -> Vec<String> {
    key_line_index(lines, group, key)
        .and_then(|i| lines[i].split_once('=').map(|(_, v)| v.trim_start()))
        .map_or_else(Vec::new, |v| key_file_strings(v, true))
}

fn set_key_line(lines: &mut Vec<String>, group: &str, key: &str, list: Option<&[String]>) {
    let existing = key_line_index(lines, group, key);
    let Some(list) = list else {
        if let Some(i) = existing { lines.remove(i); }
        return;
    };
    let mut line = format!("{key}=");
    for id in list { line.push_str(id); line.push(';'); }
    if let Some(i) = existing {
        lines[i] = line;
    } else if let Some(r) = key_group_range(lines, group) {
        let end = (r.start..r.end).rev().find(|&i| !lines[i].trim().is_empty()).map_or(r.start, |i| i + 1);
        lines.insert(end, line);
    } else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) { lines.push(String::new()); }
        lines.push(format!("[{group}]"));
        lines.push(line);
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UriLaunchEnvironment {
    pub display: Option<String>,
    pub parent: Option<UriParent>,
}

fn expand_exec(app: &DesktopApp, exec: &str, uri: Option<&str>) -> Result<Vec<String>, ToolkitError> {
    let used = Cell::new(false);
    let single = |m: char| -> Option<String> {
        let u = uri?;
        match m {
            'u' | 'U' => Some(shell_quote(u)),
            _ => file_uri_path(u).map(|p| shell_quote(&p.to_string_lossy())),
        }
    };
    let expand = |m: char, out: &mut String| {
        let force = !app.no_fuse && matches!(m, 'u' | 'U');
        let exp = match m {
            'u' | 'U' | 'f' | 'F' if used.get() => None,
            'u' | 'U' | 'f' | 'F' => {
                used.set(true);
                if force && uri.is_some_and(|u| !u.contains('#')) { single('f').or_else(|| single(m)) }
                else { single(m) }
            }
            'i' => app.icon.as_deref().map(|ic| format!("--icon {}", shell_quote(ic))),
            'c' => app.name.as_deref().map(shell_quote),
            'k' => Some(shell_quote(&app.path.to_string_lossy())),
            '%' => Some("%".to_owned()),
            _ => None,
        };
        out.push_str(exp.as_deref().unwrap_or(""));
    };
    let (mut line, mut chars) = (String::new(), exec.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, chars.peek().copied()) {
            ('%', Some(m)) => { chars.next(); expand(m, &mut line); }
            _ => line.push(c),
        }
    }
    if !used.get() { line.push(' '); expand('f', &mut line); }
    shell_parse_argv(&line).map_err(|_| bad_entry(&app.path))
}

fn launch_app_optional(app: &DesktopApp, uri: Option<&str>, env: &UriLaunchEnvironment) -> Result<(), ToolkitError> {
    if app.dbus_activatable {
        if let Some(name) = app.id.strip_suffix(".desktop") {
            return activate_over_bus(name, uri);
        }
    }
    let exec = app.exec.as_deref().ok_or_else(|| bad_entry(&app.path))?;
    let mut argv = expand_exec(app, exec, uri)?;
    if app.terminal {
        let (term, flag) = TERMINALS.iter()
            .find_map(|(n, f)| find_program(n).map(|p| (p, f)))
            .ok_or_else(|| bad_entry(&app.path))?;
        let mut prefix = vec![term.to_string_lossy().into_owned()];
        prefix.extend(flag.map(str::to_owned));
        prefix.append(&mut argv);
        argv = prefix;
    }
    let exe = argv.first().filter(|v| !v.is_empty()).ok_or_else(|| bad_entry(&app.path))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(&argv[1..]).env("GIO_LAUNCHED_DESKTOP_FILE", &app.path);
    if let Some(d) = &env.display { cmd.env("DISPLAY", d); }
    if let Some(p) = env.parent.as_ref().filter(|p| !p.as_str().is_empty()) {
        cmd.env("PARENT_WINDOW_ID", p.as_str());
    }
    if let Some(dir) = &app.working_directory { cmd.current_dir(dir); }
    spawn_and_reap(cmd)
}

pub fn launch_command_line(command: &str, environment: &UriLaunchEnvironment) -> Result<(), ToolkitError> {
    let invalid = || err(ErrorKind::InvalidArgument, "uri launch: invalid command");
    if command.len() > 8192 || command.contains('\0') { return Err(invalid()); }
    let argv = shell_parse_argv(command).map_err(|_| invalid())?;
    let program = argv.first().filter(|p| !p.is_empty()).ok_or_else(invalid)?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(&argv[1..]);
    if let Some(d) = &environment.display { cmd.env("DISPLAY", d); }
    spawn_and_reap(cmd)
}

fn spawn_and_reap(mut cmd: std::process::Command) -> Result<(), ToolkitError> {
    let mut child = cmd.spawn().map_err(|e| err_msg(ErrorKind::Io, format!("uri launch: io: {e:?}")))?;
    crate::concurrency::submit_io(move || { let _ = child.wait(); })
        .map_err(|e| err_msg(ErrorKind::Io, format!("uri launch: io: {e}")))
}

fn activate_over_bus(name: &str, uri: Option<&str>) -> Result<(), ToolkitError> {
    let mut bus = DesktopBusConnection::connect_session()?;
    let mut body = Vec::new();
    if let Some(u) = uri {
        body.push(BusValue::Array { element_signature: "s".into(), values: vec![BusValue::String(u.into())] });
    }
    body.push(BusValue::Array { element_signature: "{sv}".into(), values: Vec::new() });
    let mut call = BusMessage::new(BusMessageKind::MethodCall, body);
    call.destination = Some(name.to_owned());
    call.path = Some(format!("/{}", name.replace('.', "/").replace('-', "_")));
    call.interface = Some("org.freedesktop.Application".to_owned());
    call.member = Some(if uri.is_some() { "Open" } else { "Activate" }.to_owned());
    bus.send(call)?;
    Ok(())
}

pub fn launch_default_for_uri(
    uri: &str,
    directories: &DesktopDirectories,
    environment: &UriLaunchEnvironment,
) -> Result<bool, ToolkitError> {
    match AppLookup::new(directories).default_for_uri(uri) {
        Some(app) => launch_app_optional(&app, Some(uri), environment).map(|()| true),
        None => Ok(false),
    }
}

#[cfg(not(target_os = "windows"))]
fn should_use_portal() -> bool {
    std::env::var("GIO_USE_PORTALS").is_ok_and(|v| v.starts_with('1'))
        || Path::new("/.flatpak-info").exists()
        || std::env::var_os("SNAP").is_some()
}

fn valid_scheme(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
}

fn validate_uri(uri: &str) -> Result<(), ToolkitError> {
    if uri.split_once(':').is_some_and(|(s, _)| valid_scheme(s)) && !uri.contains('\0') {
        Ok(())
    } else {
        Err(err(ErrorKind::InvalidText, "uri launch: invalid uri"))
    }
}

#[cfg(target_os = "windows")]
fn launch_default(uri: &str, env: UriLaunchEnvironment) -> Result<UriLaunchFuture, ToolkitError> {
    validate_uri(uri)?;
    let owner_hwnd = env.parent.as_ref().map_or(0, UriParent::win32_hwnd);
    crate::win32::shell::open_uri_native(uri, owner_hwnd)?;
    Ok(UriLaunchFuture::ready(Ok(UriLaunchResponse::Success)))
}

#[cfg(not(target_os = "windows"))]
fn launch_default(uri: &str, env: UriLaunchEnvironment) -> Result<UriLaunchFuture, ToolkitError> {
    let local = validate_uri(uri)
        .and_then(|()| launch_default_for_uri(uri, &DesktopDirectories::from_environment(), &env));
    match local {
        Ok(true) => return Ok(UriLaunchFuture::ready(Ok(UriLaunchResponse::Success))),
        Ok(false) if !should_use_portal() => return Err(err(ErrorKind::NotFound, "uri launch: no default handler")),
        Err(e) if !should_use_portal() => return Err(e),
        _ => {}
    }
    let mut req = UriLaunchRequest::forwarded(uri)?.with_response_wait(false);
    if let Some(p) = env.parent { req = req.with_parent(p); }
    req.launch()
}

pub(crate) fn show_uri_on_window(
    parent: Option<&crate::window::Window>,
    uri: &str,
    timestamp: u32,
) -> Result<UriLaunchFuture, ToolkitError> {
    let mut env = UriLaunchEnvironment::default();
    if let Some(parent) = parent {
        let w = parent.widget();
        if w.is_destroyed() { return Err(err(ErrorKind::Stale, "uri launch: stale parent")); }
        env.parent = Some(match w.get_window() {
            Some(native) => {
                let display = w.get_display().map_err(|_| err(ErrorKind::Stale, "uri launch: stale parent"))?;
                let ctx = crate::gdk_desktop::GdkAppLaunchContext::for_display(&display)
                    .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("uri launch: display: {e:?}")))?;
                ctx.set_timestamp(timestamp);
                env.display = Some(ctx.launch_display_name());
                #[cfg(target_os = "windows")]
                { UriParent::win32(&native)? }
                #[cfg(not(target_os = "windows"))]
                { UriParent::x11(&native)? }
            }
            None => {
                #[cfg(target_os = "windows")]
                { UriParent::unrealized_win32() }
                #[cfg(not(target_os = "windows"))]
                { UriParent::unrealized_x11() }
            }
        });
    }
    let exported = env.parent.is_some();
    match launch_default(uri, env) {
        Err(e) if exported => Ok(UriLaunchFuture::ready(Err(e))),
        launched => launched,
    }
}

fn shell_quote(text: &str) -> String { format!("'{}'", text.replace('\'', "'\\''")) }

fn shell_parse_argv(command: &str) -> Result<Vec<String>, ()> {
    let (mut words, mut cur, mut chars) = (Vec::new(), None::<String>, command.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => words.extend(cur.take()),
            '#' if cur.is_none() => { for ch in chars.by_ref() { if ch == '\n' { break; } } }
            '\'' => {
                let w = cur.get_or_insert_with(String::new);
                loop { match chars.next() { Some('\'') => break, Some(q) => w.push(q), None => return Err(()) } }
            }
            '"' => {
                let w = cur.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => w.push(e),
                            Some('\n') => {}
                            Some(o) => { w.push('\\'); w.push(o); }
                            None => return Err(()),
                        },
                        Some(q) => w.push(q),
                        None => return Err(()),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(e) => cur.get_or_insert_with(String::new).push(e),
                None => return Err(()),
            },
            o => cur.get_or_insert_with(String::new).push(o),
        }
    }
    words.extend(cur);
    if words.is_empty() { Err(()) } else { Ok(words) }
}
