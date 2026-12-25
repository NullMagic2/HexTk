//! Module: hex_toolkit.im_context
//! Purpose: Dispatch owned input-method classes, compose/dead-key/hex input, and entry bindings.

use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_SHIFT};
use crate::entry::{Entry, EntryInputHints, EntryInputPolicyChangeKind, EntryInputPurpose, WeakEntry};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, ControllerError, ControllerInputMethod, EventControllerKey};
use crate::gdk_device::GdkDeviceWindow;
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::geometry::GdkRectangle;
use crate::keysym::{KEYVAL_VOID_SYMBOL, keyval_from_name, keyval_name, keyval_to_unicode};
use crate::signal::{HandlerId, Signal};
use crate::text_attributes::{TextAttributeKey, TextTagStyle, TextUnderline};
use crate::unicode_normalization::{NormalizationForm, normalize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

mod compose_data;

pub type ImError = ToolkitError;

fn err(kind: ErrorKind, msg: &'static str) -> ImError { ToolkitError::new(ErrorDomain::Input, kind, msg) }
fn invalid_text() -> ImError { err(ErrorKind::InvalidText, "im: invalid text") }
fn invalid_cursor() -> ImError { err(ErrorKind::InvalidArgument, "im: invalid cursor") }
fn invalid_rect() -> ImError { err(ErrorKind::InvalidGeometry, "im: invalid rectangle") }
fn source(error: impl std::fmt::Debug) -> ImError {
    ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("im: source: {:?}", format!("{error:?}")))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImPreedit { pub text: String, pub cursor_characters: usize, pub attributes: Vec<ImPreeditAttribute> }
#[derive(Clone, Debug, PartialEq)]
pub struct ImPreeditAttribute { pub start_byte: usize, pub end_byte: usize, pub style: TextTagStyle }
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ImSurrounding { pub text: String, pub cursor_bytes: usize }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImDeleteSurrounding { pub offset_characters: i32, pub count_characters: i32 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImProperty { InputPurpose(EntryInputPurpose), InputHints(EntryInputHints) }
#[derive(Clone, Debug)]
pub struct ImNativeCursorLocation {
    pub client: GdkDeviceWindow, pub logical: GdkRectangle,
    pub physical_root: GdkRectangle, pub scale: crate::scaling::ScaleFactor,
}

pub trait ImContextClass {
    fn set_client_window(&self, _context: &ImContext, _window: Option<&GdkDeviceWindow>) -> Result<(), ImError> { Ok(()) }
    fn get_preedit_string(&self, _context: &ImContext) -> Result<ImPreedit, ImError> { Ok(ImPreedit::default()) }
    fn filter_keypress(&self, _context: &ImContext, _event: &GdkEvent) -> Result<bool, ImError> { Ok(false) }
    fn focus_in(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn focus_out(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn reset(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn set_cursor_location(&self, _context: &ImContext, _rectangle: GdkRectangle) -> Result<(), ImError> { Ok(()) }
    fn set_use_preedit(&self, _context: &ImContext, _enabled: bool) -> Result<(), ImError> { Ok(()) }
    fn set_surrounding(&self, context: &ImContext, text: &str, cursor_bytes: usize) -> Result<(), ImError> {
        context.set_surrounding_default(text, cursor_bytes)
    }
    fn get_surrounding(&self, context: &ImContext) -> Result<Option<ImSurrounding>, ImError> {
        context.get_surrounding_default()
    }
    fn commit(&self, _context: &ImContext, _text: &str) -> Result<(), ImError> { Ok(()) }
    fn preedit_start(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn preedit_end(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn preedit_changed(&self, _context: &ImContext) -> Result<(), ImError> { Ok(()) }
    fn retrieve_surrounding(&self, _context: &ImContext) -> Result<bool, ImError> { Ok(false) }
    fn delete_surrounding(&self, _context: &ImContext, _request: ImDeleteSurrounding) -> Result<bool, ImError> { Ok(false) }
}

struct DefaultImClass;
impl ImContextClass for DefaultImClass {}

#[derive(Clone, Copy)]
enum PreeditSignal { Start, End, Changed }

#[doc(hidden)]
pub struct Inner {
    class: Rc<dyn ImContextClass>, multicontext: RefCell<Weak<MultiImClass>>,
    purpose: Cell<EntryInputPurpose>, hints: Cell<EntryInputHints>,
    surrounding: RefCell<Option<ImSurrounding>>, client_window: RefCell<Option<GdkDeviceWindow>>,
    cursor_location: Cell<Option<GdkRectangle>>, location_epoch: Cell<crate::identity::OwnerId>,
    commit: Signal<String>, preedit_start: Signal<()>, preedit_end: Signal<()>, preedit_changed: Signal<()>,
    retrieve: Signal<(), bool>, delete: Signal<ImDeleteSurrounding, bool>, properties: Signal<ImProperty>,
    error: RefCell<Option<ImError>>,
}

#[derive(Clone)] pub struct ImContext(Rc<Inner>);
crate::impl_rc_handle!(ImContext => Inner);
pub(crate) type WeakImContext = crate::handle::WeakHandle<ImContext>;

impl ImContext {
    pub(crate) fn as_multicontext(&self) -> Option<ImMulticontext> {
        Some(ImMulticontext { context: self.clone(), class: self.0.multicontext.borrow().upgrade()? })
    }
    pub(crate) fn shares_context_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn new() -> Self { Self::with_class(Rc::new(DefaultImClass)) }
    pub fn with_class(class: Rc<dyn ImContextClass>) -> Self {
        Self(Rc::new(Inner {
            class, multicontext: RefCell::new(Weak::new()),
            purpose: Cell::new(EntryInputPurpose::FreeForm), hints: Cell::new(EntryInputHints::default()),
            surrounding: RefCell::new(None), client_window: RefCell::new(None),
            cursor_location: Cell::new(None), location_epoch: Cell::new(crate::identity::OwnerId::new()),
            commit: Signal::new(), preedit_start: Signal::new(), preedit_end: Signal::new(),
            preedit_changed: Signal::new(), retrieve: Signal::new(), delete: Signal::new(),
            properties: Signal::new(), error: RefCell::new(None),
        }))
    }
    pub fn downgrade(&self) -> WeakImContext { crate::handle::RcHandle::downgrade(self) }
    fn class(&self) -> Rc<dyn ImContextClass> { self.0.class.clone() }
    fn record(&self, result: Result<(), ImError>) { if let Err(e) = result { self.0.error.replace(Some(e)); } }

    pub fn set_client_window(&self, window: Option<&GdkDeviceWindow>) -> Result<(), ImError> {
        if self.0.client_window.borrow().as_ref() != window {
            self.0.client_window.replace(window.cloned());
            self.0.location_epoch.set(crate::identity::OwnerId::new());
        }
        self.class().set_client_window(self, window)
    }

    pub(crate) fn get_preedit_string(&self) -> Result<ImPreedit, ImError> {
        let preedit = self.class().get_preedit_string(self)?;
        validate_text(&preedit.text)?;
        if preedit.cursor_characters > preedit.text.chars().count() {
            return Err(invalid_cursor());
        }
        if preedit.attributes.iter().any(|a| {
            a.start_byte > a.end_byte || !preedit.text.is_char_boundary(a.start_byte) || !preedit.text.is_char_boundary(a.end_byte)
        }) {
            return Err(invalid_text());
        }
        Ok(preedit)
    }

    pub fn filter_keypress(&self, event: &GdkEvent) -> Result<bool, ImError> { self.class().filter_keypress(self, event) }
    pub fn focus_in(&self) -> Result<(), ImError> { self.class().focus_in(self) }
    pub fn focus_out(&self) -> Result<(), ImError> { self.class().focus_out(self) }
    pub fn reset(&self) -> Result<(), ImError> { self.class().reset(self) }

    pub fn set_cursor_location(&self, rectangle: GdkRectangle) -> Result<(), ImError> {
        if self.0.cursor_location.replace(Some(rectangle)) != Some(rectangle) {
            self.0.location_epoch.set(crate::identity::OwnerId::new());
        }
        self.class().set_cursor_location(self, rectangle)
    }

    pub async fn native_cursor_location(&self) -> Result<Option<ImNativeCursorLocation>, ImError> {
        let (Some(client), Some(logical)) = (self.0.client_window.borrow().clone(), self.0.cursor_location.get()) else {
            return Ok(None);
        };
        let window = client.display().native_display()
            .and_then(|d| d.native_window_registry())
            .and_then(|w| u32::try_from(client.native_id()).ok().and_then(|id| w.lookup_native_window(id)))
            .filter(|w| !w.is_destroyed());
        let Some(window) = window else { return Ok(None) };
        if logical.width < 0 || logical.height < 0 { return Err(invalid_rect()); }
        let (epoch, scale) = (self.0.location_epoch.get(), window.get_scale_factor());
        let origin = window.get_origin().await;
        if self.0.location_epoch.get() != epoch || window.is_destroyed() || window.get_scale_factor() != scale {
            return Err(err(ErrorKind::Stale, "im: stale location"));
        }
        let origin = origin.map_err(source)?;
        let edge = |v: i64| scale.snap_edge(v).map_err(|_| invalid_rect());
        let (x, y) = (edge(i64::from(logical.x))?, edge(i64::from(logical.y))?);
        let width = edge(i64::from(logical.x) + i64::from(logical.width))? - x;
        let height = edge(i64::from(logical.y) + i64::from(logical.height))? - y;
        let int = |v| i32::try_from(v).map_err(|_| invalid_rect());
        Ok(Some(ImNativeCursorLocation {
            client, logical, scale,
            physical_root: GdkRectangle {
                x: int(i64::from(origin.native_x) + x)?,
                y: int(i64::from(origin.native_y) + y)?,
                width: int(width)?,
                height: int(height)?,
            },
        }))
    }

    pub(crate) fn set_use_preedit(&self, enabled: bool) -> Result<(), ImError> {
        self.class().set_use_preedit(self, enabled)
    }

    pub(crate) fn set_surrounding(&self, text: &str, byte_length: i32, cursor_bytes: i32) -> Result<(), ImError> {
        let len = usize::try_from(byte_length).unwrap_or_else(|_| text.find('\0').unwrap_or(text.len()));
        let text = text.get(..len).ok_or_else(invalid_text)?;
        let cursor = usize::try_from(cursor_bytes).map_err(|_| invalid_cursor())?;
        validate_surrounding(text, cursor)?;
        self.class().set_surrounding(self, text, cursor)
    }

    pub(crate) fn set_surrounding_default(&self, text: &str, cursor_bytes: usize) -> Result<(), ImError> {
        validate_surrounding(text, cursor_bytes)?;
        if let Some(s) = self.0.surrounding.borrow_mut().as_mut() {
            *s = ImSurrounding { text: text.to_owned(), cursor_bytes };
        }
        Ok(())
    }

    pub(crate) fn get_surrounding(&self) -> Result<Option<ImSurrounding>, ImError> {
        let s = self.class().get_surrounding(self)?;
        if let Some(v) = &s { validate_surrounding(&v.text, v.cursor_bytes)?; }
        Ok(s)
    }

    pub(crate) fn get_surrounding_default(&self) -> Result<Option<ImSurrounding>, ImError> {
        let owner = self.0.surrounding.borrow().is_none();
        if owner { self.0.surrounding.replace(Some(ImSurrounding::default())); }
        let retrieved = self.retrieve_surrounding();
        let surrounding = if owner { self.0.surrounding.take() } else { self.0.surrounding.borrow().clone() };
        Ok(if retrieved? { surrounding } else { None })
    }

    pub(crate) fn retrieve_surrounding(&self) -> Result<bool, ImError> {
        if self.0.retrieve.emit_handled(&()).is_some() { return Ok(true); }
        self.class().retrieve_surrounding(self)
    }

    pub(crate) fn delete_surrounding(&self, offset_characters: i32, count_characters: i32) -> Result<bool, ImError> {
        let req = ImDeleteSurrounding { offset_characters, count_characters };
        if self.0.delete.emit_handled(&req).is_some() { return Ok(true); }
        self.class().delete_surrounding(self, req)
    }

    pub(crate) fn emit_commit(&self, text: &str) -> Result<(), ImError> {
        validate_text(text)?;
        let owned = text.to_owned();
        self.0.commit.emit(&owned);
        self.class().commit(self, &owned)
    }

    fn emit_preedit(&self, kind: PreeditSignal) -> Result<(), ImError> {
        let class = self.class();
        match kind {
            PreeditSignal::Start => { self.0.preedit_start.emit(&()); class.preedit_start(self) }
            PreeditSignal::End => { self.0.preedit_end.emit(&()); class.preedit_end(self) }
            PreeditSignal::Changed => { self.0.preedit_changed.emit(&()); class.preedit_changed(self) }
        }
    }

    pub fn property(&self, name: &str) -> Result<ImProperty, ImError> {
        match name {
            "input-purpose" => Ok(ImProperty::InputPurpose(self.0.purpose.get())),
            "input-hints" => Ok(ImProperty::InputHints(self.0.hints.get())),
            _ => Err(invalid_text()),
        }
    }

    pub fn set_property(&self, property: ImProperty) {
        let changed = match property {
            ImProperty::InputPurpose(v) => self.0.purpose.replace(v) != v,
            ImProperty::InputHints(v) => self.0.hints.replace(v) != v,
        };
        if changed { self.0.properties.emit(&property); }
    }

    pub fn connect_commit(&self, callback: impl Fn(&String) + 'static) -> HandlerId { self.0.commit.connect(callback) }
    pub(crate) fn connect_preedit_start(&self, callback: impl Fn(&()) + 'static) -> HandlerId { self.0.preedit_start.connect(callback) }
    pub(crate) fn connect_preedit_end(&self, callback: impl Fn(&()) + 'static) -> HandlerId { self.0.preedit_end.connect(callback) }
    pub(crate) fn connect_preedit_changed(&self, callback: impl Fn(&()) + 'static) -> HandlerId { self.0.preedit_changed.connect(callback) }
    pub(crate) fn connect_retrieve_surrounding(&self, callback: impl Fn(&()) -> bool + 'static) -> HandlerId { self.0.retrieve.connect(callback) }

    crate::signal_methods! {
        pub connect_ret connect_delete_surrounding(&ImDeleteSurrounding, bool) => [0.delete];
        pub connect connect_property_changed(&ImProperty) => [0.properties];
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.commit.disconnect(id) || self.0.preedit_start.disconnect(id) || self.0.preedit_end.disconnect(id)
            || self.0.preedit_changed.disconnect(id) || self.0.retrieve.disconnect(id)
            || self.0.delete.disconnect(id) || self.0.properties.disconnect(id)
    }

    pub fn take_error(&self) -> Option<ImError> { self.0.error.borrow_mut().take() }

    pub(crate) fn bind_entry_guarded(&self, entry: &Entry, admission: Rc<dyn Fn() -> bool>) -> Result<ImEntryBinding, ImError> {
        ImEntryBinding::new(self, entry, admission)
    }
}

impl Default for ImContext { fn default() -> Self { Self::new() } }

impl ControllerInputMethod for ImContext {
    fn filter_keypress(&self, event: &GdkEvent) -> bool {
        ImContext::filter_keypress(self, event).unwrap_or_else(|e| { self.0.error.replace(Some(e)); false })
    }
    fn filter_keypress_result(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        ImContext::filter_keypress(self, event)
            .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("controller: input method: {e:?}")))
    }
    fn reset(&self) -> Result<(), ControllerError> {
        ImContext::reset(self)
            .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("controller: input method: {e:?}")))
    }
    fn as_im_context(&self) -> Option<ImContext> { Some(self.clone()) }
}

fn validate_text(text: &str) -> Result<(), ImError> {
    if text.contains('\0') { Err(invalid_text()) } else { Ok(()) }
}

fn validate_surrounding(text: &str, cursor_bytes: usize) -> Result<(), ImError> {
    validate_text(text)?;
    if !text.is_char_boundary(cursor_bytes) { Err(invalid_cursor()) } else { Ok(()) }
}

type Admission = Rc<dyn Fn() -> bool>;

fn editable_entry(admission: &Admission, entry: &WeakEntry) -> Option<Entry> {
    if !admission() { return None; }
    let entry = entry.upgrade()?;
    (!entry.widget().is_destroyed() && entry.editable().get_editable()).then_some(entry)
}

pub(crate) struct ImEntryBinding {
    context: ImContext,
    entry: WeakEntry,
    key: EventControllerKey,
    handlers: Vec<HandlerId>,
    key_handlers: Vec<HandlerId>,
    policy_handler: HandlerId,
}

impl ImEntryBinding {
    fn new(context: &ImContext, entry: &Entry, admission: Admission) -> Result<Self, ImError> {
        let key = EventControllerKey::new(&entry.widget()).map_err(source)?;
        key.controller().run_as_class_handler(ClassHandlerSlot::BeforeChainUp);
        key.set_im_context(Some(Rc::new(AdmittedInputMethod {
            context: context.clone(), entry: entry.downgrade(), admission: admission.clone(),
        }))).map_err(source)?;
        let mut handlers = Vec::new();
        let (weak, weak_ctx, guard) = (entry.downgrade(), context.downgrade(), admission.clone());
        handlers.push(context.connect_commit(move |text| {
            if let (Some(e), Some(ctx)) = (editable_entry(&guard, &weak), weak_ctx.upgrade()) {
                ctx.record(e.commit_input_method_text(text)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("im: entry commit: {e:?}"))));
            }
        }));
        let (weak, weak_ctx, guard) = (entry.downgrade(), context.downgrade(), admission.clone());
        handlers.push(context.connect_retrieve_surrounding(move |_| {
            if !guard() { return false; }
            let (Some(e), Some(ctx)) = (weak.upgrade(), weak_ctx.upgrade()) else { return false };
            if !e.get_visibility() || e.widget().is_destroyed() { return false; }
            let snap = e.editable().snapshot();
            if snap.cursor > snap.text.chars().count() { return false; }
            let cursor_bytes = snap.text.char_indices().nth(snap.cursor).map_or(snap.text.len(), |(i, _)| i);
            let res = ctx.set_surrounding(&snap.text, -1, cursor_bytes as i32);
            let ok = res.is_ok();
            ctx.record(res);
            ok
        }));
        let (weak, weak_ctx, guard) = (entry.downgrade(), context.downgrade(), admission.clone());
        handlers.push(context.connect_delete_surrounding(move |req| {
            if !guard() || req.count_characters < 0 { return false; }
            let (Some(e), Some(ctx)) = (weak.upgrade(), weak_ctx.upgrade()) else { return false };
            if e.widget().is_destroyed() { return false; }
            let model = e.editable();
            if !model.get_editable() { return true; }
            let Some(start) = model.snapshot().cursor.checked_add_signed(req.offset_characters as isize) else { return false };
            let Some(end) = start.checked_add(req.count_characters as usize) else { return false };
            let res = model.delete_text(start, Some(end)).map_err(source);
            let ok = res.is_ok();
            ctx.record(res);
            ok
        }));
        let mut key_handlers = Vec::new();
        for focus_in in [true, false] {
            let (weak, weak_entry, guard) = (context.downgrade(), entry.downgrade(), admission.clone());
            let cb = move |_: &()| {
                if let (Some(e), Some(ctx)) = (editable_entry(&guard, &weak_entry), weak.upgrade()) {
                    e.note_input_method_activity(&ctx);
                    ctx.record(if focus_in { ctx.focus_in() } else { ctx.focus_out() });
                }
            };
            key_handlers.push(if focus_in { key.connect_focus_in(cb) } else { key.connect_focus_out(cb) });
        }
        let (weak_entry, weak_ctx, guard) = (entry.downgrade(), context.downgrade(), admission.clone());
        let policy_handler = entry.connect_input_policy_changed(move |ev| {
            if ev.kind == EntryInputPolicyChangeKind::CapsLockWarning || !guard() { return; }
            if let (Some(e), Some(ctx)) = (weak_entry.upgrade(), weak_ctx.upgrade()) {
                synchronize_policy(&ctx, &e);
            }
        });
        if admission() { synchronize_policy(context, entry); }
        Ok(Self { context: context.clone(), entry: entry.downgrade(), key, handlers, key_handlers, policy_handler })
    }

    pub fn context(&self) -> ImContext { self.context.clone() }
}

impl Drop for ImEntryBinding {
    fn drop(&mut self) {
        if let Some(e) = self.entry.upgrade() { e.disconnect_input_policy_changed(self.policy_handler); }
        for h in self.handlers.drain(..) { self.context.disconnect(h); }
        for h in self.key_handlers.drain(..) { self.key.disconnect(h); }
        let _ = self.key.set_im_context(None);
        let _ = self.key.controller().detach();
    }
}

fn synchronize_policy(context: &ImContext, entry: &Entry) {
    let policy = entry.input_policy_snapshot();
    context.set_property(ImProperty::InputPurpose(policy.purpose));
    context.set_property(ImProperty::InputHints(policy.hints));
}

struct AdmittedInputMethod { context: ImContext, entry: WeakEntry, admission: Admission }

impl ControllerInputMethod for AdmittedInputMethod {
    fn filter_keypress(&self, event: &GdkEvent) -> bool {
        self.filter_keypress_result(event).unwrap_or_else(|e| {
            if e.domain() == ErrorDomain::Input && e.detail().starts_with("im:") {
                self.context.0.error.replace(Some(e));
            }
            false
        })
    }
    fn filter_keypress_result(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(entry) = editable_entry(&self.admission, &self.entry) else { return Ok(false) };
        let filtered = ControllerInputMethod::filter_keypress_result(&self.context, event)?;
        if filtered { entry.note_input_method_activity(&self.context); }
        Ok(filtered)
    }
    fn reset(&self) -> Result<(), ControllerError> {
        if (self.admission)() { ControllerInputMethod::reset(&self.context)?; }
        Ok(())
    }
    fn as_im_context(&self) -> Option<ImContext> { (self.admission)().then(|| self.context.clone()) }
}

const MAX_IM_COMPOSE_KEYS: usize = 7;
const MAX_IM_COMPOSE_FILE_BYTES: usize = 2 * 1_048_576;
const MAX_IM_HEX_DIGITS: usize = 6;
const MAX_IM_COMPOSE_KEYSYM: u32 = 0xffff;
const IM_COMPOSE_MULTI_KEY: u32 = 0xff20;
const IM_KEY_BACKSPACE: u32 = 0xff08;
const IM_KEY_ESCAPE: u32 = 0xff1b;
const IM_DEAD_KEY_FIRST: u32 = 0xfe50;
const IM_DEAD_KEY_LAST: u32 = 0xfe8c;
const COMPOSE_SYSTEM_LOCALES: &[&str] = &["el_gr", "fi_fi", "pt_br"];
const MODIFIER_KEY_NAMES: &[&str] = &[
    "Shift_L", "Shift_R", "Control_L", "Control_R", "Caps_Lock", "Shift_Lock", "Meta_L", "Meta_R",
    "Alt_L", "Alt_R", "Super_L", "Super_R", "Hyper_L", "Hyper_R", "Mode_switch", "ISO_Level3_Shift",
    "ISO_Level3_Latch", "ISO_Level5_Shift", "ISO_Level5_Latch", "Overlay1_Enable", "Overlay2_Enable",
];

#[derive(Clone, Debug, Eq, PartialEq)]
struct ImComposeSequence { keys: Vec<u32>, text: String }

#[derive(Default)]
struct ComposeTables {
    tables: Vec<std::sync::Arc<Vec<ImComposeSequence>>>,
    files: Vec<PathBuf>,
}

#[derive(Clone, Default)]
pub struct ImComposeRegistry(std::sync::Arc<std::sync::RwLock<ComposeTables>>);

impl ImComposeRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn get_default() -> Self {
        static DEFAULT_COMPOSE_REGISTRY: std::sync::OnceLock<ImComposeRegistry> =
            std::sync::OnceLock::new();
        DEFAULT_COMPOSE_REGISTRY.get_or_init(Self::new).clone()
    }

    fn add_sequences(&self, sequences: &[ImComposeSequence]) -> Result<(), ImError> {
        if sequences.is_empty() { return Ok(()); }
        for (i, seq) in sequences.iter().enumerate() {
            if seq.keys.is_empty() || seq.keys.len() > MAX_IM_COMPOSE_KEYS || seq.keys.contains(&0)
                || (i > 0 && sequences[i - 1].keys >= seq.keys)
            {
                return Err(invalid_text());
            }
            validate_text(&seq.text)?;
        }
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .tables
            .push(std::sync::Arc::new(sequences.to_vec()));
        Ok(())
    }

    fn add_compose_file(&self, path: &Path) -> Result<(), ToolkitError> {
        if self
            .0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .files
            .iter()
            .any(|p| p == path)
        {
            return Ok(());
        }
        let text = read_compose_file(path)?;
        let sequences = parse_compose_text(&text, &path.display().to_string());
        if sequences.is_empty() {
            warn_compose(&format!("compose file {} does not include any keys besides keys in en-us compose file", path.display()));
            return Ok(());
        }
        self.add_sequences(&sequences)
            .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("im compose file: registry: {e:?}")))?;
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .files
            .push(path.to_owned());
        Ok(())
    }

    fn add_default_compose_file(&self) {
        if let Some(path) = default_compose_file() {
            if let Err(e) = self.add_compose_file(&path) { warn_compose(&e.to_string()); }
        }
    }

    fn lookup(&self, keys: &[u32]) -> Option<(bool, Option<String>)> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .tables
            .iter()
            .rev()
            .find_map(|table| {
                let (done, exact) = sorted_table_lookup(table, keys, |r| r.keys.as_slice())?;
                Some((done, exact.map(|r| r.text.clone())))
            })
    }
}

fn builtin_lookup(keys: &[u32]) -> Option<(bool, Option<String>)> {
    let (done, exact) = sorted_table_lookup(compose_data::BUILTIN_COMPOSE_SEQUENCES, keys, |r| r.0)?;
    Some((done, exact.map(|r| r.1.to_string())))
}

fn sorted_table_lookup<'a, T>(rows: &'a [T], keys: &[u32], row_keys: fn(&T) -> &[u32]) -> Option<(bool, Option<&'a T>)> {
    let start = rows.partition_point(|r| row_keys(r) < keys);
    let mut matching = rows[start..].iter().take_while(|r| row_keys(r).starts_with(keys));
    let first = matching.next()?;
    let exact = (row_keys(first).len() == keys.len()).then_some(first);
    Some((exact.is_some() && matching.next().is_none(), exact))
}

const IM_DEAD_KEY_MARKS: &[(&str, char, char, bool)] = &[
    ("dead_grave", '\u{300}', '`', false), ("dead_acute", '\u{301}', '\u{b4}', false),
    ("dead_circumflex", '\u{302}', '^', false), ("dead_tilde", '\u{303}', '~', false),
    ("dead_macron", '\u{304}', '\u{af}', false), ("dead_breve", '\u{306}', '\u{2d8}', false),
    ("dead_abovedot", '\u{307}', '\u{307}', true), ("dead_diaeresis", '\u{308}', '\u{a8}', false),
    ("dead_abovering", '\u{30a}', '\u{2da}', false), ("dead_hook", '\u{309}', '\u{2c0}', false),
    ("dead_doubleacute", '\u{30b}', '\u{2dd}', false), ("dead_caron", '\u{30c}', '\u{2c7}', false),
    ("dead_cedilla", '\u{327}', '\u{b8}', false), ("dead_ogonek", '\u{328}', '\u{2db}', false),
    ("dead_iota", '\u{345}', '\u{37a}', false), ("dead_voiced_sound", '\u{3099}', '\u{3099}', true),
    ("dead_semivoiced_sound", '\u{309a}', '\u{309a}', true), ("dead_belowdot", '\u{323}', '\u{323}', true),
    ("dead_horn", '\u{31b}', '\u{31b}', true), ("dead_stroke", '\u{335}', '\u{335}', true),
    ("dead_abovecomma", '\u{313}', '\u{2bc}', false), ("dead_abovereversedcomma", '\u{314}', '\u{2bd}', true),
    ("dead_doublegrave", '\u{30f}', '\u{30f}', true), ("dead_belowring", '\u{325}', '\u{2f3}', false),
    ("dead_belowmacron", '\u{331}', '\u{2cd}', false), ("dead_belowcircumflex", '\u{32d}', '\u{32d}', true),
    ("dead_belowtilde", '\u{330}', '\u{330}', true), ("dead_belowbreve", '\u{32e}', '\u{32e}', true),
    ("dead_belowdiaeresis", '\u{324}', '\u{324}', true), ("dead_invertedbreve", '\u{32f}', '\u{32f}', true),
    ("dead_belowcomma", '\u{326}', '\u{326}', true),
    ("dead_a", '\u{363}', '\u{363}', true), ("dead_A", '\u{363}', '\u{363}', true),
    ("dead_e", '\u{364}', '\u{364}', true), ("dead_E", '\u{364}', '\u{364}', true),
    ("dead_i", '\u{365}', '\u{365}', true), ("dead_I", '\u{365}', '\u{365}', true),
    ("dead_o", '\u{366}', '\u{366}', true), ("dead_O", '\u{366}', '\u{366}', true),
    ("dead_u", '\u{367}', '\u{367}', true), ("dead_U", '\u{367}', '\u{367}', true),
    ("dead_small_schwa", '\u{1dea}', '\u{1dea}', true), ("dead_capital_schwa", '\u{1dea}', '\u{1dea}', true),
];

fn is_dead_key(key: u32) -> bool { (IM_DEAD_KEY_FIRST..=IM_DEAD_KEY_LAST).contains(&key) }

fn dead_key_marks(key: u32) -> Option<(char, char, bool)> {
    if !is_dead_key(key) { return None; }
    IM_DEAD_KEY_MARKS.iter().find_map(|&(name, c, s, sp)| (keyval_from_name(name) == key).then_some((c, s, sp)))
}

fn append_dead_key_display(text: &mut String, key: u32) {
    if let Some((_, spacing, needs_space)) = dead_key_marks(key) {
        if needs_space { text.push(' '); }
        text.push(spacing);
    } else if let Some(v) = keyval_to_unicode(key).filter(|&v| v != '\0') {
        text.push(v);
    }
}

enum DeadKeyComposition { Unmatched, Pending, Commit(char) }

fn compose_dead_keys(keys: &[u32]) -> DeadKeyComposition {
    let count = keys.iter().take_while(|&&k| is_dead_key(k)).count();
    if count == 0 || count > 2 { return DeadKeyComposition::Unmatched; }
    if count == keys.len() { return DeadKeyComposition::Pending; }
    if count + 1 != keys.len() { return DeadKeyComposition::Unmatched; }
    let Some(base) = keyval_to_unicode(keys[count]).filter(|&v| v != '\0') else { return DeadKeyComposition::Unmatched };
    let mut marks = Vec::with_capacity(count);
    for &key in &keys[..count] {
        let Some((comb, _, _)) = dead_key_marks(key) else { return DeadKeyComposition::Unmatched };
        marks.push(if ('\u{390}'..='\u{3ff}').contains(&base) && comb == '\u{303}' { '\u{342}' } else { comb });
    }
    for attempt in 0..count {
        let text: String = std::iter::once(base).chain(marks.iter().copied()).collect();
        let norm = normalize(&text, NormalizationForm::Nfc);
        let mut chars = norm.chars();
        if let (Some(v), None) = (chars.next(), chars.next()) { return DeadKeyComposition::Commit(v); }
        if attempt + 1 < count { marks.reverse(); }
    }
    DeadKeyComposition::Unmatched
}

#[derive(Default)]
struct SimpleComposeState { keys: Vec<u32>, tentative: Option<(usize, String)>, hex: bool, compose: bool, modifiers_dropped: bool }
impl SimpleComposeState { fn active(&self) -> bool { self.hex || self.compose || self.tentative.is_some() } }
struct SimpleImClass { tables: ImComposeRegistry, state: RefCell<SimpleComposeState> }
fn simple_im_context(tables: ImComposeRegistry) -> ImContext {
    ImContext::with_class(Rc::new(SimpleImClass { tables, state: RefCell::new(SimpleComposeState::default()) }))
}
fn warn_compose(msg: &str) { use std::io::Write; let _ = writeln!(std::io::stderr().lock(), "Hex Toolkit compose: {msg}"); }

fn read_compose_file(path: &Path) -> Result<String, ToolkitError> {
    use std::io::Read;
    let io = |e| ToolkitError::message(ErrorDomain::Input, ErrorKind::Io, format!("im compose file: io (path={:?}, error={e:?})", path.to_owned()));
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(io)?.take(MAX_IM_COMPOSE_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() > MAX_IM_COMPOSE_FILE_BYTES {
        return Err(err(ErrorKind::Overflow, "im compose file: capacity"));
    }
    String::from_utf8(bytes).map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidText, format!("im compose file: encoding (path={:?}, error={e:?})", path.to_owned())))
}

fn parse_compose_text(text: &str, src: &str) -> Vec<ImComposeSequence> {
    let mut seqs: BTreeMap<Vec<u32>, String> = BTreeMap::new();
    for line in text.split('\n') {
        match compose_line(line) {
            Ok(Some((keys, val))) => { seqs.insert(keys, val); }
            Ok(None) => {}
            Err(msg) => warn_compose(&format!("{src}: {msg}: {line}")),
        }
    }
    seqs.retain(|k, v| k.iter().all(|&x| x <= MAX_IM_COMPOSE_KEYSYM) && !compose_duplicate(k, v));
    seqs.into_iter().map(|(keys, text)| ImComposeSequence { keys, text }).collect()
}

fn compose_duplicate(keys: &[u32], value: &str) -> bool {
    if let Some((true, exact)) = builtin_lookup(keys) { return exact.as_deref() == Some(value); }
    let mut buf = [0; 4];
    matches!(compose_dead_keys(keys), DeadKeyComposition::Commit(c) if c.encode_utf8(&mut buf) == value)
}

fn compose_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}')
}

fn compose_line(line: &str) -> Result<Option<(Vec<u32>, String)>, String> {
    if line.is_empty() || line.starts_with('#') || line.starts_with("include ") { return Ok(None); }
    let (seq, val) = line.split_once(':').ok_or_else(|| "No delimiter ':'".to_owned())?;
    Ok(Some((compose_keys(compose_strip(seq))?, compose_value(compose_strip(val))?)))
}

fn compose_keys(sequence: &str) -> Result<Vec<u32>, String> {
    let fmt_err = || "key sequence format is <a> <b>...".to_owned();
    let mut words = sequence.split('<');
    words.next();
    let mut keys = Vec::new();
    for word in words.filter(|w| !w.is_empty()) {
        let name = match word.find('>') { Some(end) if end > 0 => &word[..end], _ => return Err(fmt_err()) };
        let key = match name.strip_prefix('U').filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(d) => u32::from_str_radix(d, 16).unwrap_or(u32::MAX),
            None => keyval_from_name(name),
        };
        if key == 0 || key == KEYVAL_VOID_SYMBOL {
            return Err(format!("Could not get code point of keysym {name}"));
        }
        keys.push(key);
    }
    if keys.is_empty() { return Err(fmt_err()); }
    if keys.len() > MAX_IM_COMPOSE_KEYS {
        return Err(format!("Suspicious compose sequence length ({}). Are you sure this is right?", keys.len()));
    }
    Ok(keys)
}

fn compose_value(value: &str) -> Result<String, String> {
    let mut rest = value.strip_prefix('"').ok_or_else(|| "Only strings supported after ':'".to_owned())?;
    let mut out = String::new();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        match ch {
            '"' => break,
            '\\' => {
                let (esc, rem) = compose_escape(rest)?;
                out.push(esc);
                rest = rem;
            }
            other => out.push(other),
        }
    }
    if out.is_empty() { return Err("Empty compose value".to_owned()); }
    validate_text(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn compose_escape(rest: &str) -> Result<(char, &str), String> {
    let bad = || "Invalid escape sequence".to_owned();
    let (radix, digits) = match rest.chars().next() {
        Some(q @ ('"' | '\\')) => return Ok((q, &rest[1..])),
        Some('x' | 'X') => (16, &rest[1..]),
        Some('0'..='7') => (8, rest),
        _ => return Err(bad()),
    };
    let len = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    let ch = u32::from_str_radix(&digits[..len], radix).ok().filter(|&s| s != 0).and_then(char::from_u32).ok_or_else(bad)?;
    Ok((ch, &digits[len..]))
}

fn default_compose_file() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("HOME");
    let user = var("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")))
        .map(|c| c.join("gtk-3.0").join("Compose"));
    if let Some(p) = user.filter(|p| p.exists()) { return Some(p); }
    let home_file = home?.join(".XCompose");
    if home_file.exists() { return Some(home_file); }
    let locale = std::env::var("LC_CTYPE").or_else(|_| std::env::var("LANG")).unwrap_or_else(|_| "C".to_owned());
    for variant in locale_variants(&locale) {
        if variant.starts_with("en_US") || variant.starts_with('C') { break; }
        let sys = COMPOSE_SYSTEM_LOCALES.iter().any(|l| variant.get(..l.len()).is_some_and(|p| p.eq_ignore_ascii_case(l)));
        let path = Path::new("/usr/share/X11/locale").join(&variant).join("Compose");
        if sys && path.exists() { return Some(path); }
    }
    None
}

fn locale_variants(locale: &str) -> Vec<String> {
    let us = locale.find('_');
    let dot = locale[us.unwrap_or(0)..].find('.').map(|i| i + us.unwrap_or(0));
    let at = locale[dot.or(us).unwrap_or(0)..].find('@').map(|i| i + dot.or(us).unwrap_or(0));
    let (c_end, t_end) = (at.unwrap_or(locale.len()), dot.unwrap_or(at.unwrap_or(locale.len())));
    let lang = &locale[..us.unwrap_or(t_end)];
    let (terr, code, modi) = (us.map_or("", |i| &locale[i..t_end]), dot.map_or("", |i| &locale[i..c_end]), at.map_or("", |i| &locale[i..]));
    let mask = u8::from(dot.is_some()) | (u8::from(us.is_some()) << 1) | (u8::from(at.is_some()) << 2);
    (0..=mask).rev().filter(|v| v & !mask == 0).map(|v| {
        let mut s = lang.to_owned();
        if v & 2 != 0 { s.push_str(terr); }
        if v & 1 != 0 { s.push_str(code); }
        if v & 4 != 0 { s.push_str(modi); }
        s
    }).collect()
}

impl SimpleImClass {
    fn changed(&self, ctx: &ImContext, start: bool, end: bool) -> Result<(), ImError> {
        if start { ctx.emit_preedit(PreeditSignal::Start)?; }
        ctx.emit_preedit(PreeditSignal::Changed)?;
        if end { ctx.emit_preedit(PreeditSignal::End)?; }
        Ok(())
    }

    fn clear(&self, ctx: &ImContext, also_pending: bool) -> Result<(), ImError> {
        let st = self.state.take();
        if st.active() || (also_pending && !st.keys.is_empty()) {
            self.changed(ctx, false, true)?;
        }
        Ok(())
    }

    fn commit_text(&self, ctx: &ImContext, text: &str) -> Result<(), ImError> {
        self.clear(ctx, true)?;
        ctx.emit_commit(text)
    }

    fn begin_compose(&self) -> bool { !std::mem::replace(&mut self.state.borrow_mut().compose, true) }

    fn update_hex(&self) {
        let mut st = self.state.borrow_mut();
        let num = st.keys.iter().try_fold(0_u32, |acc, &k| {
            keyval_to_unicode(k)?.to_digit(16).and_then(|d| acc.checked_mul(16)?.checked_add(d))
        });
        st.tentative = num.and_then(char::from_u32).filter(|&c| c != '\0').map(|c| (st.keys.len(), c.to_string()));
    }

    fn tentative(&self) -> Option<(usize, String)> { self.state.borrow().tentative.clone() }

    fn filter_key(&self, ctx: &ImContext, key: u32, pressed: bool, modifiers: u32) -> Result<bool, ImError> {
        let (active, hex, dropped, count) = {
            let st = self.state.borrow();
            (st.hex || st.compose, st.hex, st.modifiers_dropped, st.keys.len())
        };
        if !pressed {
            if !(hex && matches!(key, 0xffe1 | 0xffe2 | 0xffe3 | 0xffe4)) { return Ok(active); }
            if let Some((_, text)) = self.tentative() { self.commit_text(ctx, &text)?; }
            else if count == 0 { self.state.borrow_mut().modifiers_dropped = true; }
            else { self.reset(ctx)?; }
            return Ok(true);
        }
        if key == 0 || keyval_name(key).is_some_and(|n| MODIFIER_KEY_NAMES.contains(&n.as_str())) {
            return Ok(active);
        }
        let hex_mask = ACCEL_CONTROL | ACCEL_SHIFT;
        let hex_mods = (hex && dropped) || modifiers & hex_mask == hex_mask;
        let start = key == u32::from(b'U');
        let end = matches!(key, 0x20 | 0xff80 | 0xff0d | 0xfe34 | 0xff8d);
        let digit = keyval_to_unicode(key).is_some_and(|c| c.is_ascii_hexdigit());
        if (!hex_mods || (count > 0 && !hex) || (!hex && !start)
            || (hex && !digit && !start && !end && key != IM_KEY_ESCAPE && key != IM_KEY_BACKSPACE))
            && modifiers & (ACCEL_CONTROL | ACCEL_ALT) != 0
        {
            return Ok(active);
        }
        if key == IM_KEY_BACKSPACE && (hex && hex_mods || !hex && count > 0) {
            let ended = {
                let mut st = self.state.borrow_mut();
                if st.keys.pop().is_none() { st.hex = false; }
                if !st.hex && st.keys.is_empty() { st.compose = false; }
                !st.hex && st.keys.is_empty()
            };
            if hex { self.update_hex(); }
            self.changed(ctx, false, ended)?;
            return Ok(true);
        }
        if hex_mods && start {
            if hex {
                if let Some((_, text)) = self.tentative() { self.commit_text(ctx, &text)?; }
                else { self.state.take(); }
            }
            *self.state.borrow_mut() = SimpleComposeState { hex: true, ..SimpleComposeState::default() };
            self.changed(ctx, true, false)?;
            return Ok(true);
        }
        if hex {
            if key == IM_KEY_ESCAPE { self.reset(ctx)?; return Ok(true); }
            if digit && count < MAX_IM_HEX_DIGITS {
                self.state.borrow_mut().keys.push(key);
                self.update_hex();
            } else if !end {
                return Ok(true);
            }
            if end && !self.state.borrow().keys.is_empty() {
                if let Some((_, text)) = self.tentative() { self.commit_text(ctx, &text)?; }
                else { self.reset(ctx)?; }
            } else {
                self.changed(ctx, false, false)?;
            }
            return Ok(true);
        }
        if count >= MAX_IM_COMPOSE_KEYS { self.reset(ctx)?; return Ok(true); }
        self.state.borrow_mut().keys.push(key);
        let keys = self.state.borrow().keys.clone();
        if let Some((finished, text)) = self.tables.lookup(&keys).or_else(|| builtin_lookup(&keys)) {
            let start = self.begin_compose();
            if finished {
                if start { ctx.emit_preedit(PreeditSignal::Start)?; }
                if let Some(text) = text { self.commit_text(ctx, &text)?; }
            } else {
                if let Some(text) = text { self.state.borrow_mut().tentative = Some((keys.len(), text)); }
                self.changed(ctx, start, false)?;
            }
            return Ok(true);
        }
        match compose_dead_keys(&keys) {
            DeadKeyComposition::Pending => {
                let start = self.begin_compose();
                self.changed(ctx, start, false)?;
                return Ok(true);
            }
            DeadKeyComposition::Commit(v) => {
                if self.begin_compose() { ctx.emit_preedit(PreeditSignal::Start)?; }
                self.commit_text(ctx, &v.to_string())?;
                return Ok(true);
            }
            DeadKeyComposition::Unmatched => {}
        }
        if let Some((len, text)) = self.tentative() {
            self.commit_text(ctx, &text)?;
            for &replay in &keys[len..] { self.filter_key(ctx, replay, true, modifiers)?; }
            return Ok(true);
        }
        if self.recover_dead_keys(ctx, &keys)? { return Ok(true); }
        if keys.len() > 1 { self.reset(ctx)?; return Ok(true); }
        self.state.borrow_mut().keys.clear();
        match keyval_to_unicode(key).filter(|v| !v.is_control() && *v != '\0') {
            Some(v) => { self.commit_text(ctx, &v.to_string())?; Ok(true) }
            None => Ok(false),
        }
    }

    fn recover_dead_keys(&self, ctx: &ImContext, keys: &[u32]) -> Result<bool, ImError> {
        let count = keys.iter().take_while(|&&k| is_dead_key(k)).count();
        if keys.len() <= 1 || count + 1 < keys.len() { return Ok(false); }
        let mut text = String::new();
        if count == keys.len() {
            append_dead_key_display(&mut text, keys[0]);
            self.commit_text(ctx, &text)?;
            {
                let mut st = self.state.borrow_mut();
                st.keys = keys[1..].to_vec();
                st.compose = true;
            }
            self.changed(ctx, true, false)?;
        } else {
            for &k in &keys[..count] { append_dead_key_display(&mut text, k); }
            if let Some(v) = keyval_to_unicode(keys[count]).filter(|v| *v != '\0' && *v != ' ' && !v.is_control()) {
                text.push(v);
            }
            self.commit_text(ctx, &text)?;
        }
        Ok(true)
    }
}

impl ImContextClass for SimpleImClass {
    fn filter_keypress(&self, ctx: &ImContext, event: &GdkEvent) -> Result<bool, ImError> {
        let kind = event.get_event_type();
        if !matches!(kind, GdkEventType::KeyPress | GdkEventType::KeyRelease) { return Ok(false); }
        let Some(key) = event.get_keyval() else { return Ok(false) };
        self.filter_key(ctx, key, kind == GdkEventType::KeyPress, event.get_state().unwrap_or(0))
    }
    fn reset(&self, ctx: &ImContext) -> Result<(), ImError> { self.clear(ctx, false) }
    fn get_preedit_string(&self, _ctx: &ImContext) -> Result<ImPreedit, ImError> {
        let st = self.state.borrow();
        let mut text = String::new();
        if st.hex {
            text.push('u');
            text.extend(st.keys.iter().filter_map(|&k| keyval_to_unicode(k)));
        } else if let (true, Some((_, tentative))) = (st.compose, &st.tentative) {
            text.push_str(tentative);
        } else if st.compose {
            for (i, &k) in st.keys.iter().enumerate() {
                if k == IM_COMPOSE_MULTI_KEY { if i > 0 || st.keys.len() == 1 { text.push('·'); } }
                else if is_dead_key(k) { append_dead_key_display(&mut text, k); }
                else if let Some(v) = keyval_to_unicode(k) { text.push(v); }
            }
        }
        let mut attributes = Vec::new();
        if !text.is_empty() {
            let mut style = TextTagStyle::default();
            style.values.underline = TextUnderline::Single;
            style.set_enabled(TextAttributeKey::Underline, true);
            attributes.push(ImPreeditAttribute { start_byte: 0, end_byte: text.len(), style });
        }
        Ok(ImPreedit { cursor_characters: text.chars().count(), text, attributes })
    }
}

const IM_SIMPLE_ID: &str = "gtk-im-context-simple";
const IM_NONE_ID: &str = "gtk-im-context-none";

pub(crate) type ImModuleFactory = dyn Fn() -> Result<ImContext, ImError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImModuleInfo { pub id: String, pub name: String }

struct ImModuleRegistryInner {
    modules: RefCell<Vec<(ImModuleInfo, Rc<ImModuleFactory>)>>,
    system: RefCell<String>,
    selected: RefCell<Option<String>>,
}

#[derive(Clone)]
pub struct ImModuleRegistry(Rc<ImModuleRegistryInner>);

impl ImModuleRegistry {
    pub fn new(compose: ImComposeRegistry) -> Self {
        Self::with_simple_factory(Rc::new(move || Ok(simple_im_context(compose.clone()))))
    }
    pub fn get_default() -> Self { crate::island::default_im_module_registry() }

    fn with_simple_factory(simple: Rc<ImModuleFactory>) -> Self {
        let reg = Self(Rc::new(ImModuleRegistryInner {
            modules: RefCell::new(Vec::new()),
            system: RefCell::new(IM_SIMPLE_ID.to_owned()),
            selected: RefCell::new(None),
        }));
        reg.register(IM_SIMPLE_ID, "Simple", simple).expect("static simple module metadata is valid");
        reg
    }

    pub fn register(&self, id: &str, name: &str, factory: Rc<ImModuleFactory>) -> Result<(), ImError> {
        validate_module_id(id)?;
        validate_text(name)?;
        let mut modules = self.0.modules.borrow_mut();
        if name.is_empty() || modules.iter().any(|(i, _)| i.id == id) { return Err(invalid_text()); }
        modules.push((ImModuleInfo { id: id.to_owned(), name: name.to_owned() }, factory));
        Ok(())
    }

    pub fn modules(&self) -> Vec<ImModuleInfo> {
        let mut out: Vec<_> = self.0.modules.borrow().iter().map(|(i, _)| i.clone()).collect();
        out.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        out
    }

    fn default_context_id(&self) -> String {
        self.0.selected.borrow().clone()
            .or_else(|| self.lookup_context_id(&std::env::var("GTK_IM_MODULE").ok()?, ':'))
            .unwrap_or_else(|| self.0.system.borrow().clone())
    }

    pub(crate) fn select_default_context(&self, id: Option<&str>) -> Result<(), ImError> {
        if let Some(id) = id { validate_module_id(id)?; }
        *self.0.selected.borrow_mut() = id.map(str::to_owned);
        Ok(())
    }

    pub(crate) fn lookup_context_id(&self, list: &str, separator: char) -> Option<String> {
        let modules = self.0.modules.borrow();
        list.split(separator).find_map(|entry| match entry {
            IM_SIMPLE_ID | "simple" => Some(IM_SIMPLE_ID.to_owned()),
            IM_NONE_ID | "none" => Some(IM_NONE_ID.to_owned()),
            entry => modules.iter().any(|(i, _)| i.id == entry).then(|| entry.to_owned()),
        })
    }

    fn create(&self, id: &str) -> Result<Option<ImContext>, ImError> {
        if matches!(id, IM_NONE_ID | "none") { return Ok(None); }
        let factory = {
            let modules = self.0.modules.borrow();
            let find = |target: &str| modules.iter().find(|(i, _)| i.id == target);
            find(id).or_else(|| find(IM_SIMPLE_ID)).map(|(_, f)| f.clone())
        };
        factory.map(|f| f()).transpose()
    }
}

impl Default for ImModuleRegistry {
    fn default() -> Self {
        Self::with_simple_factory(Rc::new(|| {
            let tables = ImComposeRegistry::get_default();
            tables.add_default_compose_file();
            Ok(simple_im_context(tables))
        }))
    }
}

fn validate_module_id(id: &str) -> Result<(), ImError> {
    validate_text(id)?;
    if id.is_empty() { Err(invalid_text()) } else { Ok(()) }
}

struct ImSlaveBinding { source: ImContext, handlers: Vec<HandlerId> }
impl Drop for ImSlaveBinding {
    fn drop(&mut self) { for h in self.handlers.drain(..) { self.source.disconnect(h); } }
}

struct MultiImClass {
    registry: ImModuleRegistry, owner: RefCell<WeakImContext>,
    requested: RefCell<Option<String>>, effective: RefCell<Option<String>>,
    slave: RefCell<Option<ImSlaveBinding>>, window: RefCell<Option<GdkDeviceWindow>>,
    cursor: Cell<Option<GdkRectangle>>, focus: Cell<bool>, use_preedit: Cell<bool>,
    property_handler: Cell<Option<HandlerId>>, changing: Cell<bool>,
}
impl Drop for MultiImClass {
    fn drop(&mut self) {
        if let (Some(o), Some(h)) = (self.owner.get_mut().upgrade(), self.property_handler.take()) { o.disconnect(h); }
    }
}
#[derive(Clone)] pub struct ImMulticontext { context: ImContext, class: Rc<MultiImClass> }
impl std::ops::Deref for ImMulticontext { type Target = ImContext; fn deref(&self) -> &ImContext { &self.context } }
impl Default for ImMulticontext { fn default() -> Self { Self::new(ImModuleRegistry::get_default()) } }

impl ImMulticontext {
    pub fn new(registry: ImModuleRegistry) -> Self {
        let class = Rc::new(MultiImClass {
            registry, owner: RefCell::new(WeakImContext::new()),
            requested: RefCell::new(None), effective: RefCell::new(None),
            slave: RefCell::new(None), window: RefCell::new(None),
            cursor: Cell::new(None), focus: Cell::new(false), use_preedit: Cell::new(true),
            property_handler: Cell::new(None), changing: Cell::new(false),
        });
        let context = ImContext::with_class(class.clone());
        *class.owner.borrow_mut() = context.downgrade();
        *context.0.multicontext.borrow_mut() = Rc::downgrade(&class);
        let weak = Rc::downgrade(&class);
        let h = context.connect_property_changed(move |prop| {
            if let Some(slave) = weak.upgrade().and_then(|c| c.slave()) { slave.set_property(*prop); }
        });
        class.property_handler.set(Some(h));
        Self { context, class }
    }

    pub fn context(&self) -> ImContext { self.context.clone() }
    pub fn registry(&self) -> ImModuleRegistry { self.class.registry.clone() }
    pub fn get_context_id(&self) -> Option<String> { self.class.effective.borrow().clone() }

    pub(crate) fn set_context_id(&self, id: Option<&str>) -> Result<(), ImError> {
        if let Some(id) = id { validate_text(id)?; }
        if let Some(slave) = self.class.ensure_slave(&self.context)? { slave.reset()?; }
        *self.class.requested.borrow_mut() = id.map(str::to_owned);
        self.class.detach(&self.context, false)
    }
}

impl MultiImClass {
    fn slave(&self) -> Option<ImContext> { self.slave.borrow().as_ref().map(|b| b.source.clone()) }

    fn detach(&self, ctx: &ImContext, reset: bool) -> Result<(), ImError> {
        if let (true, Some(slave)) = (reset, self.slave()) { slave.reset()?; }
        if let Some(prev) = self.slave.replace(None) {
            drop(prev);
            ctx.emit_preedit(PreeditSignal::Changed)?;
        }
        Ok(())
    }

    fn ensure_slave(&self, ctx: &ImContext) -> Result<Option<ImContext>, ImError> {
        if self.changing.get() { return Ok(self.slave()); }
        let id = self.requested.borrow().clone().unwrap_or_else(|| self.registry.default_context_id());
        let replacing = self.effective.borrow().as_deref() != Some(id.as_str());
        if !replacing { if let Some(slave) = self.slave() { return Ok(Some(slave)); } }
        self.changing.set(true);
        let res = self.create_slave(ctx, &id, replacing);
        self.changing.set(false);
        if res.is_err() { drop(self.slave.replace(None)); }
        res
    }

    fn create_slave(&self, ctx: &ImContext, id: &str, replacing: bool) -> Result<Option<ImContext>, ImError> {
        if replacing { self.detach(ctx, true)?; }
        *self.effective.borrow_mut() = Some(id.to_owned());
        let Some(slave) = self.registry.create(id)? else { return Ok(None) };
        let mut cursor = Some(slave.clone());
        while let Some(cur) = cursor {
            if cur.shares_context_with(ctx) {
                return Err(ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("im: source: {:?}", "cyclic input-module delegation")));
            }
            cursor = cur.0.multicontext.borrow().upgrade().and_then(|n| n.slave());
        }
        let owner = self.owner.borrow().clone();
        let mut handlers = Vec::new();
        for kind in [PreeditSignal::Start, PreeditSignal::End, PreeditSignal::Changed] {
            let o = owner.clone();
            let fwd = move |_: &()| { if let Some(o) = o.upgrade() { o.record(o.emit_preedit(kind)); } };
            handlers.push(match kind {
                PreeditSignal::Start => slave.connect_preedit_start(fwd),
                PreeditSignal::End => slave.connect_preedit_end(fwd),
                PreeditSignal::Changed => slave.connect_preedit_changed(fwd),
            });
        }
        let o = owner.clone();
        handlers.push(slave.connect_commit(move |text| { if let Some(o) = o.upgrade() { o.record(o.emit_commit(text)); } }));
        let o = owner.clone();
        handlers.push(slave.connect_retrieve_surrounding(move |_| {
            o.upgrade().is_some_and(|o| o.retrieve_surrounding().unwrap_or_else(|e| { o.0.error.replace(Some(e)); false }))
        }));
        handlers.push(slave.connect_delete_surrounding(move |req| {
            owner.upgrade().is_some_and(|o| o.delete_surrounding(req.offset_characters, req.count_characters)
                .unwrap_or_else(|e| { o.0.error.replace(Some(e)); false }))
        }));
        *self.slave.borrow_mut() = Some(ImSlaveBinding { source: slave.clone(), handlers });
        for name in ["input-purpose", "input-hints"] { slave.set_property(ctx.property(name)?); }
        if !self.use_preedit.get() { slave.set_use_preedit(false)?; }
        if let Some(w) = self.window.borrow().clone() { slave.set_client_window(Some(&w))?; }
        if let Some(c) = self.cursor.get() { slave.set_cursor_location(c)?; }
        if self.focus.get() { slave.focus_in()?; }
        Ok(Some(slave))
    }
}

impl ImContextClass for MultiImClass {
    fn set_client_window(&self, ctx: &ImContext, window: Option<&GdkDeviceWindow>) -> Result<(), ImError> {
        *self.window.borrow_mut() = window.cloned();
        self.ensure_slave(ctx)?.map_or(Ok(()), |s| s.set_client_window(window))
    }
    fn get_preedit_string(&self, ctx: &ImContext) -> Result<ImPreedit, ImError> {
        self.ensure_slave(ctx)?.map_or_else(|| Ok(ImPreedit::default()), |s| s.get_preedit_string())
    }
    fn filter_keypress(&self, ctx: &ImContext, event: &GdkEvent) -> Result<bool, ImError> {
        if let Some(slave) = self.ensure_slave(ctx)? { return slave.filter_keypress(event); }
        if event.get_event_type() != GdkEventType::KeyPress || event.get_state().unwrap_or(0) & (ACCEL_CONTROL | ACCEL_ALT) != 0 {
            return Ok(false);
        }
        let Some(v) = event.get_keyval().and_then(keyval_to_unicode).filter(|v| !v.is_control() && *v != '\0') else {
            return Ok(false);
        };
        ctx.emit_commit(&v.to_string())?;
        Ok(true)
    }
    fn focus_in(&self, ctx: &ImContext) -> Result<(), ImError> {
        let slave = self.ensure_slave(ctx)?;
        self.focus.set(true);
        slave.map_or(Ok(()), |s| s.focus_in())
    }
    fn focus_out(&self, ctx: &ImContext) -> Result<(), ImError> {
        let slave = self.ensure_slave(ctx)?;
        self.focus.set(false);
        slave.map_or(Ok(()), |s| s.focus_out())
    }
    fn reset(&self, ctx: &ImContext) -> Result<(), ImError> {
        self.ensure_slave(ctx)?.map_or(Ok(()), |s| s.reset())
    }
    fn set_cursor_location(&self, ctx: &ImContext, rect: GdkRectangle) -> Result<(), ImError> {
        let slave = self.ensure_slave(ctx)?;
        self.cursor.set(Some(rect));
        slave.map_or(Ok(()), |s| s.set_cursor_location(rect))
    }
    fn set_use_preedit(&self, ctx: &ImContext, enabled: bool) -> Result<(), ImError> {
        let slave = self.ensure_slave(ctx)?;
        self.use_preedit.set(enabled);
        slave.map_or(Ok(()), |s| s.set_use_preedit(enabled))
    }
    fn set_surrounding(&self, ctx: &ImContext, text: &str, cursor_bytes: usize) -> Result<(), ImError> {
        let Some(slave) = self.ensure_slave(ctx)? else { return Ok(()) };
        slave.set_surrounding(text, -1, i32::try_from(cursor_bytes).map_err(|_| invalid_cursor())?)
    }
    fn get_surrounding(&self, ctx: &ImContext) -> Result<Option<ImSurrounding>, ImError> {
        self.ensure_slave(ctx)?.map_or(Ok(None), |s| s.get_surrounding())
    }
}
