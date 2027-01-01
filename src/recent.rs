//! Module: hex_toolkit.recent
//! Purpose: Recent-resource metadata, manager with XBEL storage, and chooser widget/menu/dialog.

use crate::box_layout::BoxOrientation;
mod timeline;
use crate::cell_renderer::{CellRendererText, CellValue};
use crate::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnObject, ColumnType, ColumnValue};
use crate::combo_box::ComboBoxText;
use crate::context::{MainContext, MainLoop, MainSourceId, TaskId, WeakMainLoop};
use crate::dialog::{DialogWindow, ResponseId};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::file_filter::{FilterMimeDatabase, RecentFilter, RecentFilterFlags, RecentFilterInfo};
use crate::frame::FrameShadowType;
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{GdkEvent, GDK_BUTTON1_MASK};
use crate::gdk_program::GdkProgram;
use crate::gdk_window::GdkGravity;
use crate::icon_set::IconSize;
use crate::icon_theme::{IconLookupFlags, IconTheme};
use crate::image::{Image, ImageGicon, ImageIconProvider, ImagePixels};
use crate::list_selection::ListSelectionMode;
use crate::localization::{FilenameCharsets, RuntimeCharset};
use crate::menu::{CheckMenuItem, Menu, MenuEnvironment, MenuItem, SeparatorMenuItem};
use crate::scrolled_window::ScrolledWindow;
use crate::settings::{SettingValue, Settings};
use crate::signal::{HandlerId, NotifySignal, PropertyNotify, Signal};
use crate::text_layout::TextEllipsizeMode;
use crate::tree_path::TreePath;
use crate::tree_view::{TreeSelectionChange, TreeView};
use crate::tree_view_column::TreeViewColumn;
use crate::widget::{WidgetChange, WidgetError, WidgetEventKind, WidgetState, WidgetTooltipQuery};
use crate::widget_box::WidgetBox;
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrd};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_MIME: &str = "application/octet-stream";
const BOOKMARK_NS: &str = "http://www.freedesktop.org/standards/desktop-bookmarks";
const MIME_NS: &str = "http://www.freedesktop.org/standards/shared-mime-info";
const META_OWNER: &str = "http://freedesktop.org";
const MAX_FILE_BYTES: usize = crate::xml::MAX_XML_BYTES;

fn err_m(k: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Model, k, msg) }
fn err_w(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("recent control: widget: {:?}", e.to_string()))
}
fn err_wd(e: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("recent control: widget: {:?}", format!("{e:?}")))
}
fn err_st(e: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("recent control: storage: {e:?}"))
}
fn err_bm(reason: &'static str) -> ToolkitError {
    err_st(ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("recent storage: invalid bookmark: {reason:?}")))
}
fn err_nf(uri: &str) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::NotFound, format!("recent control: not found: {uri:?}"))
}
fn err_inv() -> ToolkitError { err_m(ErrorKind::InvalidArgument, "recent control: invalid value") }
fn err_stale() -> ToolkitError { err_m(ErrorKind::Stale, "recent control: stale operation") }
fn err_dup() -> ToolkitError { err_m(ErrorKind::AlreadyAttached, "recent control: duplicate") }
fn err_io(e: std::io::Error) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("recent storage: io (kind={:?}, message={:?})", e.kind(), e.to_string()))
}
fn check_text(t: &str) -> Result<(), ToolkitError> {
    if t.contains('\0') { Err(err_m(ErrorKind::Io, "recent: interior nul")) } else { Ok(()) }
}
fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentData {
    pub display_name: Option<String>, pub description: Option<String>, pub mime_type: String,
    pub app_name: String, pub app_exec: String, pub groups: Vec<String>, pub is_private: bool,
}

#[derive(Clone)]
pub struct RecentApplicationDefaults { program: GdkProgram, application_name: Option<String> }
impl RecentApplicationDefaults {
    pub fn new(program: &GdkProgram, application_name: Option<&str>) -> Result<Self, ToolkitError> {
        if let Some(n) = application_name { check_text(n)?; }
        Ok(Self { program: program.clone(), application_name: application_name.map(str::to_owned) })
    }
    fn resolve(&self, src: &RecentData) -> Result<RecentData, ToolkitError> {
        let mut d = src.clone();
        if d.app_name.is_empty() {
            d.app_name = self.application_name.as_deref()
                .or(self.program.get_application_name().as_deref())
                .filter(|n| !n.is_empty())
                .ok_or_else(|| err_m(ErrorKind::Io, "recent: application identity required"))?.to_owned();
        }
        if d.app_exec.is_empty() {
            let p = self.program.snapshot().program_name.filter(|n| !n.is_empty())
                .ok_or_else(|| err_m(ErrorKind::Io, "recent: application identity required"))?;
            d.app_exec = format!("{p} %u");
        }
        validate_data(&d)?;
        Ok(d)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentApplication { pub name: String, pub command: String, pub count: u32, pub stamp: i64 }
impl RecentApplication {
    fn from_template(name: &str, tmpl: &str, uri: &str, count: u32, stamp: i64) -> Result<Self, ToolkitError> {
        check_text(name)?; check_text(tmpl)?; check_text(uri)?;
        if name.is_empty() { return Err(err_m(ErrorKind::InvalidText, "recent: empty application")); }
        let (mut cmd, mut chars) = (String::new(), tmpl.chars());
        while let Some(c) = chars.next() {
            if c != '%' { cmd.push(c); continue; }
            match chars.next() {
                Some('u' | 'U') => cmd.push_str(uri),
                Some('f' | 'F') => {
                    let b = decode_file_uri(uri)?;
                    cmd.push_str(std::str::from_utf8(&b).map_err(|_| err_m(ErrorKind::InvalidText, "recent: non utf8 filename"))?);
                }
                Some(v) => cmd.push(v),
                None => break,
            }
        }
        Ok(Self { name: name.to_owned(), command: cmd, count, stamp })
    }
}

fn expand_reg(name: &str, tmpl: &str, uri: &str, count: u32, stamp: i64) -> Result<(RecentApplication, bool), ToolkitError> {
    match RecentApplication::from_template(name, tmpl, uri, count, stamp) {
        Ok(v) => Ok((v, true)),
        Err(ref e) if e.has_tag("recent: invalid file uri") || e.has_tag("recent: non utf8 filename") =>
            Ok((RecentApplication { name: name.to_owned(), command: tmpl.to_owned(), count, stamp }, false)),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentMetadata {
    pub uri: String, pub display_name: Option<String>, pub description: Option<String>,
    pub mime_type: Option<String>, pub added: i64, pub modified: i64, pub visited: i64,
    pub applications: Vec<RecentApplication>, pub groups: Vec<String>, pub is_private: bool,
}

#[derive(Clone, Debug)]
pub struct RecentInfo {
    metadata: Arc<RecentMetadata>,
    templates: Arc<BTreeMap<String, String>>,
    unavailable: Arc<BTreeSet<String>>,
    runtime: RuntimeCharset,
    display_cache: Arc<Mutex<Option<String>>>,
}

impl RecentInfo {
    pub fn new(m: &RecentMetadata) -> Result<Self, ToolkitError> {
        validate_metadata(m)?;
        Ok(Self {
            metadata: Arc::new(m.clone()), templates: Arc::new(BTreeMap::new()),
            unavailable: Arc::new(BTreeSet::new()), runtime: RuntimeCharset::default(),
            display_cache: Arc::new(Mutex::new(None)),
        })
    }
    fn from_data(uri: &str, d: &RecentData, now: i64) -> Result<Self, ToolkitError> {
        check_text(uri)?; validate_data(d)?;
        let (app, avail) = expand_reg(&d.app_name, &d.app_exec, uri, 1, now)?;
        let mut groups = Vec::new();
        for g in &d.groups { if !g.is_empty() && !groups.contains(g) { groups.push(g.clone()); } }
        let mut info = Self::new(&RecentMetadata {
            uri: uri.to_owned(), display_name: d.display_name.clone(), description: d.description.clone(),
            mime_type: Some(d.mime_type.clone()), added: now, modified: now, visited: now,
            applications: vec![app], groups, is_private: d.is_private,
        })?;
        Arc::make_mut(&mut info.templates).insert(d.app_name.clone(), d.app_exec.clone());
        if !avail { Arc::make_mut(&mut info.unavailable).insert(d.app_name.clone()); }
        Ok(info)
    }
    pub fn registered(&self, d: &RecentData, now: i64) -> Result<Self, ToolkitError> {
        validate_data(d)?;
        let mut next = (*self.metadata).clone();
        let old = next.applications.iter().position(|a| a.name == d.app_name);
        let cnt = old.map_or(1, |i| next.applications[i].count.wrapping_add(1));
        let (app, avail) = expand_reg(&d.app_name, &d.app_exec, &next.uri, cnt, now)?;
        if let Some(i) = old { next.applications[i] = app; } else { next.applications.insert(0, app); }
        if let Some(n) = &d.display_name { next.display_name = Some(n.clone()); }
        if let Some(s) = &d.description { next.description = Some(s.clone()); }
        next.mime_type = Some(d.mime_type.clone()); next.modified = now; next.is_private = d.is_private;
        for g in &d.groups { if !g.is_empty() && !next.groups.contains(g) { next.groups.push(g.clone()); } }
        let mut info = Self::new(&next)?;
        info.templates = self.templates.clone(); info.unavailable = self.unavailable.clone(); info.runtime = self.runtime.clone();
        if avail { Arc::make_mut(&mut info.unavailable).remove(&d.app_name); } else { Arc::make_mut(&mut info.unavailable).insert(d.app_name.clone()); }
        Arc::make_mut(&mut info.templates).insert(d.app_name.clone(), d.app_exec.clone());
        Ok(info)
    }
    fn with_uri(&self, uri: &str, modified: i64) -> Result<Self, ToolkitError> {
        let mut m = (*self.metadata).clone();
        m.uri = uri.to_owned(); m.modified = modified;
        let mut unavail = (*self.unavailable).clone();
        for a in &mut m.applications {
            if let Some(t) = self.templates.get(&a.name) {
                let (v, ok) = expand_reg(&a.name, t, uri, a.count, a.stamp)?;
                if ok { unavail.remove(&a.name); } else { unavail.insert(a.name.clone()); }
                *a = v;
            }
        }
        let mut info = Self::new(&m)?;
        info.templates = self.templates.clone(); info.unavailable = Arc::new(unavail); info.runtime = self.runtime.clone();
        Ok(info)
    }
    fn bind_runtime(&mut self, rt: &RuntimeCharset) {
        if !self.runtime.shares_authority(rt) { self.runtime = rt.clone(); self.display_cache = Arc::new(Mutex::new(None)); }
    }
    pub fn metadata(&self) -> &RecentMetadata { &self.metadata }
    pub fn get_uri(&self) -> &str { &self.metadata.uri }
    pub fn get_description(&self) -> Option<&str> { self.metadata.description.as_deref() }
    pub fn get_visited(&self) -> i64 { self.metadata.visited }
    pub fn has_group(&self, g: &str) -> bool { self.metadata.groups.iter().any(|c| c == g) }
    pub fn is_local(&self) -> bool { self.get_uri().get(..6).is_some_and(|p| p.eq_ignore_ascii_case("file:/")) }
    pub fn matches(&self, other: &Self) -> bool { self.get_uri() == other.get_uri() }
    fn mime(&self) -> &str { self.metadata.mime_type.as_deref().unwrap_or(DEFAULT_MIME) }
    fn applications(&self) -> Vec<String> {
        self.metadata.applications.iter().filter(|a| !self.unavailable.contains(&a.name)).map(|a| a.name.clone()).collect()
    }
    fn age(&self) -> i32 {
        let now = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs().min(i64::MAX as u64) as i64,
            Err(e) => -(e.duration().as_secs().min(i64::MAX as u64) as i64),
        };
        ((i128::from(now) - i128::from(self.metadata.modified)) / 86_400).clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32
    }
    pub fn get_display_name(&self) -> String {
        if let Some(n) = &self.metadata.display_name { return n.clone(); }
        if let Some(n) = self.display_cache.lock().unwrap_or_else(PoisonError::into_inner).as_ref() { return n.clone(); }
        let cs = self.runtime.filename_charsets().unwrap_or_else(|_| FilenameCharsets::utf8());
        let name = self.short_name(&cs).unwrap_or_else(|_| std::str::from_utf8(file_basename(self.get_uri().as_bytes())).unwrap_or(".").to_owned());
        self.display_cache.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(name).clone()
    }
    fn short_name(&self, cs: &FilenameCharsets) -> Result<String, ToolkitError> {
        let fe = |e| ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidText, format!("recent: filename encoding: {e:?}"));
        if let Ok(b) = decode_file_uri(self.get_uri()) { return cs.display_name(file_basename(&b)).map_err(fe); }
        let uri = self.get_uri();
        let p = uri.bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')).count();
        let has = uri.as_bytes().get(p) == Some(&b':') && !(cfg!(windows) && p == 1 && uri.as_bytes()[0].is_ascii_alphabetic());
        let (scheme, rest) = if has { (uri[..p].to_ascii_lowercase(), &uri[p + 1..]) } else { ("file".into(), uri) };
        Ok(format!("{scheme}: {}", cs.display_name(file_basename(rest.as_bytes())).map_err(fe)?))
    }
    fn uri_display(&self) -> Option<String> {
        if !self.is_local() { return Some(self.get_uri().to_owned()); }
        let cs = self.runtime.filename_charsets().ok()?;
        cs.to_utf8(&decode_file_uri(self.get_uri()).ok()?).ok()
    }
    pub fn get_gicon(&self, db: &FilterMimeDatabase) -> Option<ImageGicon> {
        Some(ImageGicon::Themed(db.icon_names(self.metadata.mime_type.as_deref()?).into_iter().map(Arc::<str>::from).collect::<Vec<_>>().into()))
    }
    pub fn get_icon(&self, size: i32, db: &FilterMimeDatabase, theme: &IconTheme) -> Result<Arc<ImagePixels>, ToolkitError> {
        if size <= 0 { return Err(err_m(ErrorKind::InvalidGeometry, "recent icon: invalid size")); }
        let flags = IconLookupFlags { allow_builtin: true, ..Default::default() };
        if let Some(icon) = self.get_gicon(db)
            && let Ok(Some(info)) = theme.lookup_by_gicon(&icon, size as u32, flags)
                && let Ok(px) = info.load_icon() { return Ok(px); }
        let fb = if self.metadata.mime_type.as_deref() == Some("x-directory/normal") { "folder" } else { "text-x-generic" };
        theme.load_icon(fb, size as u32, flags).map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::Style, format!("recent icon: theme: {e:?}")))
    }
    pub fn local_path(&self) -> Result<PathBuf, ToolkitError> {
        let bytes = decode_file_uri(self.get_uri())?;
        #[cfg(unix)] { use std::os::unix::ffi::OsStringExt; Ok(std::ffi::OsString::from_vec(bytes).into()) }
        #[cfg(not(unix))] { String::from_utf8(bytes).map(PathBuf::from).map_err(|_| err_m(ErrorKind::InvalidText, "recent: non utf8 filename")) }
    }
    pub fn exists(&self) -> bool { self.local_path().is_ok_and(|p| std::fs::metadata(p).is_ok()) }
}

fn validate_data(d: &RecentData) -> Result<(), ToolkitError> {
    [d.display_name.as_deref(), d.description.as_deref(), Some(d.mime_type.as_str()), Some(d.app_name.as_str()), Some(d.app_exec.as_str())]
        .into_iter().flatten().chain(d.groups.iter().map(String::as_str)).try_for_each(check_text)
}
fn validate_metadata(m: &RecentMetadata) -> Result<(), ToolkitError> {
    check_text(&m.uri)?;
    [m.display_name.as_deref(), m.description.as_deref(), m.mime_type.as_deref()].into_iter().flatten().try_for_each(check_text)?;
    for (i, a) in m.applications.iter().enumerate() {
        if a.name.is_empty() { return Err(err_m(ErrorKind::InvalidText, "recent: empty application")); }
        if m.applications[..i].iter().any(|o| o.name == a.name) { return Err(err_m(ErrorKind::AlreadyAttached, "recent: duplicate application")); }
        check_text(&a.name)?; check_text(&a.command)?;
    }
    m.groups.iter().try_for_each(|g| check_text(g))
}
fn file_basename(p: &[u8]) -> &[u8] {
    if p.is_empty() { return b"."; }
    let sep = |b: &u8| *b == b'/' || (cfg!(windows) && *b == b'\\');
    let end = p.iter().rposition(|b| !sep(b)).map_or(0, |i| i + 1);
    let drv = cfg!(windows) && p.first().is_some_and(u8::is_ascii_alphabetic) && p.get(1) == Some(&b':');
    if end == 0 || (drv && end == 2) { return if cfg!(windows) { b"\\" } else { b"/" }; }
    let start = p[..end].iter().rposition(sep).map_or(if drv { 2 } else { 0 }, |i| i + 1);
    &p[start..end]
}
fn decode_file_uri(uri: &str) -> Result<Vec<u8>, ToolkitError> {
    let bad = || err_m(ErrorKind::InvalidText, "recent: invalid file uri");
    if !uri.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:")) { return Err(bad()); }
    let mut path = uri[5..].split(['?', '#']).next().unwrap_or("");
    if let Some(auth) = path.strip_prefix("//") {
        let sep = auth.find('/').ok_or_else(bad)?;
        let h = &auth[..sep];
        if !h.is_empty() {
            let h = h.strip_suffix('.').unwrap_or(h);
            let ok = h.rsplit('.').next().and_then(|l| l.as_bytes().first()).is_some_and(u8::is_ascii_alphabetic)
                && h.split('.').all(|l| l.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    && l.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
            if !ok { return Err(bad()); }
        }
        path = &auth[sep..];
    }
    if !path.starts_with('/') { return Err(bad()); }
    let (mut out, bytes, mut i) = (Vec::with_capacity(path.len()), path.as_bytes(), 0);
    while i < bytes.len() {
        let v = if bytes[i] == b'%' {
            let h = bytes.get(i + 1).and_then(|b| (*b as char).to_digit(16));
            let l = bytes.get(i + 2).and_then(|b| (*b as char).to_digit(16));
            let v = h.zip(l).map(|(h, l)| ((h << 4) | l) as u8).ok_or_else(bad)?;
            if v == b'/' { return Err(bad()); }
            i += 3; v
        } else { let v = bytes[i]; i += 1; v };
        if v == 0 { return Err(bad()); }
        out.push(v);
    }
    Ok(out)
}

#[derive(Clone)]
pub struct RecentManagerChange { pub items: Vec<RecentInfo> }
struct ManagerState { revision: u64, items: Vec<RecentInfo> }

#[doc(hidden)]
pub struct RecentManagerInner {
    state: RefCell<ManagerState>, changed: Signal<RecentManagerChange>,
    services: RefCell<Option<Rc<ManagerServices>>>, runtime: RuntimeCharset,
    notify: NotifySignal, published_size: Cell<usize>,
}

#[derive(Clone)]
pub struct RecentManager(Rc<RecentManagerInner>);
crate::impl_rc_handle!(RecentManager => RecentManagerInner);
pub type WeakRecentManager = crate::handle::WeakHandle<RecentManager>;
impl Default for RecentManager { fn default() -> Self { Self::new() } }

impl RecentManager {
    pub fn new() -> Self { Self::with_parts(Vec::new(), RuntimeCharset::default(), None) }
    fn with_parts(items: Vec<RecentInfo>, runtime: RuntimeCharset, services: Option<Rc<ManagerServices>>) -> Self {
        Self(Rc::new(RecentManagerInner {
            state: RefCell::new(ManagerState { revision: 0, items }), changed: Signal::new(),
            services: RefCell::new(services), runtime, notify: NotifySignal::new(), published_size: Cell::new(0),
        }))
    }
    pub fn downgrade(&self) -> WeakRecentManager { crate::handle::RcHandle::downgrade(self) }
    pub fn revision(&self) -> u64 { self.0.state.borrow().revision }
    pub fn size(&self) -> usize { self.0.state.borrow().items.len() }
    fn get_items(&self) -> Vec<RecentInfo> { self.0.state.borrow().items.iter().rev().cloned().collect() }
    fn store_items(&self, items: impl IntoIterator<Item = RecentInfo>, bump: bool) {
        let mut st = self.0.state.borrow_mut();
        st.items = items.into_iter().map(|mut it| { it.bind_runtime(&self.0.runtime); it }).collect();
        if bump { st.revision = st.revision.wrapping_add(1); }
    }
    fn commit(&self, items: Vec<RecentInfo>) -> Result<(), ToolkitError> {
        self.store_items(items, true);
        self.publish_local()
    }
    fn publish_local(&self) -> Result<(), ToolkitError> {
        if let Some(s) = self.0.services.borrow().as_ref() { s.dirty.set(true); }
        self.queue_changed()
    }
    fn application_defaults(&self) -> Option<RecentApplicationDefaults> { None }
    fn add_full(&self, uri: &str, data: &RecentData, now: i64) -> Result<(), ToolkitError> {
        let enabled = self.0.services.borrow().as_ref().is_none_or(|s| setting_bool(s.settings.as_ref(), "gtk-recent-files-enabled", true));
        validate_data(data)?; check_text(uri)?;
        if !enabled { return Ok(()); }
        let resolved = if data.app_name.is_empty() || data.app_exec.is_empty() {
            Some(self.application_defaults().ok_or_else(|| err_m(ErrorKind::Io, "recent: application identity required"))?.resolve(data)?)
        } else { None };
        let prepared = resolved.as_ref().unwrap_or(data);
        let mut items = self.0.state.borrow().items.clone();
        if let Some(i) = items.iter().position(|it| it.get_uri() == uri) { items[i] = items[i].registered(prepared, now)?; }
        else { items.push(RecentInfo::from_data(uri, prepared, now)?); }
        self.commit(items)
    }
    pub fn add_item(&self, uri: &str) -> Result<(), ToolkitError> {
        check_text(uri)?;
        let d = RecentData {
            display_name: None, description: None, mime_type: DEFAULT_MIME.into(),
            app_name: String::new(), app_exec: String::new(), groups: Vec::new(), is_private: false,
        };
        self.add_full(uri, &d, unix_now())
    }
    fn remove_item(&self, uri: &str) -> Result<(), ToolkitError> {
        let mut items = self.0.state.borrow().items.clone();
        let i = items.iter().position(|it| it.get_uri() == uri).ok_or_else(|| err_nf(uri))?;
        items.remove(i);
        self.commit(items)
    }
    pub fn move_item(&self, uri: &str, target: Option<&str>) -> Result<(), ToolkitError> {
        if let Some(t) = target { check_text(t)?; }
        let mut items = self.0.state.borrow().items.clone();
        let i = items.iter().position(|it| it.get_uri() == uri).ok_or_else(|| err_nf(uri))?;
        let Some(target) = target.filter(|t| !t.is_empty()) else { items.remove(i); return self.commit(items); };
        if target == uri { return self.publish_local(); }
        let moved = items[i].with_uri(target, unix_now())?;
        let other = items.iter().position(|it| it.get_uri() == target);
        items[i] = moved;
        if let Some(o) = other { items.remove(o); }
        self.commit(items)
    }
    fn purge_items(&self) -> Result<i32, ToolkitError> {
        let sz = i32::try_from(self.size()).unwrap_or(i32::MAX);
        if sz != 0 { self.0.published_size.set(0); self.commit(Vec::new())?; }
        Ok(sz)
    }
    pub fn connect_changed(&self, cb: impl Fn(&RecentManagerChange) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect_changed(&self, h: HandlerId) -> bool { self.0.changed.disconnect(h) }
    pub fn connect_notify(&self, detail: Option<&str>, cb: impl Fn(&PropertyNotify) + 'static) -> HandlerId { self.0.notify.connect(detail, cb) }
    pub fn disconnect_notify(&self, h: HandlerId) -> bool { self.0.notify.disconnect(h) }
    fn publish_size(&self) { let sz = self.size(); if self.0.published_size.replace(sz) != sz { self.0.notify.emit("size"); } }
    fn deliver_changed(&self, normal: &[HandlerId]) {
        self.0.changed.emit_in(&RecentManagerChange { items: self.get_items() }, normal, |_, ()| false, || false);
    }
    pub async fn emit_changed(&self) -> Result<(), ToolkitError> {
        let normal = self.0.changed.snapshot_ids();
        let res = self.changed_default().await;
        self.deliver_changed(&normal);
        res
    }
    fn services(&self) -> Option<Rc<ManagerServices>> { self.0.services.borrow().clone() }
    pub fn filename(&self) -> Option<PathBuf> { self.services().map(|s| s.storage.filename().to_owned()) }
    pub fn storage(&self) -> Option<RecentStorage> { self.services().map(|s| s.storage.clone()) }

    pub async fn open(filename: PathBuf, main_loop: &MainLoop, settings: Option<Settings>) -> Result<Self, ToolkitError> {
        let storage = RecentStorage::new(filename).map_err(err_st)?;
        let out = storage.read().map_err(err_st)?.await.map_err(err_st)?;
        let items = out.contents.as_deref().and_then(|t| parse_xbel(t).ok()).unwrap_or_default();
        let svc = Rc::new(ManagerServices {
            storage, main_loop: main_loop.downgrade(), settings, monitor: Cell::new(None), timeout: Cell::new(None),
            change_age: Cell::new(0), dirty: Cell::new(false), running: Cell::new(false), again: Cell::new(false),
            observed: RefCell::new(out.contents), pending_external: RefCell::new(None),
        });
        let mgr = Self::with_parts(Vec::new(), RuntimeCharset::default(), Some(svc.clone()));
        mgr.store_items(items.into_iter().rev(), false);
        mgr.0.published_size.set(mgr.size());
        let w = mgr.downgrade();
        let src = main_loop.timeout_add(250, move || {
            let m = w.upgrade();
            if let Some(m) = &m { m.poll_external(); }
            m.is_some()
        }).map_err(|e| err_st(ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidText, format!("recent storage: context: {e:?}"))))?;
        svc.monitor.set(Some(src));
        Ok(mgr)
    }

    fn queue_changed(&self) -> Result<(), ToolkitError> {
        let Some(svc) = self.services() else {
            let n = self.0.changed.snapshot_ids(); self.publish_size(); self.deliver_changed(&n); return Ok(());
        };
        let ml = svc.main_loop.upgrade().ok_or_else(|| err_st(err_m(ErrorKind::Unavailable, "recent storage: closed")))?;
        if svc.timeout.get().is_none() {
            let w = self.downgrade();
            let src = ml.timeout_add(250, move || {
                if let Some(m) = w.upgrade() {
                    if let Some(s) = m.services() { s.timeout.set(None); s.change_age.set(0); }
                    m.begin_changed();
                }
                false
            }).map_err(|e| err_st(ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidText, format!("recent storage: context: {e:?}"))))?;
            svc.timeout.set(Some(src));
            return Ok(());
        }
        let age = svc.change_age.get() + 1;
        svc.change_age.set(age);
        if age > 250 {
            if let Some(s) = svc.timeout.take() { ml.source_remove(s); }
            svc.change_age.set(0);
            self.begin_changed();
        }
        Ok(())
    }

    fn begin_changed(&self) {
        let Some(svc) = self.services() else { return; };
        let Some(ml) = svc.main_loop.upgrade() else { return; };
        if svc.running.replace(true) { svc.again.set(true); return; }
        let (mgr, run) = (self.clone(), ChangedRun { svc, mgr: self.downgrade() });
        ml.context().spawn_local(async move { let _ = mgr.emit_changed().await; drop(run); });
    }

    pub(crate) async fn changed_default(&self) -> Result<(), ToolkitError> {
        let Some(svc) = self.services() else { return Ok(()); };
        let rev = self.revision();
        if !svc.dirty.get() {
            let contents = match svc.pending_external.borrow_mut().take() {
                Some(c) => c,
                None => svc.storage.read().map_err(err_st)?.await.map_err(err_st)?.contents,
            };
            if self.revision() != rev || svc.dirty.get() { return Err(err_stale()); }
            if *svc.observed.borrow() != contents {
                let items = contents.as_deref().map(parse_xbel).transpose()?.unwrap_or_default();
                self.store_items(items.into_iter().rev(), true);
                svc.observed.replace(contents);
            }
            self.publish_size();
            return Ok(());
        }
        let mut items = self.get_items();
        let enabled = setting_bool(svc.settings.as_ref(), "gtk-recent-files-enabled", true);
        let age = setting_int(svc.settings.as_ref(), "gtk-recent-files-max-age", 30);
        if !enabled || age == 0 { items.clear(); }
        else if age > 0 { let now = unix_now(); items.retain(|i| now.saturating_sub(i.metadata.modified) / 86_400 <= age); }
        items.truncate(1_000);
        let out = svc.storage.write(Arc::from(encode_xbel(&items)?)).map_err(err_st)?.await.map_err(err_st)?;
        svc.observed.replace(out.contents);
        svc.pending_external.borrow_mut().take();
        if self.revision() == rev { self.store_items(items.into_iter().rev(), false); svc.dirty.set(false); self.publish_size(); }
        Ok(())
    }

    fn poll_external(&self) {
        let Some(svc) = self.services() else { return; };
        let Some(ml) = svc.main_loop.upgrade() else { return; };
        if svc.running.get() || svc.dirty.get() || svc.storage.is_busy() { return; }
        let Ok(read) = svc.storage.read() else { return; };
        svc.running.set(true);
        let (mgr, rev, run) = (self.clone(), self.revision(), ChangedRun { svc, mgr: self.downgrade() });
        ml.context().spawn_local(async move {
            if let Ok(out) = read.await
                && mgr.revision() == rev && !run.svc.dirty.get()
                    && *run.svc.observed.borrow() != out.contents
                    && run.svc.pending_external.borrow().as_ref() != Some(&out.contents)
                {
                    run.svc.pending_external.replace(Some(out.contents));
                    let _ = mgr.queue_changed();
                }
            drop(run);
        });
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecentSortType { None, Mru, Lru, Custom }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecentChooserProperty { Filter, Limit, LocalOnly, SelectMultiple, ShowIcons, ShowNotFound, ShowPrivate, ShowTips, SortType }

#[derive(Clone)]
pub enum RecentChooserValue { Filter(Option<RecentFilter>), Integer(i32), Boolean(bool), SortType(RecentSortType) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentChooserSettings {
    pub limit: i32, pub local_only: bool, pub select_multiple: bool, pub show_icons: bool,
    pub show_not_found: bool, pub show_private: bool, pub show_tips: bool, pub sort_type: RecentSortType,
}
impl Default for RecentChooserSettings {
    fn default() -> Self {
        Self { limit: 20, local_only: true, select_multiple: false, show_icons: true, show_not_found: true, show_private: false, show_tips: false, sort_type: RecentSortType::None }
    }
}

pub type RecentSortFunc = Rc<dyn Fn(&RecentInfo, &RecentInfo) -> Ordering>;
#[derive(Clone)]
pub struct RecentChooserChange { pub property: RecentChooserProperty, pub settings: RecentChooserSettings }

struct ChooserState {
    settings: RecentChooserSettings, filters: Vec<RecentFilter>, current_filter: Option<RecentFilter>,
    selected: Vec<String>, cursor: Option<String>, sort: Option<RecentSortFunc>, limit_set: bool, retired: bool,
}

#[doc(hidden)]
pub struct RecentChooserInner {
    state: RefCell<ChooserState>, manager: RecentManager, mime: FilterMimeDatabase,
    manager_handler: Cell<Option<HandlerId>>, menus: RefCell<Vec<Weak<RecentMenuInner>>>,
    selection_changed: Signal<()>, activated: Signal<String>,
    view_changed: Signal<RecentChooserChange>, changed: Signal<RecentChooserChange>, filters_changed: Signal<()>,
}
impl Drop for RecentChooserInner {
    fn drop(&mut self) { if let Some(h) = self.manager_handler.take() { self.manager.disconnect_changed(h); } }
}

#[derive(Clone)]
pub struct RecentChooser(Rc<RecentChooserInner>);
crate::impl_rc_handle!(RecentChooser => RecentChooserInner);
pub type WeakRecentChooser = crate::handle::WeakHandle<RecentChooser>;

impl RecentChooser {
    pub fn new(manager: &RecentManager, mime: FilterMimeDatabase) -> Self {
        let ch = Self(Rc::new(RecentChooserInner {
            state: RefCell::new(ChooserState {
                settings: RecentChooserSettings::default(), filters: Vec::new(), current_filter: None,
                selected: Vec::new(), cursor: None, sort: None, limit_set: false, retired: false,
            }),
            manager: manager.clone(), mime, manager_handler: Cell::new(None), menus: RefCell::new(Vec::new()),
            selection_changed: Signal::new(), activated: Signal::new(), view_changed: Signal::new(),
            changed: Signal::new(), filters_changed: Signal::new(),
        }));
        let w = ch.downgrade();
        ch.0.manager_handler.set(Some(manager.connect_changed(move |_| { if let Some(c) = w.upgrade() { let _ = c.reconcile(); } })));
        ch
    }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.0.state.borrow().retired { Err(err_w("the chooser's view was destroyed")) } else { Ok(()) }
    }
    fn retire(&self) {
        self.0.state.borrow_mut().retired = true;
        self.0.selection_changed.disconnect_all(); self.0.activated.disconnect_all();
        self.0.view_changed.disconnect_all(); self.0.changed.disconnect_all(); self.0.filters_changed.disconnect_all();
    }
    fn apply_default_limit(&self, lim: i32) { let mut s = self.0.state.borrow_mut(); if !s.limit_set { s.settings.limit = lim; } }
    pub fn downgrade(&self) -> WeakRecentChooser { crate::handle::RcHandle::downgrade(self) }
    pub fn settings(&self) -> RecentChooserSettings { self.0.state.borrow().settings.clone() }
    pub fn get_local_only(&self) -> bool { self.0.state.borrow().settings.local_only }
    pub fn get_select_multiple(&self) -> bool { self.0.state.borrow().settings.select_multiple }
    pub fn get_filter(&self) -> Option<RecentFilter> { self.0.state.borrow().current_filter.clone() }
    pub fn list_filters(&self) -> Vec<RecentFilter> { self.0.state.borrow().filters.clone() }

    pub fn property(&self, p: RecentChooserProperty) -> RecentChooserValue {
        use RecentChooserProperty as P; use RecentChooserValue as V;
        let s = self.settings();
        match p {
            P::Filter => V::Filter(self.get_filter()), P::Limit => V::Integer(s.limit),
            P::LocalOnly => V::Boolean(s.local_only), P::SelectMultiple => V::Boolean(s.select_multiple),
            P::ShowIcons => V::Boolean(s.show_icons), P::ShowNotFound => V::Boolean(s.show_not_found),
            P::ShowPrivate => V::Boolean(s.show_private), P::ShowTips => V::Boolean(s.show_tips),
            P::SortType => V::SortType(s.sort_type),
        }
    }
    pub fn set_property(&self, p: RecentChooserProperty, v: RecentChooserValue) -> Result<(), ToolkitError> {
        use RecentChooserProperty as P; use RecentChooserValue as V;
        match (p, v) {
            (P::Filter, V::Filter(f)) => self.set_filter(f.as_ref()),
            (P::Limit, V::Integer(l)) => { if l < -1 { return Err(err_inv()); } self.live()?; self.0.state.borrow_mut().limit_set = true; self.update(P::Limit, |s| s.limit = l) }
            (P::LocalOnly, V::Boolean(b)) => self.set_local_only(b),
            (P::SelectMultiple, V::Boolean(b)) => self.set_select_multiple(b),
            (P::ShowIcons, V::Boolean(b)) => self.update(P::ShowIcons, |s| s.show_icons = b),
            (P::ShowNotFound, V::Boolean(b)) => self.update(P::ShowNotFound, |s| s.show_not_found = b),
            (P::ShowPrivate, V::Boolean(b)) => self.update(P::ShowPrivate, |s| s.show_private = b),
            (P::ShowTips, V::Boolean(b)) => self.update(P::ShowTips, |s| s.show_tips = b),
            (P::SortType, V::SortType(t)) => self.update(P::SortType, |s| s.sort_type = t),
            _ => Err(err_inv()),
        }
    }
    fn update(&self, property: RecentChooserProperty, edit: impl FnOnce(&mut RecentChooserSettings)) -> Result<(), ToolkitError> {
        self.live()?;
        let settings = {
            let mut st = self.0.state.borrow_mut();
            let prev = st.settings.clone(); edit(&mut st.settings);
            if st.settings == prev { return Ok(()); }
            st.settings.clone()
        };
        let ch = RecentChooserChange { property, settings };
        self.0.view_changed.emit(&ch); self.0.changed.emit(&ch);
        if matches!(property, RecentChooserProperty::ShowTips | RecentChooserProperty::ShowIcons) { Ok(()) } else { self.reconcile() }
    }
    pub fn set_local_only(&self, v: bool) -> Result<(), ToolkitError> { self.update(RecentChooserProperty::LocalOnly, |s| s.local_only = v) }
    pub fn set_select_multiple(&self, v: bool) -> Result<(), ToolkitError> {
        if self.0.menus.borrow().iter().any(|m| m.strong_count() != 0) { return Err(err_m(ErrorKind::Unsupported, "recent control: unsupported selection mode")); }
        self.update(RecentChooserProperty::SelectMultiple, |s| s.select_multiple = v)
    }
    pub fn set_sort_func(&self, sort: Option<RecentSortFunc>) -> Result<(), ToolkitError> {
        self.live()?; self.0.state.borrow_mut().sort = sort; self.reconcile()
    }
    pub fn add_filter(&self, f: &RecentFilter) -> Result<(), ToolkitError> {
        self.live()?;
        let ch = {
            let mut st = self.0.state.borrow_mut();
            if st.filters.iter().any(|x| x.same_filter(f)) { return Err(err_dup()); }
            st.filters.push(f.clone());
            let ch = !st.current_filter.as_ref().is_some_and(|a| st.filters.iter().any(|x| x.same_filter(a)));
            if ch { st.current_filter = Some(f.clone()); }
            ch
        };
        self.0.filters_changed.emit(&());
        if ch { self.filter_changed()?; }
        Ok(())
    }
    pub fn remove_filter(&self, f: &RecentFilter) -> Result<(), ToolkitError> {
        self.live()?;
        let ch = {
            let mut st = self.0.state.borrow_mut();
            let Some(i) = st.filters.iter().position(|x| x.same_filter(f)) else { return Ok(()); };
            st.filters.remove(i);
            let ch = st.current_filter.as_ref().is_some_and(|x| x.same_filter(f));
            if ch { st.current_filter = st.filters.first().cloned(); }
            ch
        };
        self.0.filters_changed.emit(&());
        if ch { self.filter_changed()?; }
        Ok(())
    }
    pub fn set_filter(&self, f: Option<&RecentFilter>) -> Result<(), ToolkitError> {
        self.live()?;
        {
            let mut st = self.0.state.borrow_mut();
            let same = match (st.current_filter.as_ref(), f) { (None, None) => true, (Some(a), Some(b)) => a.same_filter(b), _ => false };
            if same {
                let ch = RecentChooserChange { property: RecentChooserProperty::Filter, settings: st.settings.clone() };
                drop(st); self.0.changed.emit(&ch); return Ok(());
            }
            if let Some(f) = f && !st.filters.is_empty() && !st.filters.iter().any(|x| x.same_filter(f)) { return Err(err_inv()); }
            st.current_filter = f.cloned();
        }
        self.filter_changed()
    }
    fn filter_changed(&self) -> Result<(), ToolkitError> {
        let ch = RecentChooserChange { property: RecentChooserProperty::Filter, settings: self.settings() };
        self.0.view_changed.emit(&ch); self.0.changed.emit(&ch); self.reconcile()
    }
    fn get_items(&self) -> Result<Vec<RecentInfo>, ToolkitError> {
        let (s, filter, sort) = { let st = self.0.state.borrow(); (st.settings.clone(), st.current_filter.clone(), st.sort.clone()) };
        if s.limit == 0 { return Ok(Vec::new()); }
        let mut items = self.0.manager.get_items();
        items.retain(|info| (!s.local_only || info.is_local()) && (s.show_private || !info.metadata.is_private)
            && (s.show_not_found || info.exists()));
        if let Some(filter) = &filter {
            let needed = filter.get_needed();
            let mut acc = Vec::new();
            for info in items {
                let (dn, apps, grps) = (info.get_display_name(), info.applications(), info.metadata.groups.clone());
                let ok = filter.filter(&RecentFilterInfo {
                    uri: Some(info.get_uri()),
                    display_name: needed.contains(RecentFilterFlags::DISPLAY_NAME).then_some(dn.as_str()),
                    mime_type: Some(info.mime()),
                    applications: needed.contains(RecentFilterFlags::APPLICATION).then_some(apps.as_slice()),
                    groups: needed.contains(RecentFilterFlags::GROUP).then_some(grps.as_slice()),
                    age: needed.contains(RecentFilterFlags::AGE).then(|| info.age()),
                }, &self.0.mime);
                if ok {
                    acc.push(info);
                }
            }
            acc.reverse();
            items = acc;
        }
        let cmp = |a: &RecentInfo, b: &RecentInfo| match s.sort_type {
            RecentSortType::None => Ordering::Equal,
            RecentSortType::Mru => a.metadata.modified.cmp(&b.metadata.modified).reverse(),
            RecentSortType::Lru => a.metadata.modified.cmp(&b.metadata.modified),
            RecentSortType::Custom => sort.as_ref().map_or(Ordering::Equal, |f| f(a, b)),
        };
        items.sort_by(cmp);
        if s.limit >= 0 { items.truncate(s.limit as usize); }
        Ok(items)
    }
    pub fn get_uris(&self) -> Result<Vec<String>, ToolkitError> { Ok(self.get_items()?.iter().map(|i| i.get_uri().to_owned()).collect()) }
    /// The current selection in either single or multiple selection mode.
    pub fn selected_uris(&self) -> Vec<String> { self.0.state.borrow().selected.clone() }
    pub fn get_current_uri(&self) -> Option<String> {
        let st = self.0.state.borrow();
        if st.settings.select_multiple { None } else { st.cursor.clone().filter(|u| st.selected.contains(u)) }
    }
    pub fn select_uri(&self, uri: &str) -> Result<(), ToolkitError> { self.live()?; self.select_internal(uri, false) }
    pub fn unselect_uri(&self, uri: &str) -> Result<(), ToolkitError> {
        self.live()?;
        let mut sel = self.0.state.borrow().selected.clone(); sel.retain(|u| u != uri); self.replace_selection(sel); Ok(())
    }
    pub fn select_all(&self) -> Result<(), ToolkitError> {
        self.live()?; if self.get_select_multiple() { self.replace_selection(self.get_uris()?); } Ok(())
    }
    pub fn unselect_all(&self) -> Result<(), ToolkitError> { self.live()?; self.replace_selection(Vec::new()); Ok(()) }
    fn select_internal(&self, uri: &str, activate: bool) -> Result<(), ToolkitError> {
        if !self.get_items()?.iter().any(|i| i.get_uri() == uri) { return Err(err_nf(uri)); }
        if activate { self.0.activated.emit(&uri.to_owned()); }
        let mut sel = if self.get_select_multiple() { self.0.state.borrow().selected.clone() } else { Vec::new() };
        if !sel.iter().any(|u| u == uri) { sel.push(uri.to_owned()); }
        self.replace_selection(sel);
        Ok(())
    }
    fn replace_selection(&self, sel: Vec<String>) {
        let changed = {
            let mut st = self.0.state.borrow_mut();
            if st.selected == sel { return; }
            st.cursor = sel.last().cloned(); st.selected = sel; true
        };
        if changed { self.0.selection_changed.emit(&()); }
    }
    fn reconcile(&self) -> Result<(), ToolkitError> {
        let allowed = self.get_uris()?;
        let mut sel = self.0.state.borrow().selected.clone();
        sel.retain(|u| allowed.contains(u));
        if !self.get_select_multiple() && sel.len() > 1 {
            let cur = self.0.state.borrow().cursor.clone();
            sel.retain(|u| cur.as_ref() == Some(u));
        }
        self.replace_selection(sel);
        Ok(())
    }
    crate::signal_methods! { pub connect connect_changed(&RecentChooserChange) => [0.changed]; }
    pub fn connect_item_activated(&self, cb: impl Fn(&String) + 'static) -> HandlerId { self.0.activated.connect(cb) }
    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.changed.disconnect(h) || self.0.view_changed.disconnect(h)
            || self.0.selection_changed.disconnect(h) || self.0.activated.disconnect(h) || self.0.filters_changed.disconnect(h)
    }
}

#[derive(Clone)]
pub struct RecentChooserRow { pub uri: String, pub info: RecentInfo, pub path: Rc<TreePath> }

struct WidgetInner {
    chooser: RecentChooser, root: WidgetBox, scrolled: ScrolledWindow, tree: TreeView,
    timeline: timeline::Timeline, search: crate::SearchEntry, meta_col: TreeViewColumn,
    filter_box: WidgetBox, filter_combo: ComboBoxText, popup: Menu, show_private: CheckMenuItem,
    rows: RefCell<Vec<RecentChooserRow>>, dirty: Cell<bool>, shown_rev: Cell<Option<u64>>,
    syncing: Cell<bool>, handlers: RefCell<Vec<HandlerId>>, mgr_handler: Cell<Option<HandlerId>>,
}
impl Drop for WidgetInner {
    fn drop(&mut self) {
        for h in self.handlers.get_mut().drain(..) { self.chooser.disconnect(h); }
        if let Some(h) = self.mgr_handler.take() { self.chooser.0.manager.disconnect_changed(h); }
        self.popup.widget().destroy(); self.root.widget().destroy();
    }
}

#[derive(Clone)]
pub struct RecentChooserWidget(Rc<WidgetInner>);
impl WidgetObject for RecentChooserWidget {
    fn widget_state(&self) -> WidgetState { self.0.root.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

fn sel_mode(m: bool) -> ListSelectionMode { if m { ListSelectionMode::Multiple } else { ListSelectionMode::Single } }
fn model_str(m: &ColumnModel, it: &ColumnIter, col: usize) -> Result<Option<String>, ToolkitError> {
    match m.get_value(it, col).map_err(err_w)? { ColumnValue::String(s) => Ok(s), _ => Err(err_inv()) }
}
fn recent_store() -> Result<ColumnListStore, ToolkitError> {
    ColumnListStore::new(&[ColumnType::String, ColumnType::String, ColumnType::String, ColumnType::Object(Some(TypeId::of::<Arc<ImageGicon>>())), ColumnType::String]).map_err(err_w)
}

impl RecentChooserWidget {
    pub async fn new(env: &RecentEnvironment, mime: FilterMimeDatabase) -> Result<Self, ToolkitError> {
        let mgr = env.get_default().await?;
        let v = Self::from_chooser(RecentChooser::new(&mgr, mime), env)?;
        v.widget().set_settings(env.0.settings.clone()).map_err(err_w)?;
        Ok(v)
    }
    fn from_chooser(chooser: RecentChooser, env: &RecentEnvironment) -> Result<Self, ToolkitError> {
        chooser.apply_default_limit(i32::try_from(setting_int(env.0.settings.as_ref(), "gtk-recent-files-limit", 50)).unwrap_or(50));
        chooser.set_property(RecentChooserProperty::SortType, RecentChooserValue::SortType(RecentSortType::Mru))?;
        let origin = std::time::Instant::now();
        let search = crate::SearchEntry::new(move || origin.elapsed().as_nanos() as u64)?;
        search.entry().set_placeholder_text(Some("Search recent files"))?;
        search.widget().set_visible(true)?;
        let root = WidgetBox::new(BoxOrientation::Vertical, 6);
        root.widget().set_constructed_type("GtkRecentChooserWidget", "box");
        root.pack_start(OwnedWidget::new(search.clone()), false, true, 0).map_err(err_w)?;
        let scrolled = ScrolledWindow::new().map_err(err_w)?;
        scrolled.set_shadow_type(FrameShadowType::In).map_err(err_w)?;
        scrolled.widget().get_style_context()?.add_class("rounded-list")?;
        scrolled.set_min_content_width(280);
        scrolled.set_min_content_height(210);
        let tree = TreeView::new().map_err(err_w)?;
        tree.set_show_expanders(false)?;
        tree.set_row_separator_func(Some(Rc::new(|m, it| matches!(m.get_value(it, 1), Ok(ColumnValue::String(None))))))?;
        let txt_ren = CellRendererText::new().renderer();
        txt_ren.set_fixed_size(180, 50)?;
        txt_ren.set_property("ellipsize", CellValue::I32(3)).map_err(err_w)?;
        let meta_col = TreeViewColumn::new().map_err(err_w)?;
        meta_col.set_expand(true);
        meta_col.pack_start(&txt_ren, true).map_err(err_w)?;
        meta_col.add_attribute(&txt_ren, "text", 0).map_err(err_w)?;
        tree.append_column(&meta_col).map_err(err_w)?;
        tree.set_headers_visible(false).map_err(err_w)?;
        tree.set_enable_search(false);
        tree.widget().set_has_tooltip(true).map_err(err_w)?;
        tree.widget().set_visible(true).map_err(err_w)?;
        scrolled.set_child(Some(OwnedWidget::new(tree.clone()))).map_err(err_w)?;
        scrolled.widget().set_visible(true).map_err(err_w)?;
        root.pack_start(OwnedWidget::new(scrolled.clone()), true, true, 0).map_err(err_w)?;
        let filter_box = WidgetBox::new(BoxOrientation::Horizontal, 12);
        let filter_combo = ComboBoxText::new().map_err(err_wd)?;
        filter_combo.widget().set_tooltip_text(Some("Select which type of documents are shown")).map_err(err_w)?;
        filter_combo.widget().set_visible(true).map_err(err_w)?;
        filter_box.pack_end(OwnedWidget::new(filter_combo.clone()), false, false, 0).map_err(err_w)?;
        filter_box.widget().set_no_show_all(true).map_err(err_w)?;
        root.pack_end(OwnedWidget::new(filter_box.clone()), false, false, 0).map_err(err_w)?;
        let popup = Menu::new(&MenuEnvironment::default()).map_err(err_w)?;
        let copy = MenuItem::new_with_mnemonic("Copy _Location").map_err(err_w)?;
        let remove = MenuItem::new_with_mnemonic("_Remove From List").map_err(err_w)?;
        let clear = MenuItem::new_with_mnemonic("_Clear List").map_err(err_w)?;
        let show_private = CheckMenuItem::new_with_mnemonic("Show _Private Resources").map_err(err_w)?;
        let (s1, s2) = (SeparatorMenuItem::new().map_err(err_w)?, SeparatorMenuItem::new().map_err(err_w)?);
        for it in [copy.clone(), s1.menu_item(), remove.clone(), clear.clone(), s2.menu_item(), show_private.item().clone()] {
            it.widget().set_visible(true).map_err(err_w)?; popup.shell().append(&it).map_err(err_w)?;
        }
        popup.attach_to_widget(&tree.widget(), None).map_err(err_w)?;
        let view = Self(Rc::new(WidgetInner {
            chooser, root, scrolled, tree, search, timeline: timeline::Timeline::new(env.0.main_loop.context())?, meta_col, filter_box, filter_combo, popup, show_private,
            rows: RefCell::new(Vec::new()), dirty: Cell::new(true), shown_rev: Cell::new(None),
            syncing: Cell::new(false), handlers: RefCell::new(Vec::new()), mgr_handler: Cell::new(None),
        }));
        view.wire_timeline();
        view.wire(copy, remove, clear)?;
        view.sync_filters()?;
        view.refresh()?;
        Ok(view)
    }

    fn weak_cb(&self, f: impl Fn(&Self) -> Result<(), ToolkitError> + 'static) -> impl Fn() + 'static {
        let w = Rc::downgrade(&self.0);
        move || { if let Some(i) = w.upgrade() { let _ = f(&Self(i)); } }
    }

    fn wire(&self, copy: MenuItem, remove: MenuItem, clear: MenuItem) -> Result<(), ToolkitError> {
        let ch = &self.0.chooser;
        let w = Rc::downgrade(&self.0);
        let h1 = ch.0.view_changed.connect(move |c| { if let Some(i) = w.upgrade() { let _ = Self(i).apply_change(c); } });
        let f_sel = self.weak_cb(Self::sync_selection);
        let h2 = ch.0.selection_changed.connect(move |_| f_sel());
        let f_flt = self.weak_cb(Self::sync_filters);
        let h3 = ch.0.filters_changed.connect(move |_| f_flt());
        self.0.handlers.replace(vec![h1, h2, h3]);
        let f_rel = self.weak_cb(Self::reload);
        self.0.mgr_handler.set(Some(ch.0.manager.connect_changed(move |_| f_rel())));
        let w = Rc::downgrade(&self.0);
        self.0.filter_combo.connect_changed(move |_| {
            if let Some(i) = w.upgrade().filter(|i| !i.syncing.get()) {
                let v = Self(i);
                let f = v.0.filter_combo.active().and_then(|idx| v.0.chooser.list_filters().get(idx).cloned());
                let _ = v.0.chooser.set_filter(f.as_ref());
            }
        });
        let (w1, w2, w3, w4) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0), Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        self.0.tree.connect_row_activated(move |ev| {
            if let Some(i) = w1.upgrade() {
                let v = Self(i);
                if !v.is_dirty() && let Ok(Some(uri)) = model_str(&ev.model, &ev.iter, 1) { v.0.chooser.0.activated.emit(&uri); }
            }
        });
        self.0.tree.get_selection().connect_changed(move |ev| {
            if let Some(i) = w2.upgrade() { let v = Self(i); if !v.is_dirty() && !v.0.syncing.get() { let _ = v.adopt_selection(ev); } }
        });
        self.0.tree.widget().connect_query_tooltip(move |q| {
            w3.upgrade().is_some_and(|i| { let v = Self(i); !v.is_dirty() && v.0.chooser.settings().show_tips && v.query_tooltip(q).unwrap_or(false) })
        }).map_err(err_w)?;
        self.0.tree.widget().connect_specific_event(WidgetEventKind::ButtonPress, move |ev| {
            w4.upgrade().is_some_and(|i| { let v = Self(i); ev.event.triggers_context_menu() && !v.is_dirty() && v.context_press(&ev.event).unwrap_or(false) })
        }).map_err(err_w)?;
        let f_pop = self.weak_cb(|v| v.popup_context_menu(None));
        self.0.tree.widget().connect_popup_menu(move |_| { f_pop(); true }).map_err(err_w)?;
        let tw = self.0.tree.widget();
        tw.drag_source_set(GDK_BUTTON1_MASK, &[], GdkDragActions::new([GdkDragAction::Copy])).map_err(err_w)?;
        tw.drag_source_add_uri_targets().map_err(err_w)?;
        let wd = Rc::downgrade(&self.0);
        tw.connect_drag_data_get(move |req| {
            if let Some(i) = wd.upgrade() {
                let uris = i.chooser.0.state.borrow().selected.clone();
                if !uris.is_empty() {
                    let _ = req.data().and_then(|mut d| { d.set_uris(&uris.iter().map(String::as_str).collect::<Vec<_>>())?; req.set_data(d) });
                }
            }
        }).map_err(err_w)?;
        let (f_cp, f_rm, f_cl) = (
            self.weak_cb(Self::copy_location),
            self.weak_cb(|v| if v.0.chooser.get_select_multiple() { Ok(()) } else if let Some(u) = v.0.chooser.get_current_uri() { v.0.chooser.0.manager.remove_item(&u) } else { Ok(()) }),
            self.weak_cb(|v| v.0.chooser.0.manager.purge_items().map(drop)),
        );
        copy.connect_activate(move |_| f_cp());
        remove.connect_activate(move |_| f_rm());
        clear.connect_activate(move |_| f_cl());
        let wp = Rc::downgrade(&self.0);
        self.0.show_private.connect_toggled(move |it| {
            if let Some(i) = wp.upgrade().filter(|i| !i.syncing.get()) {
                let _ = i.chooser.update(RecentChooserProperty::ShowPrivate, |s| s.show_private = it.get_active());
            }
        });
        let wc = Rc::downgrade(&self.0.chooser.0);
        self.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) && let Some(i) = wc.upgrade() { RecentChooser(i).retire(); }
        }).map_err(err_w)?;
        Ok(())
    }

    pub fn chooser(&self) -> RecentChooser { self.0.chooser.clone() }
    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn body(&self) -> WidgetBox { self.0.root.clone() }
    pub fn scrolled_window(&self) -> ScrolledWindow { self.0.scrolled.clone() }
    pub fn filter_combo(&self) -> ComboBoxText { self.0.filter_combo.clone() }
    pub fn filter_box(&self) -> WidgetBox { self.0.filter_box.clone() }
    pub fn search_entry(&self) -> crate::Entry { self.0.search.entry().clone() }
    pub fn set_icon_provider(&self, p: Option<Rc<dyn ImageIconProvider>>) {
        self.0.timeline.provider.replace(p);
        let _ = self.0.tree.widget().queue_draw();
    }
    fn is_dirty(&self) -> bool {
        self.0.dirty.get() || self.widget().is_destroyed() || self.0.shown_rev.get() != self.0.chooser.get_filter().as_ref().map(RecentFilter::revision)
    }
    pub fn rows(&self) -> Result<Vec<RecentChooserRow>, ToolkitError> { if self.is_dirty() { Err(err_stale()) } else { Ok(self.0.rows.borrow().clone()) } }
    pub fn tree_view(&self) -> Result<TreeView, ToolkitError> { if self.is_dirty() { Err(err_stale()) } else { Ok(self.0.tree.clone()) } }

    fn adopt_limit(&self) {
        let s = self.widget().bound_settings().ok().flatten();
        self.0.chooser.apply_default_limit(i32::try_from(setting_int(s.as_ref(), "gtk-recent-files-limit", 50)).unwrap_or(20));
    }
    fn apply_change(&self, c: &RecentChooserChange) -> Result<(), ToolkitError> {
        use RecentChooserProperty as P;
        if matches!(c.property, P::LocalOnly | P::ShowNotFound | P::ShowPrivate | P::SortType | P::Filter) { self.adopt_limit(); }
        match c.property {
            P::ShowTips => self.widget().notify_property("show-tips"),
            P::ShowIcons => { self.0.tree.widget().queue_draw()?; self.widget().notify_property("show-icons"); }
            P::SelectMultiple => {
                self.0.tree.get_selection().set_mode(sel_mode(c.settings.select_multiple)).map_err(err_w)?;
                self.widget().notify_property("select-multiple");
            }
            P::Filter => { self.sync_filters()?; self.refresh()?; }
            _ => self.refresh()?,
        }
        Ok(())
    }
    fn sync_filters(&self) -> Result<(), ToolkitError> {
        let (filters, cur) = (self.0.chooser.list_filters(), self.0.chooser.get_filter());
        let prev = self.0.syncing.replace(true);
        let res = (|| {
            self.0.filter_combo.remove_all();
            for f in &filters { self.0.filter_combo.append_text(&f.get_name().unwrap_or_else(|| "Untitled filter".into())).map_err(err_wd)?; }
            self.0.filter_combo.set_active(cur.as_ref().and_then(|c| filters.iter().position(|x| x.same_filter(c)))).map_err(err_wd)
        })();
        self.0.syncing.set(prev); res?;
        let shown = !filters.is_empty();
        self.0.filter_box.widget().set_visible(shown).map_err(err_w)?;
        if shown { self.0.filter_combo.widget().set_visible(true).map_err(err_w)?; }
        Ok(())
    }
    fn sync_selection(&self) -> Result<(), ToolkitError> {
        if self.0.syncing.get() || self.is_dirty() { return Ok(()); }
        let sel = self.0.chooser.0.state.borrow().selected.clone();
        // Release the rows before emitting selection callbacks.
        let rows = self.0.rows.borrow().iter().map(|r| (r.path.clone(), sel.contains(&r.uri))).collect::<Vec<_>>();
        self.0.syncing.set(true);
        let res = (|| {
            let ts = self.0.tree.get_selection();
            for (path, selected) in rows {
                if selected != ts.path_is_selected(&path)? {
                    if selected { ts.select_path(&path)?; } else { ts.unselect_path(&path)?; }
                }
            }
            Ok(())
        })();
        self.0.syncing.set(false); res
    }
    pub fn refresh(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(err_w)?;
        self.0.dirty.set(true);
        let store = recent_store()?;
        let rows = self.populate(&store)?;
        self.install_store(&store, rows)
    }
    // The rows are in memory. Only image decoding needs a background task.
    pub fn reload(&self) -> Result<(), ToolkitError> { self.refresh() }
    fn install_store(&self, store: &ColumnListStore, rows: Vec<RecentChooserRow>) -> Result<(), ToolkitError> {
        let s = self.0.chooser.settings();
        let rev = self.0.chooser.get_filter().as_ref().map(RecentFilter::revision);
        self.0.timeline.reset();
        self.0.tree.set_model(Some(store.model())).map_err(err_w)?;
        let ts = self.0.tree.get_selection();
        ts.set_mode(sel_mode(s.select_multiple)).map_err(err_w)?;
        let (cur, sel) = { let st = self.0.chooser.0.state.borrow(); (st.cursor.clone(), st.selected.clone()) };
        if let Some(r) = rows.iter().find(|r| cur.as_ref() == Some(&r.uri)) {
            self.0.tree.set_cursor(&r.path, Some(&self.0.meta_col), false).map_err(err_w)?;
        }
        ts.unselect_all().map_err(err_w)?;
        for r in rows.iter().filter(|r| sel.contains(&r.uri)) { ts.select_path(&r.path).map_err(err_w)?; }
        self.0.rows.replace(rows); self.0.shown_rev.set(rev); self.0.dirty.set(false);
        if !sel.is_empty() {
            let mut visible = sel;
            visible.retain(|uri| self.0.rows.borrow().iter().any(|r| &r.uri == uri));
            self.0.chooser.replace_selection(visible);
        }
        Ok(())
    }
    fn adopt_selection(&self, ev: &TreeSelectionChange) -> Result<(), ToolkitError> {
        let m = ev.model.as_ref().ok_or_else(err_stale)?;
        let mut uris = Vec::new();
        for p in &ev.selected {
            let mut it = ColumnIter::invalid();
            if !m.get_iter(&mut it, p).map_err(err_w)? { return Err(err_stale()); }
            uris.push(model_str(m, &it, 1)?.ok_or_else(err_inv)?);
        }
        self.0.syncing.set(true); self.0.chooser.replace_selection(uris); self.0.syncing.set(false);
        Ok(())
    }
    fn query_tooltip(&self, q: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        let Some(ev) = self.0.tree.get_tooltip_context(q.x.into(), q.y.into(), q.keyboard).map_err(err_w)? else { return Ok(false); };
        q.tooltip.set_text(model_str(&ev.model, &ev.iter, 2)?.as_deref()).map_err(err_w)?;
        self.0.tree.set_tooltip_row(&q.tooltip, &ev.path).map_err(err_w)?;
        Ok(true)
    }
    fn context_press(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(pt) = ev.get_coords() else { return Ok(false); };
        let (x, y) = self.0.tree.convert_widget_to_bin_window_coords(pt.x as i64, pt.y as i64).map_err(err_w)?;
        let Some((p, ..)) = self.0.tree.get_path_at_pos(x, y).map_err(err_w)? else { return Ok(false); };
        if !self.0.rows.borrow().iter().any(|r| *r.path == p) { return Ok(false); }
        self.0.tree.get_selection().select_path(&p).map_err(err_w)?;
        self.popup_context_menu(Some(ev))?;
        Ok(true)
    }
    pub fn popup_context_menu(&self, trigger: Option<&GdkEvent>) -> Result<(), ToolkitError> {
        let prev = self.0.syncing.replace(true);
        let r = self.0.show_private.set_active(self.0.chooser.settings().show_private);
        self.0.syncing.set(prev); r.map_err(err_w)?;
        match trigger.filter(|e| e.triggers_context_menu()) {
            Some(e) => self.0.popup.popup_at_pointer(Some(e)),
            None => self.0.popup.popup_at_widget(&self.0.tree.widget(), GdkGravity::Center, GdkGravity::Center)
                .and_then(|()| self.0.popup.shell().select_first(false)),
        }.map_err(err_w)
    }
    fn copy_location(&self) -> Result<(), ToolkitError> {
        let Some(uri) = self.0.chooser.get_current_uri() else { return Ok(()); };
        let rt = self.widget().current_event_runtime().map_err(err_w)?.ok_or_else(|| err_w("no event runtime for the clipboard"))?;
        let cb = rt.clipboard_runtime().ok_or_else(|| err_w("no clipboard runtime"))?.get_default(&self.widget().get_display().map_err(err_w)?).map_err(err_w)?;
        let fut = cb.set_text(&uri);
        rt.context().spawn_local(async move { let _ = fut.await; });
        Ok(())
    }
}

#[derive(Clone)]
pub struct RecentMenuRow { pub info: RecentInfo, pub item: MenuItem }

struct RecentMenuInner {
    icon_provider: Option<Rc<dyn ImageIconProvider>>, chooser: RecentChooser, menu: Menu, placeholder: MenuItem,
    rows: RefCell<Vec<RecentMenuRow>>, dirty: Cell<bool>, shown_rev: Cell<Option<u64>>,
    handlers: RefCell<Vec<HandlerId>>, mgr_handler: Cell<Option<HandlerId>>,
}
impl Drop for RecentMenuInner {
    fn drop(&mut self) {
        for h in self.handlers.get_mut().drain(..) { self.chooser.disconnect(h); }
        if let Some(h) = self.mgr_handler.take() { self.chooser.0.manager.disconnect_changed(h); }
        self.menu.widget().destroy();
    }
}

#[derive(Clone)]
pub struct RecentChooserMenu(Rc<RecentMenuInner>);
impl WidgetObject for RecentChooserMenu {
    fn widget_state(&self) -> WidgetState { self.0.menu.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.menu.show_all_children() }
}

impl RecentChooserMenu {
    pub async fn new(menus: &MenuEnvironment, env: &RecentEnvironment, mime: FilterMimeDatabase) -> Result<Self, ToolkitError> {
        let mgr = env.get_default().await?;
        let chooser = RecentChooser::new(&mgr, mime);
        if chooser.get_select_multiple() { return Err(err_m(ErrorKind::Unsupported, "recent control: unsupported selection mode")); }
        let menu = Menu::new(menus).map_err(err_w)?;
        menu.widget().set_constructed_type("GtkRecentChooserMenu", "menu");
        menu.widget().set_settings(env.0.settings.clone()).map_err(err_w)?;
        let ph = MenuItem::new_with_label("No items found").map_err(err_w)?;
        ph.widget().set_sensitive(false).map_err(err_w)?;
        menu.shell().insert(&ph, 0).map_err(err_w)?;
        ph.widget().set_no_show_all(true).map_err(err_w)?;
        ph.widget().set_visible(true).map_err(err_w)?;
        let res = Self(Rc::new(RecentMenuInner {
            icon_provider: menus.image_provider(), chooser, menu, placeholder: ph,
            rows: RefCell::new(Vec::new()), dirty: Cell::new(true), shown_rev: Cell::new(None),
            handlers: RefCell::new(Vec::new()), mgr_handler: Cell::new(None),
        }));
        { let mut ms = res.0.chooser.0.menus.borrow_mut(); ms.retain(|m| m.strong_count() != 0); ms.push(Rc::downgrade(&res.0)); }
        let (w1, w2, wc) = (Rc::downgrade(&res.0), Rc::downgrade(&res.0), Rc::downgrade(&res.0.chooser.0));
        res.0.handlers.replace(vec![res.0.chooser.0.view_changed.connect(move |c| {
            if let Some(i) = w1.upgrade() { let _ = Self(i).apply_change(c); }
        })]);
        res.0.mgr_handler.set(Some(res.0.chooser.0.manager.connect_changed(move |_| {
            if let Some(i) = w2.upgrade() { let _ = Self(i).refresh(); }
        })));
        res.0.chooser.apply_default_limit(10);
        res.0.menu.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) && let Some(i) = wc.upgrade() { RecentChooser(i).retire(); }
        }).map_err(err_w)?;
        res.refresh()?;
        Ok(res)
    }
    pub fn chooser(&self) -> RecentChooser { self.0.chooser.clone() }
    pub fn menu(&self) -> Menu { self.0.menu.clone() }
    pub fn placeholder(&self) -> MenuItem { self.0.placeholder.clone() }
    pub fn disconnect(&self, _: HandlerId) -> bool { false }
    fn shows(&self, it: &MenuItem) -> bool { self.0.menu.shell().items().iter().any(|x| x.id() == it.id()) }
    fn is_dirty(&self) -> bool {
        self.0.dirty.get() || self.0.menu.widget().is_destroyed()
            || self.0.shown_rev.get() != self.0.chooser.get_filter().as_ref().map(RecentFilter::revision)
            || self.0.rows.borrow().iter().any(|r| !self.shows(&r.item))
    }
    pub fn rows(&self) -> Result<Vec<RecentMenuRow>, ToolkitError> { if self.is_dirty() { Err(err_stale()) } else { Ok(self.0.rows.borrow().clone()) } }
    fn apply_change(&self, c: &RecentChooserChange) -> Result<(), ToolkitError> {
        match c.property {
            RecentChooserProperty::ShowTips => {
                for r in self.0.rows.borrow().clone() { r.item.widget().set_has_tooltip(c.settings.show_tips).map_err(err_w)?; }
                self.0.menu.widget().notify_property("show-tips");
            }
            RecentChooserProperty::ShowIcons => { self.refresh()?; self.0.menu.widget().notify_property("show-icons"); }
            _ => self.refresh()?,
        }
        Ok(())
    }
    pub fn refresh(&self) -> Result<(), ToolkitError> {
        self.0.menu.widget().ensure_live().map_err(err_w)?;
        self.0.dirty.set(true);
        let (s, rev) = (self.0.chooser.settings(), self.0.chooser.get_filter().as_ref().map(RecentFilter::revision));
        let mut rows = Vec::new();
        for info in self.0.chooser.get_items()? {
            let item = MenuItem::new_with_label(&info.get_display_name()).map_err(err_w)?;
            if let Some(l) = item.button().caption_label() { l.set_ellipsize(TextEllipsizeMode::End).map_err(err_w)?; l.set_max_width_chars(30); }
            item.button().set_always_show_image(true).map_err(err_w)?;
            if s.show_icons {
                let img = Image::new_from_gicon(info.get_gicon(&self.0.chooser.0.mime).map(Arc::new), IconSize::MENU, self.0.icon_provider.clone()).map_err(err_w)?;
                item.button().set_image(Some(&img)).map_err(err_w)?;
            }
            item.widget().set_visible(true).map_err(err_w)?;
            if let Some(p) = info.uri_display() {
                item.widget().set_tooltip_text(Some(&format!("Open \u{201c}{p}\u{201d}"))).map_err(err_w)?;
                item.widget().set_has_tooltip(s.show_tips).map_err(err_w)?;
            }
            let (w, uri) = (Rc::downgrade(&self.0), info.get_uri().to_owned());
            item.connect_activate(move |_| { if let Some(i) = w.upgrade() { let m = Self(i); if !m.is_dirty() { let _ = m.0.chooser.select_internal(&uri, true); } } });
            rows.push(RecentMenuRow { info, item });
        }
        let sh = self.0.menu.shell();
        for r in self.0.rows.borrow().clone().iter().filter(|r| self.shows(&r.item)) { sh.remove(&r.item).map_err(err_w)?; }
        self.0.rows.replace(rows.clone());
        let anchor = sh.items().iter().position(|x| x.id() == self.0.placeholder.id());
        for (off, r) in rows.iter().enumerate() {
            match anchor {
                Some(a) => sh.insert(&r.item, i32::try_from(a + off).map_err(|_| err_inv())?),
                None => sh.append(&r.item),
            }.map_err(err_w)?;
        }
        self.0.placeholder.widget().set_visible(rows.is_empty()).map_err(err_w)?;
        self.0.shown_rev.set(rev); self.0.dirty.set(false);
        Ok(())
    }
}

struct DialogInner { dialog: DialogWindow, view: RecentChooserWidget }
impl Drop for DialogInner {
    fn drop(&mut self) { self.dialog.window().widget().destroy(); }
}

/// A date-grouped recent-file chooser with a search field and centered actions.
#[derive(Clone)]
pub struct RecentChooserDialog(Rc<DialogInner>);
impl WidgetObject for RecentChooserDialog {
    fn widget_state(&self) -> WidgetState { self.0.dialog.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.dialog.window().show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.dialog.window().forall_children() }
}
impl std::ops::Deref for RecentChooserDialog { type Target = RecentChooser; fn deref(&self) -> &RecentChooser { &self.0.view.0.chooser } }

impl RecentChooserDialog {
    /// Build the standard picker using the application's display, event loop
    /// and desktop history. A parent is optional, even for native windows.
    pub async fn for_application(
        runtime: &crate::application::ApplicationRuntime,
        parent: Option<&Window>,
    ) -> Result<Self, ToolkitError> {
        let settings = runtime.display_manager().get_default_settings()?;
        let env = RecentEnvironment::new(runtime.main_loop(), settings, None)?;
        let windows = parent.map(Window::environment).unwrap_or_else(|| runtime.window_environment());
        Self::build(None, parent, &env, FilterMimeDatabase::default(), &[], Some(&windows)).await
    }

    /// Pass an empty button list for Open (ACCEPT) and Cancel. A nonempty list
    /// replaces the standard actions and retains the supplied response IDs.
    pub async fn new(title: Option<&str>, parent: Option<&Window>, env: &RecentEnvironment, mime: FilterMimeDatabase, buttons: &[(&str, ResponseId)]) -> Result<Self, ToolkitError> {
        Self::build(title, parent, env, mime, buttons, parent.map(Window::environment).as_ref()).await
    }

    async fn build(
        title: Option<&str>, parent: Option<&Window>, env: &RecentEnvironment,
        mime: FilterMimeDatabase, buttons: &[(&str, ResponseId)],
        environment: Option<&crate::window_group::WindowEnvironment>,
    ) -> Result<Self, ToolkitError> {
        let mgr = env.get_default().await?;
        let view = RecentChooserWidget::from_chooser(RecentChooser::new(&mgr, mime), env)?;
        let settings = parent.map(|p| p.widget().bound_settings()).transpose()?.flatten();
        let dialog = DialogWindow::with_preferences(
            title.or(Some("Open recent file")), Some(false), environment,
            settings.as_ref().or(env.0.settings.as_ref()),
        )?;
        let window = dialog.window();
        window.widget().set_constructed_type("GtkRecentChooserDialog", "window");
        window.set_transient_for(parent)?;
        window.request_initial_hints(Some(crate::gdk_window::GdkWindowTypeHint::Dialog), None);
        if let Some(bar) = window.titlebar().as_ref().and_then(|t| t.downcast_ref::<crate::HeaderBar>()) {
            bar.update_window_buttons()?;
        }
        window.set_default_size(456, 560);
        dialog.get_vbox().widget().set_margins(crate::widget_layout::WidgetMargins {
            left: 14, right: 14, top: 12, bottom: 16,
        });
        dialog.get_vbox().set_spacing(14);
        let content = dialog.get_content_area();
        content.set_spacing(14);
        content.pack_start(OwnedWidget::new(view.clone()), true, true, 0)?;
        view.widget().show()?;
        let rule = crate::separator::Separator::new(BoxOrientation::Horizontal);
        rule.widget().show()?;
        content.pack_start(OwnedWidget::new(rule), false, true, 0)?;

        let chooser = view.chooser();
        if buttons.is_empty() {
            let open = dialog.add_button("_Open", ResponseId::ACCEPT)?;
            dialog.add_button("_Cancel", ResponseId::CANCEL)?;
            dialog.set_default_response(ResponseId::ACCEPT)?;
            open.widget().set_sensitive(false)?;
            let action = open.downgrade();
            let owner = Rc::downgrade(&chooser.0);
            let handler = chooser.0.selection_changed.connect(move |_| {
                if let (Some(chooser), Some(open)) = (owner.upgrade(), action.upgrade()) {
                    let enabled = !chooser.state.borrow().selected.is_empty();
                    let _ = open.widget().set_sensitive(enabled);
                }
            });
            view.0.handlers.borrow_mut().push(handler);
        } else {
            dialog.add_buttons(buttons)?;
        }
        // SearchEntry consumes Escape before it reaches the dialog's key binding.
        let weak = dialog.downgrade();
        view.0.search.connect_stop_search(move |_| {
            if let Some(dialog) = weak.upgrade() { let _ = dialog.close(); }
        });
        let weak = dialog.downgrade();
        let handler = chooser.connect_item_activated(move |_| {
            let Some(dialog) = weak.upgrade() else { return };
            let action = dialog.window().get_default_widget().map(|w| w.widget_state()).or_else(|| {
                [ResponseId::ACCEPT, ResponseId::OK, ResponseId::YES, ResponseId::APPLY]
                    .into_iter().find_map(|id| dialog.get_widget_for_response(id)).map(|w| w.widget_state())
            });
            if let Some(button) = action.filter(WidgetState::is_effectively_sensitive) {
                if let Some(id) = dialog.get_response_for_widget(&button) {
                    let _ = dialog.response(id);
                } else {
                    let _ = button.activate();
                }
            }
        });
        view.0.handlers.borrow_mut().push(handler);
        Ok(Self(Rc::new(DialogInner { dialog, view })))
    }

    /// Show the native picker, returning the selected URIs on Open and
    /// an empty list on dismissal. For custom responses use `dialog().run_default()`.
    pub fn choose(&self) -> Result<Vec<String>, ToolkitError> {
        let window = self.window();
        window.set_focus(Some(&OwnedWidget::new(self.0.view.search_entry())))?;
        let response = self.0.dialog.run_default()?;
        if !window.widget().is_destroyed() { window.widget().hide()?; }
        Ok(if matches!(response, ResponseId::ACCEPT | ResponseId::OK | ResponseId::YES | ResponseId::APPLY) {
            self.selected_uris()
        } else { Vec::new() })
    }

    pub fn chooser_widget(&self) -> RecentChooserWidget { self.0.view.clone() }
    /// Choose local PNG and JPEG previews or file-type icons, before showing
    /// the dialog or while it is open. The current selection is preserved.
    pub fn set_show_thumbnails(&self, show: bool) { self.0.view.set_show_thumbnails(show); }
    /// Whether thumbnail previews are enabled. Defaults to true.
    pub fn show_thumbnails(&self) -> bool { self.0.view.show_thumbnails() }
    /// Switch previews on or off and return the new setting.
    pub fn toggle_thumbnails(&self) -> bool { self.0.view.toggle_thumbnails() }
    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn window(&self) -> Window { self.0.dialog.window() }
}

type NsMap = BTreeMap<String, String>;
fn ns_map(n: &crate::xml::Node, p: &NsMap) -> NsMap {
    let mut m = p.clone();
    for (k, v) in &n.attributes {
        if k == "xmlns" { m.insert(String::new(), v.clone()); }
        else if let Some(pf) = k.strip_prefix("xmlns:") { m.insert(pf.to_owned(), v.clone()); }
    }
    m
}
fn qname<'a>(n: &'a crate::xml::Node, ns: &'a NsMap) -> Result<(&'a str, &'a str), ToolkitError> {
    match n.name.split_once(':') {
        Some((p, l)) => Ok((ns.get(p).ok_or_else(|| err_bm("unbound namespace prefix"))?, l)),
        None => Ok((ns.get("").map_or("", String::as_str), n.name.as_str())),
    }
}
fn req_attr<'a>(n: &'a crate::xml::Node, k: &str) -> Result<&'a str, ToolkitError> {
    n.attributes.get(k).map(String::as_str).ok_or_else(|| err_bm("missing bookmark attribute"))
}

fn parse_xbel(xml: &str) -> Result<Vec<RecentInfo>, ToolkitError> {
    let doc = crate::xml::Xml::parse_namespaced(xml).map_err(|e| err_st(ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("recent storage: xml: {:?}", format!("{e:?}")))))?;
    let root = &doc.nodes[doc.root];
    let ns = ns_map(root, &NsMap::new());
    if qname(root, &ns)? != ("", "xbel") || root.attributes.get("version").is_some_and(|v| v != "1.0") {
        return Err(err_bm("expected XBEL1.0 root"));
    }
    let (mut items, mut uris, now) = (Vec::new(), BTreeSet::new(), unix_now());
    for &ci in &root.children {
        let n = &doc.nodes[ci];
        let cns = ns_map(n, &ns);
        if qname(n, &cns)? != ("", "bookmark") { continue; }
        let uri = req_attr(n, "href")?.to_owned();
        if !uris.insert(uri.clone()) { return Err(err_dup()); }
        let ts = |k| -> Result<i64, ToolkitError> { Ok(n.attributes.get(k).map(|v| parse_iso(v)).transpose()?.unwrap_or(now)) };
        let mut m = RecentMetadata {
            uri, display_name: None, description: None, mime_type: None,
            added: ts("added")?, modified: ts("modified")?, visited: ts("visited")?,
            applications: Vec::new(), groups: Vec::new(), is_private: false,
        };
        read_bm(&doc, ci, &cns, &mut m, false)?;
        let mut info = RecentInfo::new(&m)?;
        let (mut tmpls, mut unavail) = (BTreeMap::new(), BTreeSet::new());
        let md = Arc::make_mut(&mut info.metadata);
        for a in &mut md.applications {
            let t = bm_unquote(&a.command)?;
            let (exp, ok) = expand_reg(&a.name, &t, &md.uri, a.count, a.stamp)?;
            if !ok { unavail.insert(a.name.clone()); }
            a.command = exp.command;
            tmpls.insert(a.name.clone(), t);
        }
        info.templates = Arc::new(tmpls); info.unavailable = Arc::new(unavail);
        items.push(info);
    }
    Ok(items)
}

fn read_bm(doc: &crate::xml::Xml, parent: usize, ns: &NsMap, m: &mut RecentMetadata, desktop: bool) -> Result<(), ToolkitError> {
    for &i in &doc.nodes[parent].children {
        let n = &doc.nodes[i];
        let ns = ns_map(n, ns);
        match qname(n, &ns)? {
            ("", "title") if !desktop => m.display_name = Some(n.text.clone()),
            ("", "desc") if !desktop => m.description = Some(n.text.clone()),
            ("", "info") if !desktop => read_bm(doc, i, &ns, m, false)?,
            ("", "metadata") if n.attributes.get("owner").is_some_and(|o| o == META_OWNER) => read_bm(doc, i, &ns, m, true)?,
            (MIME_NS, "mime-type") if desktop => m.mime_type = Some(req_attr(n, "type")?.to_owned()),
            (BOOKMARK_NS, "private") if desktop => m.is_private = true,
            (BOOKMARK_NS, "applications" | "groups") if desktop => read_bm(doc, i, &ns, m, true)?,
            (BOOKMARK_NS, "group") if desktop => if !m.groups.contains(&n.text) { m.groups.push(n.text.clone()); },
            (BOOKMARK_NS, "application") if desktop => {
                let name = req_attr(n, "name")?.to_owned();
                if m.applications.iter().any(|a| a.name == name) { return Err(err_dup()); }
                let command = req_attr(n, "exec")?.to_owned();
                let count = n.attributes.get("count").map(|v| v.parse::<u32>().map_err(|_| err_bm("invalid application count"))).transpose()?.unwrap_or(1);
                let stamp = if let Some(v) = n.attributes.get("modified") { parse_iso(v)? }
                else { n.attributes.get("timestamp").map(|v| v.parse::<i64>().map_err(|_| err_bm("invalid application timestamp"))).transpose()?.unwrap_or(-1) };
                m.applications.push(RecentApplication { name, command, count, stamp });
            }
            _ => {}
        }
    }
    Ok(())
}

fn encode_xbel(items: &[RecentInfo]) -> Result<String, ToolkitError> {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\" xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\" xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\">\n");
    for info in items {
        let m = info.metadata(); validate_metadata(m)?;
        o.push_str("  <bookmark href=\""); xml_esc(&mut o, &m.uri)?;
        for (k, s) in [("added", m.added), ("modified", m.modified), ("visited", m.visited)] {
            if s != -1 { o.push_str(&format!("\" {k}=\"{}", fmt_iso(s)?)); }
        }
        o.push_str("\">\n");
        for (tag, val) in [("title", m.display_name.as_deref()), ("desc", m.description.as_deref())] {
            if let Some(t) = val { o.push_str(&format!("    <{tag}>")); xml_esc(&mut o, t)?; o.push_str(&format!("</{tag}>\n")); }
        }
        o.push_str("    <info><metadata owner=\"http://freedesktop.org\">\n");
        if let Some(mt) = &m.mime_type { o.push_str("      <mime:mime-type type=\""); xml_esc(&mut o, mt)?; o.push_str("\"/>\n"); }
        if m.is_private { o.push_str("      <bookmark:private/>\n"); }
        if !m.groups.is_empty() {
            o.push_str("      <bookmark:groups>\n");
            for g in &m.groups { o.push_str("        <bookmark:group>"); xml_esc(&mut o, g)?; o.push_str("</bookmark:group>\n"); }
            o.push_str("      </bookmark:groups>\n");
        }
        if !m.applications.is_empty() {
            o.push_str("      <bookmark:applications>\n");
            for a in &m.applications {
                o.push_str("        <bookmark:application name=\""); xml_esc(&mut o, &a.name)?; o.push_str("\" exec=\"");
                let tmpl = info.templates.get(&a.name).cloned().unwrap_or_else(|| a.command.replace('%', "%%"));
                xml_esc(&mut o, &format!("'{}'", tmpl.replace('\'', "'\\''")))?;
                o.push_str(&format!("\" count=\"{}\"", a.count));
                if a.stamp != -1 { o.push_str(&format!(" modified=\"{}\"", fmt_iso(a.stamp)?)); }
                o.push_str("/>\n");
            }
            o.push_str("      </bookmark:applications>\n");
        }
        o.push_str("    </metadata></info>\n  </bookmark>\n");
    }
    o.push_str("</xbel>\n");
    Ok(o)
}

fn xml_esc(o: &mut String, t: &str) -> Result<(), ToolkitError> {
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"), '<' => o.push_str("&lt;"), '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"), '\'' => o.push_str("&apos;"),
            '\n' => o.push_str("&#10;"), '\r' => o.push_str("&#13;"), '\t' => o.push_str("&#9;"),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => return Err(err_bm("invalid XML character")),
            c => o.push(c),
        }
    }
    Ok(())
}

fn parse_iso(t: &str) -> Result<i64, ToolkitError> {
    let b = t.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return Err(err_bm("invalid ISO8601 timestamp"));
    }
    let num = |s: usize, e: usize| -> Result<i64, ToolkitError> {
        let d = b.get(s..e).ok_or_else(|| err_bm("short timestamp"))?;
        if !d.iter().all(u8::is_ascii_digit) { return Err(err_bm("invalid timestamp digits")); }
        Ok(d.iter().fold(0i64, |v, x| v * 10 + i64::from(x - b'0')))
    };
    let (y, mo, d, h, mi, s) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let maxd = match mo { 1|3|5|7|8|10|12 => 31, 4|6|9|11 => 30, 2 => if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) { 29 } else { 28 }, _ => 0 };
    if !(1..=9999).contains(&y) || d < 1 || d > maxd || h > 23 || mi > 59 || s > 59 { return Err(err_bm("timestamp outside Gregorian domain")); }
    let mut off = 19;
    if b.get(off) == Some(&b'.') {
        off += 1; let st = off;
        while b.get(off).is_some_and(u8::is_ascii_digit) { off += 1; }
        if st == off { return Err(err_bm("empty timestamp fraction")); }
    }
    let zone = match b.get(off) {
        Some(b'Z') if b.len() == off + 1 => 0,
        Some(sg @ (b'+' | b'-')) if b.len() == off + 6 && b[off + 3] == b':' => {
            let (zh, zm) = (num(off + 1, off + 3)?, num(off + 4, off + 6)?);
            if zh > 23 || zm > 59 { return Err(err_bm("invalid timestamp zone")); }
            (zh * 3600 + zm * 60) * if *sg == b'-' { -1 } else { 1 }
        }
        _ => return Err(err_bm("timestamp requires explicit UTC offset")),
    };
    let yr = y - i64::from(mo <= 2);
    let era = yr.div_euclid(400);
    let yoe = yr - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Ok(days * 86_400 + h * 3600 + mi * 60 + s - zone)
}

fn fmt_iso(stamp: i64) -> Result<String, ToolkitError> {
    let z = stamp.div_euclid(86_400).checked_add(719_468).ok_or_else(|| err_bm("timestamp overflow"))?;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, mo) = (doy - (153 * mp + 2) / 5 + 1, mp + if mp < 10 { 3 } else { -9 });
    let y = yoe + era * 400 + i64::from(mo <= 2);
    if !(1..=9999).contains(&y) { return Err(err_bm("timestamp outside supported years")); }
    let s = stamp.rem_euclid(86_400);
    Ok(format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60))
}

fn bm_unquote(t: &str) -> Result<String, ToolkitError> {
    let (mut o, mut q, mut cs) = (String::new(), None, t.chars());
    while let Some(c) = cs.next() {
        match (q, c) {
            (Some('\''), '\'') | (Some('"'), '"') => q = None,
            (Some('"'), '\\') => {
                let n = cs.next().ok_or_else(|| err_bm("unterminated command escape"))?;
                if matches!(n, '$' | '`' | '"' | '\\') { o.push(n); } else if n != '\n' { o.push('\\'); o.push(n); }
            }
            (None, '\'' | '"') => q = Some(c),
            (None, '\\') => { let n = cs.next().ok_or_else(|| err_bm("unterminated command escape"))?; if n != '\n' { o.push(n); } }
            (_, c) => o.push(c),
        }
    }
    if q.is_some() { Err(err_bm("unterminated command quote")) } else { Ok(o) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecentStorageOperation { Read, Write }

#[derive(Clone, Debug)]
pub struct RecentStorageOutcome { #[allow(dead_code)] pub operation: RecentStorageOperation, pub contents: Option<Arc<str>> }

struct StorageComp { result: Option<Result<RecentStorageOutcome, ToolkitError>>, waker: Option<Waker> }
struct StorageInner { filename: PathBuf, busy: Arc<AtomicBool> }

#[derive(Clone)]
pub struct RecentStorage(Rc<StorageInner>);
pub struct RecentStorageFuture { completion: Arc<Mutex<StorageComp>> }
impl Future for RecentStorageFuture {
    type Output = Result<RecentStorageOutcome, ToolkitError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut c = self.completion.lock().unwrap_or_else(PoisonError::into_inner);
        match c.result.clone() { Some(r) => Poll::Ready(r), None => { c.waker = Some(cx.waker().clone()); Poll::Pending } }
    }
}

struct BusyGuard(Arc<AtomicBool>);
impl Drop for BusyGuard { fn drop(&mut self) { self.0.store(false, AtomicOrd::Release); } }

impl RecentStorage {
    pub fn new(filename: PathBuf) -> Result<Self, ToolkitError> {
        if filename.as_os_str().is_empty() { return Err(err_m(ErrorKind::InvalidArgument, "empty filename")); }
        Ok(Self(Rc::new(StorageInner { filename, busy: Arc::new(AtomicBool::new(false)) })))
    }
    pub fn filename(&self) -> &Path { &self.0.filename }
    pub fn is_busy(&self) -> bool { self.0.busy.load(AtomicOrd::Acquire) }
    pub fn read(&self) -> Result<RecentStorageFuture, ToolkitError> { self.submit(None) }
    pub fn write(&self, contents: Arc<str>) -> Result<RecentStorageFuture, ToolkitError> {
        if contents.len() > MAX_FILE_BYTES { return Err(err_m(ErrorKind::InvalidArgument, "file byte capacity")); }
        self.submit(Some(contents))
    }
    fn submit(&self, contents: Option<Arc<str>>) -> Result<RecentStorageFuture, ToolkitError> {
        if self.0.busy.compare_exchange(false, true, AtomicOrd::AcqRel, AtomicOrd::Acquire).is_err() {
            return Err(err_m(ErrorKind::Busy, "recent storage: busy"));
        }
        let guard = BusyGuard(self.0.busy.clone());
        let comp = Arc::new(Mutex::new(StorageComp { result: None, waker: None }));
        let (out, path) = (comp.clone(), self.0.filename.clone());
        crate::concurrency::submit_io(move || {
            let res = std::panic::catch_unwind(|| file_op(&path, contents))
                .unwrap_or(Err(err_m(ErrorKind::InvalidArgument, "recent storage: worker panicked")));
            let waker = { let mut c = out.lock().unwrap_or_else(PoisonError::into_inner); c.result = Some(res); c.waker.take() };
            drop(guard);
            if let Some(w) = waker { w.wake(); }
        }).map_err(|_| err_m(ErrorKind::Io, "recent storage: io pool"))?;
        Ok(RecentStorageFuture { completion: comp })
    }
}

fn file_op(path: &Path, contents: Option<Arc<str>>) -> Result<RecentStorageOutcome, ToolkitError> {
    use std::io::{Read, Write};
    if let Some(contents) = contents {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(err_io)?;
        let mut tmp_name = path.file_name().ok_or_else(|| err_m(ErrorKind::InvalidArgument, "filename has no leaf"))?.to_os_string();
        tmp_name.push(format!(".hex-{}-{:?}.tmp", std::process::id(), std::thread::current().id()));
        let tmp = parent.join(tmp_name);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; opts.mode(0o600); }
        struct Clean(Option<PathBuf>);
        impl Drop for Clean { fn drop(&mut self) { if let Some(p) = &self.0 { let _ = std::fs::remove_file(p); } } }
        let mut f = opts.open(&tmp).map_err(err_io)?;
        let mut clean = Clean(Some(tmp.clone()));
        f.write_all(contents.as_bytes()).map_err(err_io)?;
        f.sync_all().map_err(err_io)?;
        drop(f);
        std::fs::rename(&tmp, path).map_err(err_io)?;
        clean.0.take();
        Ok(RecentStorageOutcome { operation: RecentStorageOperation::Write, contents: Some(contents) })
    } else {
        let f = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RecentStorageOutcome { operation: RecentStorageOperation::Read, contents: None }),
            Err(e) => return Err(err_io(e)),
        };
        if !f.metadata().map_err(err_io)?.is_file() { return Err(err_m(ErrorKind::InvalidArgument, "not a regular file")); }
        let mut bytes = Vec::new();
        f.take((MAX_FILE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(err_io)?;
        if bytes.len() > MAX_FILE_BYTES { return Err(err_m(ErrorKind::InvalidArgument, "file byte capacity")); }
        let txt = String::from_utf8(bytes).map_err(|_| err_m(ErrorKind::InvalidArgument, "bookmark file is not UTF8"))?;
        Ok(RecentStorageOutcome { operation: RecentStorageOperation::Read, contents: Some(Arc::from(txt)) })
    }
}

struct ManagerServices {
    storage: RecentStorage, main_loop: WeakMainLoop, settings: Option<Settings>,
    monitor: Cell<Option<MainSourceId>>, timeout: Cell<Option<MainSourceId>>,
    change_age: Cell<usize>, dirty: Cell<bool>, running: Cell<bool>, again: Cell<bool>,
    observed: RefCell<Option<Arc<str>>>, pending_external: RefCell<Option<Option<Arc<str>>>>,
}
impl Drop for ManagerServices {
    fn drop(&mut self) {
        if let Some(ml) = self.main_loop.upgrade() {
            for s in [self.monitor.take(), self.timeout.take()].into_iter().flatten() { ml.source_remove(s); }
        }
    }
}
struct ChangedRun { svc: Rc<ManagerServices>, mgr: WeakRecentManager }
impl Drop for ChangedRun {
    fn drop(&mut self) {
        self.svc.running.set(false);
        if self.svc.again.replace(false) && let Some(m) = self.mgr.upgrade() { let _ = m.queue_changed(); }
    }
}

fn setting_bool(s: Option<&Settings>, k: &str, fb: bool) -> bool {
    match s.and_then(|s| s.get(k).ok()) { Some(SettingValue::Boolean(v)) => v, _ => fb }
}
fn setting_int(s: Option<&Settings>, k: &str, fb: i64) -> i64 {
    match s.and_then(|s| s.get(k).ok()) { Some(SettingValue::Integer(v)) => v, _ => fb }
}

struct EnvInner { main_loop: MainLoop, settings: Option<Settings>, filename: PathBuf, manager: RefCell<Option<RecentManager>>, opening: Cell<bool> }

#[derive(Clone)]
pub struct RecentEnvironment(Rc<EnvInner>);
impl RecentEnvironment {
    pub fn new(main_loop: MainLoop, settings: Option<Settings>, filename: Option<PathBuf>) -> Result<Self, ToolkitError> {
        let filename = match filename {
            Some(f) => f,
            None => std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).map(|p| p.join(".local/share")))
                .ok_or_else(|| err_bm("no absolute user data directory"))?.join("recently-used.xbel"),
        };
        if filename.as_os_str().is_empty() { return Err(err_bm("empty default filename")); }
        Ok(Self(Rc::new(EnvInner { main_loop, settings, filename, manager: RefCell::new(None), opening: Cell::new(false) })))
    }
    pub async fn get_default(&self) -> Result<RecentManager, ToolkitError> {
        if let Some(m) = self.0.manager.borrow().clone() { return Ok(m); }
        if self.0.opening.replace(true) { return Err(err_st(err_m(ErrorKind::Busy, "recent storage: busy"))); }
        struct Open<'a>(&'a Cell<bool>);
        impl Drop for Open<'_> { fn drop(&mut self) { self.0.set(false); } }
        let _g = Open(&self.0.opening);
        let m = RecentManager::open(self.0.filename.clone(), &self.0.main_loop, self.0.settings.clone()).await?;
        self.0.manager.replace(Some(m.clone()));
        Ok(m)
    }
}
