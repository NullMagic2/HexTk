//! Module: hex_toolkit.accelerator
//! Purpose: Accelerator syntax, modifier policy, groups, maps, key bindings, and shortcut widgets.

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{EventController, EventControllerClass, PropagationPhase};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventPayload, GdkEventType};
use crate::gdk_keymap::{GdkKeyTranslation, GdkKeymap, GdkKeymapKey, GdkModifierIntent};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::theme::AccentColor;
use crate::gesture::{EventSequenceState, GesturePan, GesturePanDirection};
use crate::identity::OwnerId;
use crate::image::{Image, ImageGicon, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use crate::keysym::{KEYVAL_VOID_SYMBOL, keyval_from_name, keyval_name, keyval_to_unicode, lower_keyval};
use crate::localization::{GTK_COMPAT_TRANSLATION_DOMAIN, LocaleError, TranslationContext};
use crate::signal::{HandledSignal, HandlerId, Signal};
use crate::size_group::{SizeGroup, SizeGroupMode, SizeGroupProperties, SizeGroupRegistry, SizeGroupWidgetId};
use crate::stack::{Stack, StackChildId, StackTransitionType};
use crate::stack_switcher::StackSwitcher;
use crate::widget::{
    Button, Label, WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetError,
    WidgetNativeClassFuture, WidgetNativeLifecycleKind, WidgetState,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject, WidgetValueInterfaces};
use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const ACCEL_SHIFT: u32 = 1 << 0;
pub const ACCEL_LOCK: u32 = 1 << 1;
pub const ACCEL_CONTROL: u32 = 1 << 2;
pub const ACCEL_ALT: u32 = 1 << 3;
pub(crate) const ACCEL_MOD2: u32 = 1 << 4;
pub(crate) const ACCEL_MOD3: u32 = 1 << 5;
pub(crate) const ACCEL_MOD4: u32 = 1 << 6;
pub(crate) const ACCEL_MOD5: u32 = 1 << 7;
pub const ACCEL_SUPER: u32 = 1 << 26;
pub const ACCEL_HYPER: u32 = 1 << 27;
pub const ACCEL_META: u32 = 1 << 28;
pub const ACCEL_RELEASE: u32 = 1 << 30;
pub(crate) const ACCEL_MODIFIER_MASK: u32 = 0x5c00_1fff;
const DEFAULT_ACCEL_MOD_MASK: u32 = ACCEL_CONTROL | ACCEL_SHIFT | ACCEL_ALT | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;
pub(crate) const NO_KEY: AcceleratorKey = AcceleratorKey { keyval: 0, modifiers: 0 };

fn act_err(kind: ErrorKind, detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Action, kind, detail) }
fn lbl_err(kind: ErrorKind, detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Label, kind, detail) }

pub(crate) fn alt_word_direction(keyval: u32, state: u32) -> Option<i32> {
    if state & !(ACCEL_SHIFT | ACCEL_LOCK | ACCEL_MOD2) != ACCEL_ALT { return None; }
    match keyval { 0xff51 | 0xff96 => Some(-1), 0xff53 | 0xff98 => Some(1), _ => None }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AcceleratorKey { pub keyval: u32, pub modifiers: u32 }

const ACCEL_MODIFIER_NAMES: [(u32, &str); 10] = [
    (ACCEL_CONTROL, "Ctrl"), (ACCEL_SHIFT, "Shift"), (ACCEL_ALT, "Alt"),
    (ACCEL_MOD2, "Mod2"), (ACCEL_MOD3, "Mod3"), (ACCEL_MOD4, "Mod4"), (ACCEL_MOD5, "Mod5"),
    (ACCEL_SUPER, "Super"), (ACCEL_HYPER, "Hyper"), (ACCEL_META, "Meta"),
];

pub fn accelerator_get_label(key: AcceleratorKey) -> String {
    let (mut out, mut seen) = (String::new(), false);
    for (mask, name) in ACCEL_MODIFIER_NAMES {
        if key.modifiers & mask == 0 { continue; }
        if seen { out.push('+'); }
        out.push_str(name);
        seen = true;
    }
    if let Some(ch) = keyval_to_unicode(key.keyval).filter(|c| *c == ' ' || crate::keysym::unicode_is_graphic(*c)) {
        if seen { out.push('+'); }
        if (0xff80..=0xffb9).contains(&key.keyval) { out.push_str("KP "); }
        match ch { ' ' => out.push_str("Space"), '\\' => out.push_str("Backslash"), c => out.push(crate::keysym::unicode_simple_upper(c)) }
    } else if let Some(name) = keyval_name(lower_keyval(key.keyval)) {
        if seen { out.push('+'); }
        if name.len() == 1 { out.push_str(&name.to_ascii_uppercase()); }
        else { out.push_str(&name.strip_prefix("XF86").or_else(|| name.strip_prefix("ISO_")).unwrap_or(&name).replace('_', " ")); }
    }
    out
}

pub(crate) fn accelerator_get_label_with_keycode(mut key: AcceleratorKey, keycode: u32, keymap: &GdkKeymap) -> String {
    keymap.add_virtual_modifiers(&mut key.modifiers);
    let mut label = accelerator_get_label(key);
    if key.keyval == 0 { label.push_str(&format!("0x{keycode:02x}")); }
    label
}

#[derive(Clone)]
pub struct AcceleratorPolicy { primary: u32, default_mask: u32 }

impl Default for AcceleratorPolicy {
    fn default() -> Self { Self { primary: ACCEL_CONTROL, default_mask: DEFAULT_ACCEL_MOD_MASK } }
}

impl AcceleratorPolicy {
    pub fn new(primary: u32, default_mask: u32) -> Result<Self, ToolkitError> {
        if primary.count_ones() != 1 || primary & ACCEL_MODIFIER_MASK == 0 {
            return Err(act_err(ErrorKind::InvalidArgument, "accelerator: invalid primary modifier"));
        }
        Ok(Self { primary, default_mask: default_mask & ACCEL_MODIFIER_MASK })
    }
    pub(crate) fn primary_modifier(&self) -> u32 { self.primary }
    pub fn get_default_mod_mask(&self) -> u32 { self.default_mask }

    pub fn parse(&self, mut text: &str) -> Result<AcceleratorKey, ToolkitError> {
        let mut modifiers = 0;
        while text.starts_with('<') {
            let Some(end) = text.find('>') else { return Ok(AcceleratorKey { keyval: 0, modifiers }); };
            modifiers |= match text[1..end].to_ascii_lowercase().as_str() {
                "release" => ACCEL_RELEASE, "primary" => self.primary,
                "control" | "ctrl" | "ctl" => ACCEL_CONTROL, "shift" | "shft" => ACCEL_SHIFT,
                "alt" | "mod1" => ACCEL_ALT, "mod2" => ACCEL_MOD2, "mod3" => ACCEL_MOD3,
                "mod4" => ACCEL_MOD4, "mod5" => ACCEL_MOD5,
                "meta" => ACCEL_META, "hyper" => ACCEL_HYPER, "super" => ACCEL_SUPER,
                _ => return Err(act_err(ErrorKind::InvalidText, "accelerator: invalid syntax")),
            };
            text = &text[end + 1..];
        }
        if text.is_empty() { return Ok(AcceleratorKey { keyval: 0, modifiers }); }
        if text.starts_with("0x") && text.len() >= 4 { return Err(act_err(ErrorKind::InvalidText, "accelerator: invalid syntax")); }
        let keyval = keyval_from_name(text);
        if keyval == KEYVAL_VOID_SYMBOL { return Err(act_err(ErrorKind::InvalidText, "accelerator: invalid syntax")); }
        Ok(AcceleratorKey { keyval: lower_keyval(keyval), modifiers })
    }

    pub fn name(&self, key: AcceleratorKey) -> String {
        let (mut res, mut mods) = (String::new(), key.modifiers & ACCEL_MODIFIER_MASK);
        if mods & ACCEL_RELEASE != 0 { res.push_str("<Release>"); }
        if mods & self.primary != 0 { res.push_str("<Primary>"); mods &= !self.primary; }
        for (bit, text) in [
            (ACCEL_SHIFT, "<Shift>"), (ACCEL_CONTROL, "<Control>"), (ACCEL_ALT, "<Alt>"),
            (ACCEL_MOD2, "<Mod2>"), (ACCEL_MOD3, "<Mod3>"), (ACCEL_MOD4, "<Mod4>"), (ACCEL_MOD5, "<Mod5>"),
            (ACCEL_META, "<Meta>"), (ACCEL_HYPER, "<Hyper>"), (ACCEL_SUPER, "<Super>"),
        ] { if mods & bit != 0 { res.push_str(text); } }
        if let Some(name) = keyval_name(lower_keyval(key.keyval)) { res.push_str(&name); }
        res
    }
}

pub(crate) fn accelerator_valid(key: AcceleratorKey) -> bool {
    if key.keyval <= 0xff { return key.keyval >= 0x20; }
    let named = |ns: &[&str]| ns.iter().any(|n| keyval_from_name(n) == key.keyval);
    if named(INVALID_ACCELERATOR_NAMES) { return false; }
    key.modifiers & ACCEL_MODIFIER_MASK != 0 || !named(INVALID_UNMODIFIED_NAMES)
}

const INVALID_ACCELERATOR_NAMES: &[&str] = &[
    "Shift_L", "Shift_R", "Shift_Lock", "Caps_Lock", "ISO_Lock", "Control_L", "Control_R",
    "Meta_L", "Meta_R", "Alt_L", "Alt_R", "Super_L", "Super_R", "Hyper_L", "Hyper_R",
    "ISO_Level3_Shift", "ISO_Next_Group", "ISO_Prev_Group", "ISO_First_Group", "ISO_Last_Group",
    "Mode_switch", "Num_Lock", "Multi_key", "Scroll_Lock", "Sys_Req", "Tab", "ISO_Left_Tab",
    "KP_Tab", "First_Virtual_Screen", "Prev_Virtual_Screen", "Next_Virtual_Screen",
    "Last_Virtual_Screen", "Terminate_Server", "AudibleBell_Enable",
];
const INVALID_UNMODIFIED_NAMES: &[&str] = &["Up", "Down", "Left", "Right", "KP_Up", "KP_Down", "KP_Left", "KP_Right"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AcceleratorFlags(u32);

impl AcceleratorFlags {
    pub const VISIBLE: Self = Self(1 << 0);
    pub const LOCKED: Self = Self(1 << 1);
    pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
        if bits & !(Self::VISIBLE.0 | Self::LOCKED.0) != 0 { return Err(act_err(ErrorKind::InvalidArgument, "accelerator: invalid flags")); }
        Ok(Self(bits))
    }
    pub fn bits(self) -> u32 { self.0 }
    fn contains(self, flag: Self) -> bool { self.0 & flag.0 != 0 }
}

#[derive(Clone)]
pub struct AcceleratorTarget(Rc<TargetInner>);
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AcceleratorTargetId(OwnerId);
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AcceleratorClosureId(OwnerId);

struct TargetInner {
    id: AcceleratorTargetId,
    value: Box<dyn Any>,
    groups: RefCell<Vec<AcceleratorGroup>>,
    window: RefCell<Option<crate::window::WeakWindow>>,
}

impl AcceleratorTarget {
    pub fn new<T: Any>(value: T) -> Self {
        Self(Rc::new(TargetInner {
            id: AcceleratorTargetId(OwnerId::new()), value: Box::new(value),
            groups: RefCell::new(Vec::new()), window: RefCell::new(None),
        }))
    }
    pub fn id(&self) -> AcceleratorTargetId { self.0.id }
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> { self.0.value.downcast_ref() }
    pub(crate) fn bind_window(&self, w: crate::window::WeakWindow) { self.0.window.replace(Some(w)); }
    fn has_nonaccelerator(&self, key: AcceleratorKey) -> bool {
        self.0.window.borrow().as_ref().and_then(|w| w.upgrade()).is_some_and(|w| w.query_nonaccelerator(key))
    }
    fn has_group(&self, g: &AcceleratorGroup) -> bool { self.0.groups.borrow().iter().any(|c| c.same_group(g)) }
}

pub(crate) fn accel_groups_from_object(t: &AcceleratorTarget) -> Vec<AcceleratorGroup> { t.0.groups.borrow().clone() }

pub(crate) fn accel_groups_activate(t: &AcceleratorTarget, key: AcceleratorKey, policy: &AcceleratorPolicy) -> bool {
    if !accelerator_valid(key) { return false; }
    let detail = AcceleratorKey { keyval: key.keyval, modifiers: key.modifiers & policy.get_default_mod_mask() };
    accel_groups_from_object(t).iter().any(|g| t.has_group(g) && g.activate_with_detail(detail, t, key))
}

#[derive(Clone)]
pub struct AcceleratorActivation { pub target: AcceleratorTarget, pub key: AcceleratorKey, pub detail: AcceleratorKey }

struct ClosureInner { id: AcceleratorClosureId, group: RefCell<Weak<GroupInner>>, callback: Rc<dyn Fn(&AcceleratorActivation) -> bool> }
#[derive(Clone)]
pub struct AcceleratorClosure(Rc<ClosureInner>);

impl AcceleratorClosure {
    pub fn new(cb: impl Fn(&AcceleratorActivation) -> bool + 'static) -> Self {
        Self(Rc::new(ClosureInner { id: AcceleratorClosureId(OwnerId::new()), group: RefCell::new(Weak::new()), callback: Rc::new(cb) }))
    }
    pub fn id(&self) -> AcceleratorClosureId { self.0.id }
    pub fn group(&self) -> Option<AcceleratorGroup> { self.0.group.borrow().upgrade().map(AcceleratorGroup) }
}

#[derive(Clone)]
pub struct AcceleratorEntry { handler: HandlerId, pub key: AcceleratorKey, pub flags: AcceleratorFlags, pub closure: AcceleratorClosure }
#[derive(Clone)]
pub struct AcceleratorChange { pub entry: AcceleratorEntry, pub added: bool }

#[doc(hidden)]
pub struct GroupInner {
    locks: Cell<u32>,
    entries: RefCell<Vec<AcceleratorEntry>>,
    changed: Signal<AcceleratorChange>,
    activation: HandledSignal<AcceleratorActivation>,
    paths: RefCell<BTreeMap<AcceleratorClosureId, Rc<AcceleratorPathBinding>>>,
    targets: RefCell<Vec<Weak<TargetInner>>>,
}

#[derive(Clone)]
pub struct AcceleratorGroup(Rc<GroupInner>);
crate::impl_rc_handle!(AcceleratorGroup => GroupInner);
pub(crate) type WeakAcceleratorGroup = crate::handle::WeakHandle<AcceleratorGroup>;

impl AcceleratorGroup {
    pub(crate) fn attach_target(&self, target: &AcceleratorTarget) -> bool {
        if target.has_group(self) { return false; }
        target.0.groups.borrow_mut().insert(0, self.clone());
        let mut ts = self.0.targets.borrow_mut();
        ts.retain(|t| t.strong_count() != 0);
        ts.insert(0, Rc::downgrade(&target.0));
        true
    }

    pub(crate) fn detach_target(&self, target: &AcceleratorTarget) -> bool {
        let ret = {
            let mut gs = target.0.groups.borrow_mut();
            gs.iter().position(|g| g.same_group(self)).map(|i| gs.remove(i))
        };
        let det = Rc::downgrade(&target.0);
        self.0.targets.borrow_mut().retain(|c| c.strong_count() != 0 && !Weak::ptr_eq(c, &det));
        ret.is_some()
    }

    pub(crate) fn same_group(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn new(_policy: &AcceleratorPolicy) -> Self {
        Self(Rc::new(GroupInner {
            locks: Cell::new(0), entries: RefCell::new(Vec::new()), changed: Signal::new(),
            activation: HandledSignal::new(), paths: RefCell::new(BTreeMap::new()), targets: RefCell::new(Vec::new()),
        }))
    }

    fn get_is_locked(&self) -> bool { self.0.locks.get() != 0 }
    fn publish_change(&self, ch: AcceleratorChange) { self.0.changed.emit(&ch); }
    pub fn lock(&self) { self.0.locks.set(self.0.locks.get() + 1); }
    pub fn unlock(&self) -> Result<(), ToolkitError> {
        self.0.locks.set(self.0.locks.get().checked_sub(1).ok_or(act_err(ErrorKind::Busy, "accelerator: not locked"))?);
        Ok(())
    }

    pub fn connect(&self, key: AcceleratorKey, flags: AcceleratorFlags, closure: &AcceleratorClosure) -> Result<(), ToolkitError> {
        if key.keyval == 0 { return Err(act_err(ErrorKind::InvalidArgument, "accelerator: invalid keyval")); }
        self.connect_internal(key, flags, closure)
    }

    fn connect_internal(&self, key: AcceleratorKey, flags: AcceleratorFlags, closure: &AcceleratorClosure) -> Result<(), ToolkitError> {
        if closure.group().is_some() { return Err(act_err(ErrorKind::AlreadyAttached, "accelerator: already attached")); }
        let key = AcceleratorKey { keyval: lower_keyval(key.keyval), modifiers: key.modifiers };
        let (cb, detail) = (closure.0.callback.clone(), canonical_detail(key));
        let handler = self.0.activation.connect(move |e| detail.keyval != 0 && e.detail == detail && cb(e));
        let entry = AcceleratorEntry { handler, key, flags, closure: closure.clone() };
        {
            let mut entries = self.0.entries.borrow_mut();
            let pos = entries.partition_point(|k| k.key <= key);
            entries.insert(pos, entry.clone());
        }
        *closure.0.group.borrow_mut() = Rc::downgrade(&self.0);
        if key.keyval != 0 { self.publish_change(AcceleratorChange { entry, added: true }); }
        Ok(())
    }

    pub fn query(&self, key: AcceleratorKey) -> Vec<AcceleratorEntry> {
        let key = AcceleratorKey { keyval: lower_keyval(key.keyval), modifiers: key.modifiers };
        self.0.entries.borrow().iter().filter(|e| e.key == key).cloned().collect()
    }
    pub(crate) fn key_snapshot(&self) -> Vec<AcceleratorKey> {
        self.0.entries.borrow().iter().filter(|e| e.key.keyval != 0).map(|e| e.key).collect()
    }
    pub fn find(&self, mut pred: impl FnMut(&AcceleratorEntry) -> bool) -> Option<AcceleratorEntry> {
        self.0.entries.borrow().clone().into_iter().find(|e| pred(e))
    }
    pub fn disconnect(&self, closure: Option<&AcceleratorClosure>) -> bool {
        closure.is_some_and(|c| self.disconnect_internal(Some(c), false, true))
    }
    pub(crate) fn disconnect_all(&self) -> bool { self.disconnect_internal(None, false, true) }
    pub(crate) fn disconnect_silently(&self, c: &AcceleratorClosure) { self.disconnect_internal(Some(c), false, false); }
    pub(crate) fn disconnect_key(&self, key: AcceleratorKey) -> bool {
        self.query(key).iter().fold(false, |acc, e| acc | self.disconnect(Some(&e.closure)))
    }
    pub fn activate(&self, target: &AcceleratorTarget, key: AcceleratorKey) -> bool { self.activate_with_detail(key, target, key) }
    pub fn downgrade(&self) -> WeakAcceleratorGroup { crate::handle::RcHandle::downgrade(self) }

    fn disconnect_internal(&self, closure: Option<&AcceleratorClosure>, keep_path: bool, notify: bool) -> bool {
        let matches = |id: AcceleratorClosureId| closure.is_none_or(|c| id == c.id());
        if !keep_path { self.0.paths.borrow_mut().retain(|id, _| !matches(*id)); }
        let removed: Vec<_> = {
            let mut entries = self.0.entries.borrow_mut();
            let (gone, kept) = std::mem::take(&mut *entries).into_iter().partition(|e: &AcceleratorEntry| matches(e.closure.id()));
            *entries = kept;
            gone
        };
        for e in &removed { self.0.activation.disconnect(e.handler); *e.closure.0.group.borrow_mut() = Weak::new(); }
        let any = !removed.is_empty();
        if notify { for e in removed { if e.key.keyval != 0 { self.publish_change(AcceleratorChange { entry: e, added: false }); } } }
        any
    }

    fn activate_with_detail(&self, detail: AcceleratorKey, target: &AcceleratorTarget, key: AcceleratorKey) -> bool {
        self.0.activation.emit_handled(&AcceleratorActivation { target: target.clone(), key, detail: canonical_detail(detail) }).is_some()
    }

    pub(crate) fn connect_by_path(&self, map: &AcceleratorMap, path: &str, closure: &AcceleratorClosure) -> Result<(), ToolkitError> {
        AcceleratorMap::validate_path(path)?;
        if closure.group().is_some() || self.0.paths.borrow().contains_key(&closure.id()) {
            return Err(act_err(ErrorKind::AlreadyAttached, "accelerator: already attached"));
        }
        if map.entry(path).is_none() { map.add_entry(path, NO_KEY)?; }
        let key = map.entry(path).map_or(NO_KEY, |e| e.key);
        let binding = Rc::new(AcceleratorPathBinding {
            map: map.clone(), group: self.downgrade(), closure: Rc::downgrade(&closure.0), path: path.to_owned(),
        });
        self.0.paths.borrow_mut().insert(closure.id(), binding.clone());
        {
            let mut links = map.0.links.borrow_mut();
            links.retain(|l| l.strong_count() != 0);
            links.push(Rc::downgrade(&binding));
        }
        if let Err(err) = self.connect_internal(key, AcceleratorFlags::VISIBLE, closure) {
            self.0.paths.borrow_mut().remove(&closure.id());
            return Err(err);
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&AcceleratorChange) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }
}

fn canonical_detail(key: AcceleratorKey) -> AcceleratorKey {
    const NAMED: u32 = ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD2 | ACCEL_MOD3
        | ACCEL_MOD4 | ACCEL_MOD5 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META | ACCEL_RELEASE;
    AcceleratorKey { keyval: lower_keyval(key.keyval), modifiers: key.modifiers & NAMED }
}

pub(crate) fn accelerator_path_valid(path: &str) -> bool {
    let b = path.as_bytes();
    if b.first() != Some(&b'<') || !b.get(1).is_some_and(|c| !matches!(*c, b'<' | b'>')) { return false; }
    b.iter().position(|c| *c == b'>').is_some_and(|i| b.get(i + 1).is_none_or(|c| *c == b'/'))
}

struct AcceleratorPathBinding { map: AcceleratorMap, group: WeakAcceleratorGroup, closure: Weak<ClosureInner>, path: String }

impl AcceleratorPathBinding {
    fn installed(&self) -> Option<(AcceleratorGroup, AcceleratorClosure)> {
        let (group, closure) = (self.group.upgrade()?, AcceleratorClosure(self.closure.upgrade()?));
        let ok = group.0.paths.borrow().get(&closure.id()).is_some_and(|b| std::ptr::eq(b.as_ref(), self));
        ok.then_some((group, closure))
    }
    fn reconnect(&self, key: AcceleratorKey) {
        let Some((g, c)) = self.installed() else { return; };
        g.disconnect_internal(Some(&c), true, true);
        let _ = g.connect_internal(key, AcceleratorFlags::VISIBLE, &c);
    }
}

#[derive(Clone, Debug)]
pub struct AcceleratorMapEntry { pub path: String, pub key: AcceleratorKey, pub default_key: AcceleratorKey, pub changed: bool, pub lock_count: u32 }
impl AcceleratorMapEntry { fn differs_from_default(&self) -> bool { self.key != self.default_key } }

struct AcceleratorMapInner {
    policy: AcceleratorPolicy,
    entries: RefCell<BTreeMap<String, AcceleratorMapEntry>>,
    filters: RefCell<Vec<String>>,
    changed: Signal<AcceleratorMapEntry>,
    links: RefCell<Vec<Weak<AcceleratorPathBinding>>>,
}

#[derive(Clone)]
pub struct AcceleratorMap(Rc<AcceleratorMapInner>);

impl AcceleratorMap {
    pub fn new(policy: AcceleratorPolicy) -> Self {
        Self(Rc::new(AcceleratorMapInner {
            policy, entries: RefCell::new(BTreeMap::new()), filters: RefCell::new(Vec::new()),
            changed: Signal::new(), links: RefCell::new(Vec::new()),
        }))
    }
    pub fn get(&self) -> Self { self.clone() }
    fn validate_path(path: &str) -> Result<(), ToolkitError> {
        if accelerator_path_valid(path) { Ok(()) } else { Err(act_err(ErrorKind::Io, "accelerator map: invalid path")) }
    }
    fn entry(&self, path: &str) -> Option<AcceleratorMapEntry> { self.0.entries.borrow().get(path).cloned() }
    fn bindings(&self, path: &str) -> Vec<Rc<AcceleratorPathBinding>> {
        self.0.links.borrow().iter().filter_map(Weak::upgrade).filter(|b| b.path == path && b.installed().is_some()).collect()
    }
    fn publish(&self, entry: &AcceleratorMapEntry) {
        for b in self.bindings(&entry.path) {
            if self.entry(&entry.path).is_none_or(|c| c.key != entry.key) { break; }
            b.reconnect(entry.key);
        }
        self.0.changed.emit(entry);
    }
    fn key(&self, key: AcceleratorKey, mask: bool) -> AcceleratorKey {
        AcceleratorKey {
            keyval: key.keyval,
            modifiers: if key.keyval == 0 { 0 } else if mask { key.modifiers & self.0.policy.get_default_mod_mask() } else { key.modifiers },
        }
    }

    pub fn add_entry(&self, path: &str, key: AcceleratorKey) -> Result<(), ToolkitError> {
        Self::validate_path(path)?;
        let key = self.key(key, true);
        match self.entry(path) {
            None => {
                let entry = AcceleratorMapEntry { path: path.to_owned(), key, default_key: key, changed: false, lock_count: 0 };
                self.0.entries.borrow_mut().insert(path.to_owned(), entry.clone());
                self.publish(&entry);
            }
            Some(entry) if entry.default_key == NO_KEY && key.keyval != 0 => {
                if let Some(e) = self.0.entries.borrow_mut().get_mut(path) { e.default_key = key; }
                if !entry.changed { self.change_entry(path, key, true)?; }
            }
            Some(_) => {}
        }
        Ok(())
    }

    pub fn lookup_entry(&self, path: &str) -> Result<Option<AcceleratorMapEntry>, ToolkitError> {
        Self::validate_path(path)?;
        Ok(self.entry(path))
    }

    fn change_entry(&self, path: &str, key: AcceleratorKey, replace: bool) -> Result<bool, ToolkitError> {
        Self::validate_path(path)?;
        let (key, missing) = (self.key(key, false), self.entry(path).is_none());
        if missing { self.add_entry(path, NO_KEY)?; }
        else {
            let Some(repls) = self.change_plan(path, key, replace) else { return Ok(false); };
            for (map, p) in repls { map.change_entry(&p, NO_KEY, false)?; }
        }
        let event = {
            let mut entries = self.0.entries.borrow_mut();
            let Some(e) = entries.get_mut(path) else { return Ok(false); };
            if !missing && e.key == key { e.changed = true; return Ok(false); }
            if !missing && e.lock_count != 0 { return Ok(false); }
            e.key = key; e.changed = true; e.clone()
        };
        self.publish(&event);
        Ok(true)
    }

    fn change_plan(&self, path: &str, key: AcceleratorKey, replace: bool) -> Option<Vec<(AcceleratorMap, String)>> {
        let Some(entry) = self.entry(path) else { return Some(Vec::new()); };
        if entry.key == key { return Some(Vec::new()); }
        if entry.lock_count != 0 { return None; }
        let mut groups = Vec::new();
        for b in self.bindings(path) { if let Some(g) = b.group.upgrade() { push_group(&mut groups, g); } }
        if groups.is_empty() { return Some(Vec::new()); }
        let mut targets: Vec<AcceleratorTarget> = Vec::new();
        for g in &groups {
            for t in g.0.targets.borrow().iter().filter_map(Weak::upgrade).map(AcceleratorTarget) {
                if !targets.iter().any(|k| k.id() == t.id()) { targets.push(t); }
            }
        }
        for t in &targets {
            for g in accel_groups_from_object(t) { push_group(&mut groups, g); }
            if key.keyval != 0 && t.has_nonaccelerator(key) { return None; }
        }
        let mut repls: Vec<(AcceleratorMap, String)> = Vec::new();
        for g in &groups {
            if entry.key.keyval != 0 {
                for a in g.query(entry.key) {
                    let same = g.0.paths.borrow().get(&a.closure.id()).is_some_and(|b| Rc::ptr_eq(&b.map.0, &self.0) && b.path == path);
                    if same && a.flags.contains(AcceleratorFlags::LOCKED) { return None; }
                }
            }
            if key.keyval == 0 { continue; }
            for c in g.query(key) {
                if !replace || g.get_is_locked() || c.flags.contains(AcceleratorFlags::LOCKED) { return None; }
                if let Some(b) = g.0.paths.borrow().get(&c.closure.id()).cloned() {
                    if !repls.iter().any(|(m, p)| Rc::ptr_eq(&m.0, &b.map.0) && *p == b.path) { repls.push((b.map.clone(), b.path.clone())); }
                }
            }
        }
        for (m, p) in &repls { m.change_plan(p, NO_KEY, false)?; }
        Some(repls)
    }

    pub fn lock_path(&self, path: &str) -> Result<(), ToolkitError> {
        if self.lookup_entry(path)?.is_none() { self.add_entry(path, NO_KEY)?; }
        if let Some(e) = self.0.entries.borrow_mut().get_mut(path) { e.lock_count += 1; }
        Ok(())
    }

    pub fn add_filter(&self, pattern: &str) {
        let mut f = self.0.filters.borrow_mut();
        if !f.iter().any(|k| k == pattern) { f.push(pattern.to_owned()); }
    }

    pub fn foreach_unfiltered(&self, mut cb: impl FnMut(&AcceleratorMapEntry)) {
        for mut e in self.0.entries.borrow().values().cloned().collect::<Vec<_>>() {
            e.changed = e.differs_from_default();
            cb(&e);
        }
    }

    pub fn foreach(&self, mut cb: impl FnMut(&AcceleratorMapEntry)) {
        let filters = self.0.filters.borrow().clone();
        self.foreach_unfiltered(|e| { if !filters.iter().any(|p| unicode_glob_matches(p, &e.path)) { cb(e); } });
    }

    fn save_fd(&self, out: &mut impl std::io::Write) -> Result<(), ToolkitError> {
        let mut entries = Vec::new();
        self.foreach(|e| entries.push(e.clone()));
        out.write_all(b"; Hex Toolkit accelerator map\n")?;
        for e in entries {
            let line = format!(
                "{}(gtk_accel_path {} {})\n",
                if e.differs_from_default() { "" } else { "; " },
                accelerator_map_quote(&e.path), accelerator_map_quote(&self.0.policy.name(e.key))
            );
            out.write_all(line.as_bytes())?;
        }
        Ok(())
    }

    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<(), ToolkitError> { self.save_fd(&mut std::fs::File::create(path)?) }
    pub fn load(&self, path: impl AsRef<std::path::Path>) -> Result<(), ToolkitError> { self.load_fd(&mut std::fs::File::open(path)?) }

    pub fn load_fd(&self, input: &mut impl Read) -> Result<(), ToolkitError> {
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes)?;
        let text = accelerator_map_string(&bytes).map_err(|_| act_err(ErrorKind::Io, "accelerator map: invalid file"))?;
        let mut sc = AcceleratorMapScanner::new(text);
        while sc.peek() == Some(&MapToken::Open) {
            sc.next();
            if !matches!(sc.next(), Some(MapToken::Symbol(ref n)) if n.eq_ignore_ascii_case("gtk_accel_path")) { sc.recover(); continue; }
            let (Some(MapToken::Text(p)), Some(MapToken::Text(a))) = (sc.next(), sc.next()) else { sc.recover(); continue; };
            let (Ok(path), Ok(accel)) = (accelerator_map_string(&p), accelerator_map_string(&a)) else { sc.recover(); continue; };
            let key = self.0.policy.parse(accel).unwrap_or(NO_KEY);
            match self.add_entry(path, NO_KEY).and_then(|_| self.change_entry(path, key, true)) {
                Ok(_) => {}
                Err(ref e) if e.has_tag("accelerator map: invalid path") => {}
                Err(err) => return Err(err),
            }
            if sc.next() != Some(MapToken::Close) { sc.recover(); }
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&AcceleratorMapEntry) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }
}

fn push_group(groups: &mut Vec<AcceleratorGroup>, group: AcceleratorGroup) {
    if !groups.iter().any(|k| k.same_group(&group)) { groups.push(group); }
}

pub(crate) fn unicode_glob_matches(pattern: &str, text: &str) -> bool {
    let (pat, txt): (Vec<_>, Vec<_>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t, mut star, mut retry) = (0, 0, None, 0);
    while t < txt.len() {
        if p < pat.len() && (pat[p] == '?' || pat[p] == txt[t]) { p += 1; t += 1; }
        else if p < pat.len() && pat[p] == '*' { star = Some(p); p += 1; retry = t; }
        else if let Some(idx) = star { retry += 1; t = retry; p = idx + 1; }
        else { return false; }
    }
    while p < pat.len() && pat[p] == '*' { p += 1; }
    p == pat.len()
}

fn accelerator_map_quote(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch { '\\' => out.push_str("\\\\"), '"' => out.push_str("\\\""), '\n' => out.push_str("\\n"), '\r' => out.push_str("\\r"), '\t' => out.push_str("\\t"), _ => out.push(ch) }
    }
    out.push('"');
    out
}

fn accelerator_map_string(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
    std::str::from_utf8(&bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())])
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum MapToken { Open, Close, Symbol(String), Text(Vec<u8>), Other, Error }

struct AcceleratorMapScanner<'a> { input: &'a [u8], pos: usize, cached: Option<MapToken>, last: Option<MapToken> }

impl<'a> AcceleratorMapScanner<'a> {
    fn new(input: &'a str) -> Self {
        let b = input.as_bytes();
        Self { input: &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())], pos: 0, cached: None, last: None }
    }
    fn scan(&mut self) -> Option<MapToken> {
        loop {
            match self.input.get(self.pos).copied()? {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                b';' => while self.input.get(self.pos).is_some_and(|b| *b != b'\n') { self.pos += 1; },
                b'/' if self.input.get(self.pos + 1) == Some(&b'*') => {
                    let Some(end) = self.input[self.pos + 2..].windows(2).position(|p| p == b"*/") else { self.pos = self.input.len(); return Some(MapToken::Error); };
                    self.pos += end + 4;
                }
                b'(' => { self.pos += 1; return Some(MapToken::Open); }
                b')' => { self.pos += 1; return Some(MapToken::Close); }
                b'\'' | b'"' => {
                    let Ok((bytes, pos)) = crate::style_values::scan_quoted_bytes(self.input, self.pos) else { self.pos = self.input.len(); return Some(MapToken::Error); };
                    self.pos = pos;
                    return Some(MapToken::Text(bytes));
                }
                b if b.is_ascii_alphabetic() || b == b'_' => {
                    let s = self.pos;
                    self.pos += 1;
                    while self.input.get(self.pos).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(*c, b'_' | b'-')) { self.pos += 1; }
                    return Some(MapToken::Symbol(String::from_utf8_lossy(&self.input[s..self.pos]).into_owned()));
                }
                _ => { self.pos += 1; return Some(MapToken::Other); }
            }
        }
    }
    fn peek(&mut self) -> Option<&MapToken> { if self.cached.is_none() { self.cached = self.scan(); } self.cached.as_ref() }
    fn next(&mut self) -> Option<MapToken> { let t = self.cached.take().or_else(|| self.scan()); self.last = t.clone(); t }
    fn recover(&mut self) {
        let mut depth = match self.last.as_ref() { Some(MapToken::Open) => 2, Some(MapToken::Close) => 0, _ => 1 };
        while depth != 0 {
            match self.next() { Some(MapToken::Open) => depth += 1, Some(MapToken::Close) => depth -= 1, None => break, _ => {} }
        }
    }
}

const ACCELERATOR_LABEL_PADDING: i32 = 20;

struct AcceleratorLabelBinding { group: AcceleratorGroup, handler: HandlerId }
impl Drop for AcceleratorLabelBinding { fn drop(&mut self) { self.group.disconnect_changed(self.handler); } }

struct AcceleratorLabelWidgetBinding { widget: WeakWidgetState, handler: HandlerId, active: Rc<Cell<bool>> }
impl Drop for AcceleratorLabelWidgetBinding {
    fn drop(&mut self) { self.active.set(false); if let Some(w) = self.widget.upgrade() { w.disconnect_accel_closures_changed(self.handler); } }
}

struct AcceleratorLabelWidgetLifetime { label: Weak<AcceleratorLabelInner>, active: Rc<Cell<bool>> }
impl Drop for AcceleratorLabelWidgetLifetime {
    fn drop(&mut self) {
        if !self.active.replace(false) { return; }
        if let Some(i) = self.label.upgrade() { i.widget.take(); i.widget_binding.take(); AcceleratorLabel(i).notify("accel-widget"); }
    }
}

/// Visual presentation only. Changing this never changes a shortcut binding.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AcceleratorLabelStyle {
    /// One neutral group with a divider between keys.
    #[default]
    Segmented,
    /// Verbose modifiers with plus signs and a colored final key.
    AccentKey,
    /// Show the command alone.
    Hidden,
}

struct KeyPart {
    id: WidgetBoxChildId,
    label: Label,
    width: Cell<i32>,
}

// A single chord, either following a menu caption or inside a shortcut reference.
struct KeyRowInner {
    body: WidgetBox,
    caption: Option<Label>,
    parts: RefCell<Vec<KeyPart>>,
    style: Cell<AcceleratorLabelStyle>,
    key_accent: Cell<Option<AccentColor>>,
    key_column: Cell<i32>,
}

#[derive(Clone)]
struct KeyRow(Rc<KeyRowInner>);

struct AcceleratorLabelInner {
    row: KeyRow,
    label: Label,
    key: Cell<AcceleratorKey>,
    closure: RefCell<Option<AcceleratorClosure>>,
    widget: RefCell<Option<WeakWidgetState>>,
    binding: RefCell<Option<AcceleratorLabelBinding>>,
    widget_binding: RefCell<Option<AcceleratorLabelWidgetBinding>>,
    settings_handler: Cell<Option<HandlerId>>,
    destroy_handler: Cell<Option<HandlerId>>,
    changed: Signal<&'static str>,
}

impl Drop for AcceleratorLabelInner {
    fn drop(&mut self) {
        if let Some(h) = self.destroy_handler.take() { self.row.widget_state().disconnect_changed(h); }
        if let Some(h) = self.settings_handler.take() { self.row.widget_state().disconnect_settings_changed(h); }
    }
}

struct KeyRowClass { owner: Rc<RefCell<Weak<KeyRowInner>>>, parent: Rc<dyn WidgetClass> }

impl KeyRowClass {
    fn owner(&self) -> Option<KeyRow> { self.owner.borrow().upgrade().map(KeyRow) }
    fn caption_width(&self, w: &WidgetState, h: i32) -> WidgetAxisSize {
        let Some(owner) = self.owner() else {
            return self.parent.preferred_size(w, WidgetLayoutAxis::Horizontal, h);
        };
        let parts = owner.0.parts.borrow();
        for (i, part) in parts.iter().enumerate() {
            let text = part.label.rendered_text_width().unwrap_or_default() as i32;
            let width = if i + 1 == parts.len() { (text + 10).max(26) }
                else if owner.style() == AcceleratorLabelStyle::AccentKey { text + 5 }
                else { (text + 12).max(36) };
            part.width.set(width);
        }
        // The popup reserves the shortcut column once for all its rows.
        if let Some(label) = &owner.0.caption {
            label.widget().preferred_axis(WidgetLayoutAxis::Horizontal, h)
                .unwrap_or_else(|_| self.parent.preferred_size(w, WidgetLayoutAxis::Horizontal, h))
        } else {
            let width = parts.iter().map(|p| p.width.get()).sum();
            WidgetAxisSize { minimum: width, natural: width }
        }
    }
}

macro_rules! fwd_parent {
    ($(fn $name:ident (&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name (&self $(, $arg: $ty)*) -> $ret { self.parent.$name($($arg),*) })*
    };
}

impl WidgetClass for KeyRowClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.map(w) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.unmap(w) }
    fn preferred_size(&self, w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        if axis == WidgetLayoutAxis::Horizontal {
            self.caption_width(w, for_size)
        } else {
            self.parent.preferred_size(w, axis, for_size)
        }
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, bl: i32) -> Result<(), ToolkitError> {
        let Some(o) = self.owner() else { return self.parent.size_allocate(w, alloc, bl); };
        w.set_allocation(alloc)?;
        let (prefix, key) = o.column_widths();
        let end = key.max(o.0.key_column.get());
        let mut rect = alloc;
        let mut fits = true;
        if let Some(label) = &o.0.caption {
            let width = prefix + end;
            fits = key > 0 && alloc.width >= label.widget().preferred_axis(WidgetLayoutAxis::Horizontal, -1)?.natural + width;
            let mut caption = alloc;
            if fits {
                caption.width -= width;
                if w.direction() == WidgetLayoutDirection::RightToLeft { caption.x += width; }
                else { rect.x += caption.width + ACCELERATOR_LABEL_PADDING; }
            }
            label.widget().size_allocate_with_baseline(caption, bl)?;
        }
        let parts = o.0.parts.borrow();
        for (i, part) in parts.iter().enumerate() {
            rect.width = if !fits { 0 } else if i + 1 == parts.len() { end } else { part.width.get() };
            part.label.widget().size_allocate_with_baseline(rect, -1)?;
            rect.x += rect.width;
        }
        Ok(())
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(owner) = self.owner() else { return self.parent.draw(draw); };
        let ctx = &draw.context;
        if let Some(label) = &owner.0.caption {
            crate::container::draw_raster_child(label.widget(), ctx)
                .map_err(|e| ToolkitError::message(ErrorDomain::Label, ErrorKind::Render, e.to_string()))?;
        }
        let Some(bounds) = owner.key_bounds()? else { return Ok(false); };
        let verbose = owner.style() == AcceleratorLabelStyle::AccentKey;
        let parts = owner.0.parts.borrow();
        let first = parts[0].label.widget().allocation();
        if ctx.clip.right() <= i64::from(first.x) || ctx.clip.x() >= bounds.right() { return Ok(false); }
        let theme = crate::theme::current_theme();
        let p = theme.palette;
        let enabled = draw.widget.is_effectively_sensitive();
        let custom = owner.0.key_accent.get();
        let accent = custom.map_or(theme.resolved_accent, |c| c.resolve(theme.variant, p.surfaces.popup));
        let neutral = theme.button_face().mix(p.surfaces.popup, 0.32);
        let edge = p.borders.strong.mix(p.surfaces.popup, 0.22);
        let (face, border, ink) = if !enabled {
            (neutral, p.borders.subtle, p.text.disabled)
        } else if verbose {
            (accent.base, accent.active, accent.on_accent)
        } else if custom.is_some() {
            (accent.soft, accent.focus_ring, accent.on_soft)
        } else {
            (neutral, edge, p.text.primary)
        };
        if ctx.clip.intersection(bounds).is_some()
            && !ctx.fill_rounded_box(bounds, 4.0, face.pixel(), 1, border.pixel())? {
            ctx.fill(bounds, face.pixel())?;
        }
        for (i, part) in parts.iter().enumerate() {
            let r = part.label.widget().allocation();
            if ctx.clip.right() <= i64::from(r.x) { break; }
            if ctx.clip.x() >= i64::from(r.x + r.width) { continue; }
            if !verbose && i > 0 && bounds.height() > 6 {
                ctx.fill(PixelRect::new(r.x.into(), bounds.y() + 3, 1, bounds.height() - 6)?, border.pixel())?;
            }
            let color = if verbose && i + 1 < parts.len() && enabled { p.text.secondary } else { ink };
            part.label.draw_caption(ctx, color.profiled())?;
        }
        Ok(false)
    }
    fwd_parent! {
        fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode;
        fn has_baseline_support(&self, w: &WidgetState) -> bool;
        fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines);
        fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError>;
        fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError>;
        fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError>;
        fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError>;

        fn destroy(&self, w: &WidgetState) -> ();
    }
}

impl WidgetObject for KeyRow {
    fn widget_state(&self) -> WidgetState { self.0.body.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
}

impl KeyRow {
    fn new(caption: Option<Label>) -> Result<Self, ToolkitError> {
        let owner = Rc::new(RefCell::new(Weak::new()));
        let src = owner.clone();
        let body = WidgetBox::with_internal_class_wrapper(BoxOrientation::Horizontal, 0, move |parent| {
            Rc::new(KeyRowClass { owner: src, parent })
        });
        if let Some(label) = &caption {
            body.widget().set_constructed_type("GtkAccelLabel", "label");
            label.widget().show()?;
            body.pack_start(OwnedWidget::new(label.clone()), true, true, 0)?;
        }
        let row = Self(Rc::new(KeyRowInner {
            body, caption, parts: RefCell::default(), style: Cell::default(),
            key_accent: Cell::default(), key_column: Cell::default(),
        }));
        *owner.borrow_mut() = Rc::downgrade(&row.0);
        Ok(row)
    }

    fn style(&self) -> AcceleratorLabelStyle { self.0.style.get() }
    fn set_key_accent(&self, color: Option<AccentColor>) -> Result<(), ToolkitError> {
        if self.0.key_accent.replace(color) != color && self.0.body.widget().is_effectively_visible() { self.redraw_keys()?; }
        Ok(())
    }

    fn key_bounds(&self) -> Result<Option<PixelRect>, ToolkitError> {
        let parts = self.0.parts.borrow();
        let Some(last) = parts.last() else { return Ok(None); };
        let key = last.label.widget().allocation();
        // The widget allocator clamps a zero-width (hidden) child to one pixel.
        if key.width < last.width.get() || last.width.get() == 0 { return Ok(None); }
        let x = if self.style() == AcceleratorLabelStyle::AccentKey { key.x }
            else { parts[0].label.widget().allocation().x };
        let h = key.height.min(21);
        let y = key.y + (key.height - h) / 2;
        Ok(Some(PixelRect::new(x.into(), y.into(), (key.x + key.width - x) as u32, h as u32)?))
    }

    fn redraw_keys(&self) -> Result<(), ToolkitError> {
        if let Some(r) = self.key_bounds()? {
            let w = self.0.body.widget();
            let a = w.allocation();
            w.queue_draw_area(r.x() as i32 - a.x, r.y() as i32 - a.y, r.width() as i32, r.height() as i32)?;
        }
        Ok(())
    }
    fn column_widths(&self) -> (i32, i32) {
        let parts = self.0.parts.borrow();
        let Some((last, mods)) = parts.split_last() else { return (0, 0); };
        (ACCELERATOR_LABEL_PADDING + mods.iter().map(|m| m.width.get()).sum::<i32>(), last.width.get())
    }

    fn set_parts(&self, mut tokens: Vec<String>) -> Result<(), ToolkitError> {
        let inner = &self.0;
        if self.style() == AcceleratorLabelStyle::AccentKey
            && let Some((_, modifiers)) = tokens.split_last_mut() {
            for text in modifiers { text.push_str(" +"); }
        }
        while inner.parts.borrow().len() > tokens.len() {
            let part = inner.parts.borrow_mut().pop().unwrap();
            inner.body.remove(part.id)?;
        }
        for (i, text) in tokens.into_iter().enumerate() {
            let existing = inner.parts.borrow().get(i).map(|p| p.label.clone());
            if let Some(label) = existing {
                if label.snapshot().text.as_ref() != text { label.set_text(text)?; }
            } else {
                let label = Label::new_css_subnode(text, "GtkAccelLabelAccelerator", "accelerator");
                label.set_xalign(0.5);
                label.widget().show()?;
                let id = inner.body.pack_start(OwnedWidget::new(label.clone()), false, true, 0)?;
                inner.parts.borrow_mut().push(KeyPart { id, label, width: Cell::new(0) });
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct AcceleratorLabel(Rc<AcceleratorLabelInner>);

impl WidgetObject for AcceleratorLabel {
    fn widget_state(&self) -> WidgetState { self.0.row.widget_state() }
    fn value_interfaces(&self) -> WidgetValueInterfaces { WidgetValueInterfaces { label: Some(self.label()), ..Default::default() } }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.row.show_all_children() }
}

impl AcceleratorLabel {
    pub fn new(text: &str, _policy: AcceleratorPolicy) -> Result<Self, ToolkitError> {
        let label = Label::new(text);
        label.set_xalign(0.0);
        let row = KeyRow::new(Some(label.clone()))?;
        let inst = Self(Rc::new(AcceleratorLabelInner {
            row, label, key: Cell::new(NO_KEY),
            closure: RefCell::default(), widget: RefCell::default(), binding: RefCell::default(),
            widget_binding: RefCell::default(), settings_handler: Cell::default(),
            destroy_handler: Cell::default(), changed: Signal::new(),
        }));
        let w = Rc::downgrade(&inst.0);
        inst.0.settings_handler.set(Some(inst.widget_state().connect_settings_changed(move |_| {
            if let Some(i) = w.upgrade() { let _ = AcceleratorLabel(i).refetch(); }
        })?));
        let w = Rc::downgrade(&inst.0);
        inst.0.destroy_handler.set(Some(inst.widget_state().connect_changed(move |e| {
            if matches!(e, WidgetChange::Destroyed) && let Some(i) = w.upgrade() {
                let watched = i.widget.take().is_some();
                i.widget_binding.take(); i.binding.take();
                if watched { AcceleratorLabel(i).notify("accel-widget"); }
            }
        })?));
        Ok(inst)
    }

    pub fn label(&self) -> Label { self.0.label.clone() }
    pub fn style(&self) -> AcceleratorLabelStyle { self.0.row.style() }
    pub fn set_style(&self, style: AcceleratorLabelStyle) -> Result<(), ToolkitError> {
        if self.0.row.0.style.replace(style) == style { return Ok(()); }
        self.synchronize()?;
        // A single key has no modifier text to trigger a layout change.
        if self.0.row.0.parts.borrow().len() == 1 { self.0.row.redraw_keys()?; }
        Ok(())
    }
    pub fn key_accent(&self) -> Option<AccentColor> { self.0.row.0.key_accent.get() }
    /// Tint the segmented group or fill the final key in AccentKey mode.
    /// None restores the theme default without changing any other control.
    pub fn set_key_accent(&self, color: Option<AccentColor>) -> Result<(), ToolkitError> {
        self.0.row.set_key_accent(color)
    }

    pub(crate) fn column_widths(&self) -> (i32, i32) { self.0.row.column_widths() }

    pub(crate) fn set_key_column(&self, width: i32) { self.0.row.0.key_column.set(width); }
    fn get_accel_widget(&self) -> Option<WidgetState> { self.0.widget.borrow().as_ref().and_then(|w| w.upgrade()) }
    fn notify(&self, name: &'static str) { self.0.changed.emit(&name); }
    pub fn refetch(&self) -> Result<bool, ToolkitError> { self.synchronize()?; Ok(false) }
    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect_changed(&self, h: HandlerId) -> bool { self.0.changed.disconnect(h) }
    pub fn set_accel(&self, key: AcceleratorKey) -> Result<(), ToolkitError> {
        if self.0.key.replace(key) == key { return Ok(()); }
        self.synchronize()?;
        self.notify("accel");
        Ok(())
    }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        use crate::settings::SettingValue;
        let inner = &self.0;
        let mut tokens = Vec::new();
        if self.style() != AcceleratorLabelStyle::Hidden
            && !matches!(self.widget_state().bound_settings()?.map(|s| s.get("gtk-enable-accels")), Some(Ok(SettingValue::Boolean(false))))
        {
            let manual = inner.key.get();
            let closure = inner.closure.borrow();
            let binding = (manual.keyval != 0).then_some(manual).or_else(|| {
                let c = closure.as_ref()?;
                c.group()?.find(|e| e.closure.id() == c.id())
                    .filter(|e| e.flags.contains(AcceleratorFlags::VISIBLE)).map(|e| e.key)
            });
            if let Some(key) = binding {
                // Use the binding itself so a literal '+' remains a single key.
                for (mask, name) in ACCEL_MODIFIER_NAMES {
                    if key.modifiers & mask != 0 {
                        tokens.push(name.to_owned());
                    }
                }
                let name = accelerator_get_label(AcceleratorKey { modifiers: 0, ..key });
                if !name.is_empty() { tokens.push(name); }
            } else if closure.is_some() { tokens.push("-/-".to_owned()); }
        }
        inner.row.set_parts(tokens)
    }

    pub(crate) fn set_accel_widget(&self, widget: Option<&WidgetState>) -> Result<(), ToolkitError> {
        if match (self.get_accel_widget(), widget) { (None, None) => true, (Some(a), Some(b)) => a.shares_state_with(b), _ => false } { return Ok(()); }
        self.0.widget_binding.take();
        let had = self.get_accel_widget().is_some();
        self.0.widget.take();
        if had { self.set_accel_closure(None)?; }
        if let Some(w) = widget {
            let active = Rc::new(Cell::new(true));
            let lt = AcceleratorLabelWidgetLifetime { label: Rc::downgrade(&self.0), active: active.clone() };
            let h = w.connect_accel_closures_changed(move |_| {
                if lt.active.get() { if let Some(i) = lt.label.upgrade() { let _ = AcceleratorLabel(i).refetch_widget_closure(); } }
            })?;
            self.0.widget.replace(Some(w.downgrade()));
            self.0.widget_binding.replace(Some(AcceleratorLabelWidgetBinding { widget: w.downgrade(), handler: h, active }));
            self.refetch_widget_closure()?;
        }
        self.notify("accel-widget");
        Ok(())
    }

    fn refetch_widget_closure(&self) -> Result<(), ToolkitError> {
        let Some(w) = self.get_accel_widget() else { return Ok(()); };
        self.set_accel_closure(w.list_accel_closures().into_iter().next())
    }

    pub(crate) fn set_accel_closure(&self, closure: Option<AcceleratorClosure>) -> Result<(), ToolkitError> {
        if closure.as_ref().is_some_and(|c| c.group().is_none()) { return Err(lbl_err(ErrorKind::Stale, "accelerator label: detached closure")); }
        if match (self.0.closure.borrow().as_ref(), closure.as_ref()) { (None, None) => true, (Some(a), Some(b)) => a.id() == b.id(), _ => false } { return Ok(()); }
        let binding = closure.as_ref().and_then(|c| {
            let group = c.group()?;
            let (w, obs) = (Rc::downgrade(&self.0), c.id());
            let h = group.connect_changed(move |ch| { if ch.entry.closure.id() == obs { if let Some(i) = w.upgrade() { let _ = AcceleratorLabel(i).refetch(); } } });
            Some(AcceleratorLabelBinding { group, handler: h })
        });
        self.0.binding.replace(binding);
        self.0.closure.replace(closure);
        self.refetch()?;
        self.notify("accel-closure");
        Ok(())
    }
}

const BINDING_NATIVE_MODIFIERS: u32 = ACCEL_MOD2 | ACCEL_MOD3 | ACCEL_MOD4 | ACCEL_MOD5;
const BINDING_VIRTUAL_MODIFIERS: u32 = ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;

#[derive(Clone, Debug, PartialEq)]
pub enum BindingArgument { Integer(i64), Double(f64), String(String), Identifier(String), Boolean(bool) }
#[derive(Clone, Debug, PartialEq)]
pub struct BindingSignal { pub name: String, pub arguments: Vec<BindingArgument> }

pub trait BindingTarget {
    fn emit_binding_action(&self, signal: &BindingSignal) -> Result<bool, ToolkitError>;
    fn binding_sets(&self) -> Vec<String>;
    fn binding_sets_result(&self) -> Result<Vec<String>, ToolkitError> { Ok(self.binding_sets()) }
}

struct BindingEntryInner { signals: RefCell<Vec<BindingSignal>>, skipped: Cell<bool>, removed: Cell<bool> }
#[derive(Clone)]
pub(crate) struct BindingEntry(Rc<BindingEntryInner>);
struct BindingSetInner { name: String, policy: AcceleratorPolicy, entries: RefCell<BTreeMap<AcceleratorKey, BindingEntry>> }
#[derive(Clone)]
pub struct BindingSet(Rc<BindingSetInner>);
#[derive(Clone)]
pub struct BindingRegistry { policy: AcceleratorPolicy, sets: Rc<RefCell<BTreeMap<String, BindingSet>>> }
struct BindingMatch { set: BindingSet, entry: BindingEntry, key: AcceleratorKey }

fn binding_hash_symbol(key: AcceleratorKey) -> u32 {
    if key.modifiers & ACCEL_SHIFT == 0 { key.keyval }
    else if key.keyval == 0xff09 { 0xfe20 }
    else { crate::keysym::upper_keyval(key.keyval) }
}

pub(crate) struct AcceleratorPhysicalLookup<'a> {
    keymap: &'a GdkKeymap, physical: Vec<(GdkKeymapKey, u32)>, translation: GdkKeyTranslation,
    state: u32, mask: u32, group: u8, shift_group: u32, group_is_modifier: bool,
}

impl<'a> AcceleratorPhysicalLookup<'a> {
    pub(crate) fn symbol(key: AcceleratorKey) -> u32 { binding_hash_symbol(key) }

    pub fn new(keymap: &'a GdkKeymap, keycode: u32, mut state: u32, group: u8, mut mask: u32) -> Result<Option<Self>, ToolkitError> {
        keymap.mapping_revision().map_err(|_| act_err(ErrorKind::Stale, "binding: stale keymap"))?;
        mask &= !ACCEL_RELEASE; state &= !ACCEL_LOCK;
        let shift_group = keymap.get_modifier_mask(GdkModifierIntent::ShiftGroup);
        let (group_is_modifier, group_disabled) = (mask & shift_group != 0, mask & state & shift_group != 0);
        let Some(mut tr) = keymap.translate_keyboard_state(keycode, if group_disabled { state & !shift_group } else { state }, if group_disabled { 0 } else { group }) else { return Ok(None); };
        if group_disabled { tr.effective_group = 1; tr.consumed_modifiers &= !shift_group; }
        keymap.map_virtual_modifiers(&mut mask);
        keymap.add_virtual_modifiers(&mut state);
        Ok(Some(Self { keymap, physical: keymap.get_entries_for_keycode(keycode), translation: tr, state, mask, group, shift_group, group_is_modifier }))
    }

    pub(crate) fn classify(&self, key: AcceleratorKey) -> Option<bool> {
        let sym = binding_hash_symbol(key);
        if !self.physical.iter().any(|(_, v)| *v == sym) { return None; }
        let mut mods = key.modifiers & !ACCEL_RELEASE;
        if !self.keymap.map_virtual_modifiers(&mut mods) { return None; }
        let rel = !self.translation.consumed_modifiers & self.mask;
        if mods & rel & !BINDING_VIRTUAL_MODIFIERS != self.state & rel & !BINDING_VIRTUAL_MODIFIERS
            && mods & rel & !BINDING_NATIVE_MODIFIERS != self.state & rel & !BINDING_NATIVE_MODIFIERS { return None; }
        if self.translation.keyval == sym && (!self.group_is_modifier || self.state & self.shift_group == key.modifiers & self.shift_group) { return Some(true); }
        self.physical.iter().any(|(p, v)| *v == sym && p.level == self.translation.level && (!self.group_is_modifier || p.group == self.translation.effective_group)).then_some(false)
    }

    pub(crate) fn fuzzy_shadowed(&self, keys: impl IntoIterator<Item = AcceleratorKey>) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        keys.into_iter().any(|k| { let sym = binding_hash_symbol(k); seen.insert(sym) && self.keymap.get_entries_for_keyval(sym).iter().any(|p| p.group == self.group) })
    }
}

pub fn bindings_activate(w: &WidgetState, keyval: u32, mods: u32) -> Result<bool, ToolkitError> { w.bindings_activate(keyval, mods) }
pub fn bindings_activate_event(w: &WidgetState, ev: &GdkEvent) -> Result<bool, ToolkitError> { w.bindings_activate_event(ev) }
fn key_event_release(ev: &GdkEvent) -> Option<bool> {
    match ev.get_event_type() { GdkEventType::KeyPress => Some(false), GdkEventType::KeyRelease => Some(true), _ => None }
}

impl BindingRegistry {
    pub fn new(policy: AcceleratorPolicy) -> Self { Self { policy, sets: Rc::new(RefCell::new(BTreeMap::new())) } }
    pub fn find(&self, name: &str) -> Option<BindingSet> { self.sets.borrow().get(name).cloned() }

    pub(crate) fn new_set(&self, name: &str) -> Result<BindingSet, ToolkitError> {
        if name.is_empty() { return Err(act_err(ErrorKind::InvalidText, "binding: invalid name")); }
        let mut sets = self.sets.borrow_mut();
        if sets.contains_key(name) { return Err(act_err(ErrorKind::AlreadyAttached, "binding: duplicate set")); }
        let set = BindingSet(Rc::new(BindingSetInner { name: name.to_owned(), policy: self.policy.clone(), entries: RefCell::new(BTreeMap::new()) }));
        sets.insert(name.to_owned(), set.clone());
        Ok(set)
    }

    pub fn activate(&self, target: &dyn BindingTarget, keyval: u32, mods: u32) -> Result<bool, ToolkitError> {
        for name in target.binding_sets_result()? {
            let Some(set) = self.find(&name) else { continue; };
            let (handled, skipped) = set.activate_decision(target, keyval, mods, false)?;
            if skipped || handled { return Ok(handled); }
        }
        Ok(false)
    }

    pub(crate) fn activate_event(&self, target: &dyn BindingTarget, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let GdkEventPayload::Key { keyval, state, .. } = ev.payload() else { return Ok(false); };
        let Some(rel) = key_event_release(ev) else { return Ok(false); };
        self.activate(target, *keyval, *state | if rel { ACCEL_RELEASE } else { 0 })
    }

    pub(crate) fn activate_with_keymap(&self, target: &dyn BindingTarget, km: &GdkKeymap, keyval: u32, mods: u32) -> Result<bool, ToolkitError> {
        km.mapping_revision().map_err(|_| act_err(ErrorKind::Stale, "binding: stale keymap"))?;
        if keyval == 0 || km.get_entries_for_keyval(keyval).is_empty() { return Ok(false); }
        let exp = mods & (self.policy.get_default_mod_mask() & !ACCEL_RELEASE);
        let mut matches = Vec::new();
        for set in self.sets.borrow().values() {
            for (k, e) in set.0.entries.borrow().iter() {
                if binding_hash_symbol(*k) == keyval && k.modifiers & !ACCEL_RELEASE == exp {
                    matches.push(BindingMatch { set: set.clone(), entry: e.clone(), key: *k });
                }
            }
        }
        self.activate_matches(target, matches, mods & ACCEL_RELEASE != 0)
    }

    pub(crate) fn activate_event_with_keymap(&self, target: &dyn BindingTarget, km: &GdkKeymap, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let GdkEventPayload::Key { hardware_keycode, state, group, .. } = ev.payload() else { return Ok(false); };
        let Some(rel) = key_event_release(ev) else { return Ok(false); };
        let disp = km.get_display();
        if ev.get_screen().is_some_and(|s| *s.display() != disp) || ev.get_device().is_some_and(|d| d.get_display() != disp) {
            return Err(act_err(ErrorKind::InvalidArgument, "binding: display mismatch"));
        }
        let Some(lk) = AcceleratorPhysicalLookup::new(km, u32::from(*hardware_keycode), *state, *group, self.policy.get_default_mod_mask())? else { return Ok(false); };
        let (mut matches, mut exact) = (Vec::new(), false);
        for set in self.sets.borrow().values() {
            for (k, e) in set.0.entries.borrow().iter() {
                match lk.classify(*k) {
                    Some(true) if !exact => { matches.clear(); exact = true; }
                    Some(true) => {}
                    Some(false) if !exact => {}
                    _ => continue,
                }
                matches.push(BindingMatch { set: set.clone(), entry: e.clone(), key: *k });
            }
        }
        if !exact {
            if lk.fuzzy_shadowed(matches.iter().map(|c| c.key)) { return Ok(false); }
            matches.sort_by_key(|c| binding_hash_symbol(c.key));
        }
        self.activate_matches(target, matches, rel)
    }

    fn activate_matches(&self, target: &dyn BindingTarget, mut matches: Vec<BindingMatch>, rel: bool) -> Result<bool, ToolkitError> {
        if matches.is_empty() { return Ok(false); }
        matches.sort_by_key(|c| (c.key.modifiers & !ACCEL_RELEASE).count_ones());
        for name in target.binding_sets_result()? {
            let Some(c) = matches.iter().find(|c| c.set.name() == name) else { continue; };
            if (c.key.modifiers & ACCEL_RELEASE != 0) != rel || c.entry.0.removed.get() { continue; }
            let (handled, skipped) = c.entry.activate_decision(target, false)?;
            if skipped || handled { return Ok(handled); }
        }
        Ok(false)
    }
}

impl BindingSet {
    pub fn name(&self) -> &str { &self.0.name }
    fn key(&self, kv: u32, m: u32) -> AcceleratorKey {
        AcceleratorKey { keyval: lower_keyval(kv), modifiers: m & (self.0.policy.get_default_mod_mask() | ACCEL_RELEASE) }
    }
    pub(crate) fn add_signal(&self, kv: u32, m: u32, name: &str, args: &[BindingArgument]) {
        let entry = self.0.entries.borrow_mut().entry(self.key(kv, m)).or_insert_with(|| BindingEntry::new(false)).clone();
        entry.0.signals.borrow_mut().push(BindingSignal { name: name.to_owned(), arguments: args.to_vec() });
    }
    pub fn skip(&self, kv: u32, m: u32) {
        if let Some(old) = self.0.entries.borrow_mut().insert(self.key(kv, m), BindingEntry::new(true)) { old.0.removed.set(true); }
    }
    fn activate_decision(&self, t: &dyn BindingTarget, kv: u32, m: u32, direct: bool) -> Result<(bool, bool), ToolkitError> {
        match self.0.entries.borrow().get(&self.key(kv, m)).cloned() { Some(e) => e.activate_decision(t, direct), None => Ok((false, false)) }
    }
}

impl BindingEntry {
    fn new(skipped: bool) -> Self { Self(Rc::new(BindingEntryInner { signals: RefCell::new(Vec::new()), skipped: Cell::new(skipped), removed: Cell::new(false) })) }
    fn activate_decision(&self, target: &dyn BindingTarget, direct: bool) -> Result<(bool, bool), ToolkitError> {
        if self.0.removed.get() { return Ok((false, false)); }
        if self.0.skipped.get() && !direct { return Ok((false, true)); }
        let (mut handled, mut i) = (false, 0);
        while !self.0.removed.get() {
            let Some(sig) = self.0.signals.borrow().get(i).cloned() else { break; };
            handled |= target.emit_binding_action(&sig)?;
            i += 1;
        }
        Ok((handled, false))
    }
}

const SHORTCUT_LABEL_SPACING: i16 = 6;

struct ShortcutLabelInner {
    body: WidgetBox,
    accelerator: RefCell<Option<String>>,
    translations: RefCell<TranslationContext>,
    policy: AcceleratorPolicy,
    style: Cell<AcceleratorLabelStyle>,
    key_accent: Cell<Option<AccentColor>>,
}

/// Keyboard shortcut for help views. A space separates alternatives, `...`
/// denotes a range, `+` a sequence and `&` simultaneous chords.
#[derive(Clone)]
pub struct ShortcutLabel(Rc<ShortcutLabelInner>);

impl WidgetObject for ShortcutLabel {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
}

enum ShortcutPart {
    Chord(Vec<String>),
    Separator(&'static str),
}

impl ShortcutLabel {
    pub fn new(accel: Option<&str>, policy: AcceleratorPolicy) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Horizontal, SHORTCUT_LABEL_SPACING);
        body.widget().set_direction(Some(WidgetLayoutDirection::LeftToRight))?;
        body.widget().set_constructed_type("GtkShortcutLabel", "box");
        let label = Self(Rc::new(ShortcutLabelInner {
            body, policy, accelerator: RefCell::default(), translations: RefCell::new(TranslationContext::new()),
            style: Cell::default(), key_accent: Cell::default(),
        }));
        label.set_accelerator(accel)?;
        Ok(label)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn get_accelerator(&self) -> Option<String> { self.0.accelerator.borrow().clone() }
    pub fn set_accelerator(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.accelerator.borrow().as_deref() == value { return Ok(()); }
        let parts = self.parse(value)?;
        self.0.accelerator.replace(value.map(str::to_owned));
        self.update(parts)
    }

    pub fn style(&self) -> AcceleratorLabelStyle { self.0.style.get() }
    pub fn set_style(&self, style: AcceleratorLabelStyle) -> Result<(), ToolkitError> {
        if self.style() == style { return Ok(()); }
        self.0.style.set(style);
        self.refresh()
    }

    pub fn key_accent(&self) -> Option<AccentColor> { self.0.key_accent.get() }
    /// Tint each segmented chord or just its last key. None restores the theme.
    pub fn set_key_accent(&self, color: Option<AccentColor>) -> Result<(), ToolkitError> {
        if self.0.key_accent.replace(color) == color { return Ok(()); }
        for child in self.0.body.show_all_children()? {
            if let Some(row) = child.downcast_ref::<KeyRow>() { row.set_key_accent(color)?; }
        }
        Ok(())
    }

    fn refresh(&self) -> Result<(), ToolkitError> {
        if self.0.accelerator.borrow().is_none() { return Ok(()); }
        let parts = self.parse(self.0.accelerator.borrow().as_deref())?;
        self.update(parts)
    }

    fn parse(&self, value: Option<&str>) -> Result<Vec<ShortcutPart>, ToolkitError> {
        let mut parts = Vec::new();
        let tr = self.0.translations.borrow();
        let translate = |s: &str| tr.translate_with_context(Some(GTK_COMPAT_TRANSLATION_DOMAIN), "keyboard label", s);
        let error = |e| ToolkitError::message(ErrorDomain::Label, ErrorKind::Io, format!("shortcut label: translation: {e:?}"));
        for (a, alt) in value.unwrap_or_default().split_whitespace().enumerate() {
            if a != 0 { parts.push(ShortcutPart::Separator("/")); }
            for (r, end) in alt.splitn(2, "...").enumerate() {
                if r != 0 { parts.push(ShortcutPart::Separator("⋯")); }
                for seq in end.split('+') {
                    for (i, chord) in seq.split('&').enumerate() {
                        if i != 0 { parts.push(ShortcutPart::Separator("+")); }
                        let key = self.0.policy.parse(chord)?;
                        if key == NO_KEY { return Err(act_err(ErrorKind::InvalidText, "accelerator: invalid syntax")); }
                        let mut caps = Vec::new();
                        for (mask, name) in ACCEL_MODIFIER_NAMES {
                            if key.modifiers & mask != 0 {
                                caps.push(translate(name).map_err(error)?);
                            }
                        }
                        if key.keyval != 0 { caps.push(shortcut_key_caption(key.keyval, &translate).map_err(error)?); }
                        parts.push(ShortcutPart::Chord(caps));
                    }
                }
            }
        }
        Ok(parts)
    }

    fn update(&self, mut parts: Vec<ShortcutPart>) -> Result<(), ToolkitError> {
        if self.style() == AcceleratorLabelStyle::Hidden { parts.clear(); }
        // Pack from the trailing edge so a size group aligns the final keys.
        let body = &self.0.body;
        let mut old = body.snapshot().children.into_iter();
        for part in parts.into_iter().rev() {
            let next = old.as_slice().first().map(|c| &c.object);
            let child = match part {
                ShortcutPart::Chord(caps) => {
                    let existing = next.and_then(|c| c.downcast_ref::<KeyRow>());
                    let row = match existing { Some(r) => r.clone(), None => KeyRow::new(None)? };
                    let changed = row.0.style.replace(self.style()) != self.style();
                    row.0.key_accent.set(self.key_accent());
                    row.set_parts(caps)?;
                    if existing.is_some() {
                        if changed && row.widget_state().is_effectively_visible() { row.widget_state().queue_draw()?; }
                        old.next();
                        continue;
                    }
                    OwnedWidget::new(row)
                }
                ShortcutPart::Separator(text) => {
                    if let Some(label) = next.and_then(|c| c.downcast_ref::<Label>()) {
                        if label.snapshot().text.as_ref() != text { label.set_text(text)?; }
                        old.next();
                        continue;
                    }
                    let label = Label::new(text);
                    label.widget().get_style_context().map_err(section_service)?.add_class("dim-label").map_err(section_service)?;
                    OwnedWidget::new(label)
                }
            };
            for c in old.by_ref() { body.remove(c.id)?; }
            child.widget_state().show()?;
            body.pack_end(child, false, true, 0)?;
        }
        for c in old { body.remove(c.id)?; }
        Ok(())
    }
}

fn shortcut_key_caption(key: u32, translate: &dyn Fn(&str) -> Result<String, LocaleError>) -> Result<String, LocaleError> {
    if let Some(ch) = keyval_to_unicode(key).filter(|c| c.is_ascii_graphic()) {
        return if ch == '\\' { translate("Backslash") } else { Ok(ch.to_ascii_uppercase().to_string()) };
    }
    let name = keyval_name(lower_keyval(key)).unwrap_or_default();
    Ok(match name.as_str() {
        "Left" => "←".to_owned(), "Right" => "→".to_owned(), "Up" => "↑".to_owned(), "Down" => "↓".to_owned(),
        "space" => "␣".to_owned(), "Return" => "⏎".to_owned(), "" => String::new(),
        s if s.chars().nth(1).is_none() => s.to_uppercase(),
        n => translate(n)?,
    })
}

#[derive(Clone)]
pub enum ShortcutsShortcutValue {
    Subtitle(Option<String>), Boolean(bool), Direction(ShortcutDirection), Kind(ShortcutType),
    Icon(Option<Arc<ImageGicon>>), SizeGroup(Option<SizeGroup>), ActionName(Option<String>),
    Accelerator(Option<String>), Title(String),
}

#[derive(Default)]
struct ShortcutsShortcutState {
    subtitle_set: bool, icon_set: bool, direction: ShortcutDirection, kind: ShortcutType,
    action_name: Option<String>,
}

struct ShortcutSizeBinding { group: SizeGroup, members: Vec<SizeGroupWidgetId> }
impl Drop for ShortcutSizeBinding { fn drop(&mut self) { for m in self.members.drain(..) { let _ = self.group.remove_widget(m); } } }

struct ShortcutsShortcutInner {
    body: WidgetBox, shortcut: ShortcutLabel, title: Label, text_body: WidgetBox, subtitle: OnceCell<Label>, image: OnceCell<Image>,
    state: RefCell<ShortcutsShortcutState>, accelerator_group: RefCell<Option<ShortcutSizeBinding>>,
    title_group: RefCell<Option<ShortcutSizeBinding>>, direction_handler: Cell<Option<HandlerId>>,
}
impl Drop for ShortcutsShortcutInner {
    fn drop(&mut self) { if let Some(h) = self.direction_handler.take() { self.body.widget().disconnect_direction_changed(h); } }
}

#[derive(Clone)]
pub struct ShortcutsShortcut(Rc<ShortcutsShortcutInner>);

impl WidgetObject for ShortcutsShortcut {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { WidgetObject::show_all_children(&self.0.body) }
}

fn pack_start(parent: &WidgetBox, child: impl WidgetObject + 'static, expand: bool) -> Result<(), ToolkitError> {
    parent.pack_start(OwnedWidget::new(child), expand, true, 0)?; Ok(())
}

impl ShortcutsShortcut {
    pub fn new(accel: Option<&str>, title: &str, policy: AcceleratorPolicy) -> Result<Self, ToolkitError> {
        Self::with_keys(ShortcutLabel::new(accel, policy)?, title)
    }

    fn with_keys(shortcut: ShortcutLabel, title: &str) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Horizontal, 20);
        body.widget().set_size_request(-1, 24);
        body.widget().set_constructed_type("GtkShortcutsShortcut", "shortcut");
        let title = Label::new(title);
        let text_body = WidgetBox::new(BoxOrientation::Vertical, 0);
        shortcut.widget().set_no_show_all(true)?;
        shortcut.widget().show()?;
        title.widget().show()?;
        title.set_xalign(0.0);
        text_body.widget().show()?;
        text_body.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        pack_start(&text_body, title.clone(), false)?;
        pack_start(&body, shortcut.clone(), false)?;
        pack_start(&body, text_body.clone(), true)?;
        let owner = Self(Rc::new(ShortcutsShortcutInner {
            body, shortcut, title, text_body, subtitle: OnceCell::new(), image: OnceCell::new(),
            state: RefCell::new(ShortcutsShortcutState::default()),
            accelerator_group: RefCell::new(None), title_group: RefCell::new(None),
            direction_handler: Cell::new(None),
        }));
        let w = Rc::downgrade(&owner.0);
        owner.0.direction_handler.set(Some(owner.widget().connect_direction_changed(move |_| {
            if let Some(i) = w.upgrade() { let _ = ShortcutsShortcut(i).apply_direction_filter(); }
        })?));
        Ok(owner)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn body(&self) -> WidgetBox { self.0.body.clone() }
    pub fn shortcut_label(&self) -> ShortcutLabel { self.0.shortcut.clone() }
    // Plain keyboard shortcuts need neither a gesture image nor a second line.
    fn icon_image(&self) -> Result<&Image, ToolkitError> {
        if let Some(image) = self.0.image.get() { return Ok(image); }
        let image = Image::new();
        image.widget().set_no_show_all(true)?;
        image.set_icon_provider(Some(Rc::new(ShortcutGestureIconProvider { widget: image.widget().downgrade() })))?;
        let id = self.0.body.pack_start(OwnedWidget::new(image.clone()), false, true, 0)?;
        self.0.body.reorder_child(id, 1)?;
        if let Some(binding) = self.0.accelerator_group.borrow_mut().as_mut() {
            binding.members.push(binding.group.add_widget(&image.widget())?);
        }
        Ok(self.0.image.get_or_init(|| image))
    }

    fn set_subtitle(&self, text: Option<String>) -> Result<(), ToolkitError> {
        let text = text.unwrap_or_default();
        let visible = !text.is_empty();
        if let Some(label) = self.0.subtitle.get() {
            label.set_text(text)?;
            label.widget().set_visible(visible)?;
        } else if visible {
            let label = Label::new(text);
            label.set_xalign(0.0);
            label.widget().set_no_show_all(true)?;
            label.widget().get_style_context()?.add_class("dim-label")?;
            label.widget().show()?;
            pack_start(&self.0.text_body, label.clone(), false)?;
            let _ = self.0.subtitle.set(label);
        }
        Ok(())
    }

    pub(crate) fn search_result(&self) -> Result<Self, ToolkitError> {
        let source = &self.0.shortcut;
        let keys = ShortcutLabel::new(None, source.0.policy.clone())?;
        keys.0.translations.replace(source.0.translations.borrow().clone());
        keys.0.style.set(source.style());
        keys.0.key_accent.set(source.key_accent());
        keys.set_accelerator(source.get_accelerator().as_deref())?;
        let copy = Self::with_keys(keys, &self.0.title.label())?;
        let state = self.0.state.borrow();
        copy.set_property("action-name", ShortcutsShortcutValue::ActionName(state.action_name.clone()))?;
        copy.set_property("direction", ShortcutsShortcutValue::Direction(state.direction))?;
        if state.kind != ShortcutType::Accelerator {
            copy.set_property("shortcut-type", ShortcutsShortcutValue::Kind(state.kind))?;
        }
        if state.icon_set && let Some(image) = self.0.image.get() {
            copy.icon_image()?.set_icon_provider(image.icon_provider())?;
            copy.set_property("icon", self.property("icon")?)?;
        }
        if state.subtitle_set { copy.set_property("subtitle", self.property("subtitle")?)?; }
        copy.widget().set_no_show_all(true)?;
        Ok(copy)
    }

    pub fn property(&self, name: &str) -> Result<ShortcutsShortcutValue, ToolkitError> {
        use ShortcutsShortcutValue as V;
        let s = self.0.state.borrow();
        let sg = |b: &RefCell<Option<ShortcutSizeBinding>>| V::SizeGroup(b.borrow().as_ref().map(|x| x.group.clone()));
        Ok(match name {
            "accelerator" => V::Accelerator(self.0.shortcut.get_accelerator()), "title" => V::Title(self.0.title.label()),
            "subtitle" => V::Subtitle(Some(self.0.subtitle.get().map(Label::label).unwrap_or_default())), "subtitle-set" => V::Boolean(s.subtitle_set),
            "icon-set" => V::Boolean(s.icon_set), "icon" => V::Icon(self.0.image.get().and_then(|i| i.get_gicon().0)),
            "direction" => V::Direction(s.direction), "shortcut-type" => V::Kind(s.kind),
            "action-name" => V::ActionName(s.action_name.clone()),
            "accel-size-group" => sg(&self.0.accelerator_group), "title-size-group" => sg(&self.0.title_group),
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        })
    }

    pub fn set_property(&self, name: &str, value: ShortcutsShortcutValue) -> Result<(), ToolkitError> {
        use ShortcutsShortcutValue as V;
        self.widget().ensure_live()?;
        let mut pending = Vec::new();
        let prop = match (name, value) {
            ("accelerator", V::Accelerator(t)) => { self.0.shortcut.set_accelerator(t.as_deref())?; "accelerator" }
            ("title", V::Title(t)) => { self.0.title.set_text(t)?; "title" }
            ("subtitle", V::Subtitle(t)) => {
                let exp = t.as_ref().is_some_and(|s| !s.is_empty());
                self.set_subtitle(t)?;
                self.set_subtitle_override(exp, &mut pending)?;
                "subtitle"
            }
            ("subtitle-set", V::Boolean(v)) => { self.set_subtitle_override(v, &mut pending)?; "subtitle-set" }
            ("icon-set", V::Boolean(v)) => { self.set_icon_override(v, &mut pending)?; "icon-set" }
            ("icon", V::Icon(icon)) => {
                let exp = icon.is_some();
                self.icon_image()?.set_from_gicon(icon, crate::icon_set::IconSize::DIALOG)?;
                self.set_icon_override(exp, &mut pending)?;
                "icon"
            }
            ("direction", V::Direction(d)) => {
                if self.0.state.borrow().direction == d { return Ok(()); }
                self.0.state.borrow_mut().direction = d;
                self.apply_direction_filter()?;
                "direction"
            }
            ("shortcut-type", V::Kind(k)) => {
                if self.0.state.borrow().kind == k { return Ok(()); }
                self.0.state.borrow_mut().kind = k;
                self.update_default_subtitle(&mut pending)?;
                self.update_default_icon()?;
                let accel = k == ShortcutType::Accelerator;
                self.0.shortcut.widget().set_visible(accel)?;
                self.icon_image()?.widget().set_visible(!accel)?;
                "shortcut-type"
            }
            ("action-name", V::ActionName(n)) => { self.0.state.borrow_mut().action_name = n; "action-name" }
            ("accel-size-group", V::SizeGroup(g)) => { self.set_shortcut_size_group(true, g)?; "accel-size-group" }
            ("title-size-group", V::SizeGroup(g)) => { self.set_shortcut_size_group(false, g)?; "title-size-group" }
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        };
        push_unique(&mut pending, prop);
        for p in pending.into_iter().rev() { self.body().widget().notify_property(p); }
        Ok(())
    }

    fn set_subtitle_override(&self, exp: bool, pending: &mut Vec<&'static str>) -> Result<(), ToolkitError> {
        if self.0.state.borrow().subtitle_set != exp { self.0.state.borrow_mut().subtitle_set = exp; push_unique(pending, "subtitle-set"); }
        self.update_default_subtitle(pending)
    }

    fn update_default_subtitle(&self, pending: &mut Vec<&'static str>) -> Result<(), ToolkitError> {
        let msg = { let s = self.0.state.borrow(); if s.subtitle_set { return Ok(()); } s.kind.artwork().map(|a| a.subtitle) };
        let tr = self.0.shortcut.0.translations.borrow().clone();
        let text = msg.map(|m| tr.translate(Some(GTK_COMPAT_TRANSLATION_DOMAIN), m)).transpose()
            .map_err(|e| ToolkitError::message(ErrorDomain::Label, ErrorKind::Io, format!("shortcut label: translation: {e:?}")))?;
        self.set_subtitle(text)?;
        push_unique(pending, "subtitle");
        Ok(())
    }

    fn set_icon_override(&self, exp: bool, pending: &mut Vec<&'static str>) -> Result<(), ToolkitError> {
        if self.0.state.borrow().icon_set != exp { self.0.state.borrow_mut().icon_set = exp; push_unique(pending, "icon-set"); }
        self.update_default_icon()
    }

    fn update_default_icon(&self) -> Result<(), ToolkitError> {
        let name = { let s = self.0.state.borrow(); if s.icon_set { return Ok(()); } s.kind.artwork().map(|a| a.name) };
        if let Some(name) = name {
            let names: Arc<[Arc<str>]> = Arc::from([Arc::from(name)]);
            let image = self.icon_image()?;
            image.set_from_gicon(Some(Arc::new(ImageGicon::Themed(names))), crate::icon_set::IconSize::DIALOG)?;
            image.set_pixel_size(64)?;
        }
        Ok(())
    }

    pub(crate) fn matches_direction(&self, direction: WidgetLayoutDirection) -> bool {
        use WidgetLayoutDirection as D;
        matches!((self.0.state.borrow().direction, direction),
            (ShortcutDirection::Both, _) | (ShortcutDirection::LeftToRight, D::LeftToRight) | (ShortcutDirection::RightToLeft, D::RightToLeft))
    }

    fn apply_direction_filter(&self) -> Result<(), ToolkitError> {
        let vis = self.matches_direction(self.widget().direction());
        self.widget().set_visible(vis)?;
        self.widget().set_no_show_all(!vis)?;
        Ok(())
    }

    fn set_shortcut_size_group(&self, accel: bool, group: Option<SizeGroup>) -> Result<(), ToolkitError> {
        let target = if accel { &self.0.accelerator_group } else { &self.0.title_group };
        if target.borrow().as_ref().map(|b| b.group.id()) == group.as_ref().map(|g| g.id()) { return Ok(()); }
        let repl = match group {
            Some(group) => {
                let widget = if accel { self.0.shortcut.widget() } else { self.0.text_body.widget() };
                let mut members = vec![group.add_widget(&widget)?];
                if accel && let Some(image) = self.0.image.get() { members.push(group.add_widget(&image.widget())?); }
                Some(ShortcutSizeBinding { group, members })
            }
            None => None,
        };
        target.replace(repl);
        self.widget().queue_resize()?;
        Ok(())
    }

    pub(crate) fn synchronize_action(&self, app: &crate::application::Application) -> Result<(), ToolkitError> {
        let Some(name) = self.0.state.borrow().action_name.clone() else { return Ok(()); };
        let text = app.get_accels_for_action(&name).join(" ");
        if self.0.shortcut.get_accelerator().as_deref() == Some(text.as_str()) { return Ok(()); }
        self.set_property("accelerator", ShortcutsShortcutValue::Accelerator(Some(text)))
    }
}

fn push_unique(pending: &mut Vec<&'static str>, prop: &'static str) { if !pending.contains(&prop) { pending.push(prop); } }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShortcutDirection { #[default] Both, LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ShortcutType {
    #[default]
    Accelerator, GesturePinch, GestureStretch, GestureRotateClockwise, GestureRotateCounterclockwise,
    GestureTwoFingerSwipeLeft, GestureTwoFingerSwipeRight, Gesture, GestureSwipeLeft, GestureSwipeRight,
}

struct ShortcutGestureArtwork { kind: ShortcutType, subtitle: &'static str, name: &'static str, png: &'static [u8] }

static SHORTCUT_GESTURE_ARTWORK: &[ShortcutGestureArtwork] = &[
    ShortcutGestureArtwork { kind: ShortcutType::GesturePinch, subtitle: "Two finger pinch", name: "gesture-pinch-symbolic", png: include_bytes!("resources/gestures/gesture-pinch-symbolic.symbolic.png") },
    ShortcutGestureArtwork { kind: ShortcutType::GestureStretch, subtitle: "Two finger stretch", name: "gesture-stretch-symbolic", png: include_bytes!("resources/gestures/gesture-stretch-symbolic.symbolic.png") },
    ShortcutGestureArtwork { kind: ShortcutType::GestureRotateClockwise, subtitle: "Rotate clockwise", name: "gesture-rotate-clockwise-symbolic", png: include_bytes!("resources/gestures/gesture-rotate-clockwise-symbolic.symbolic.png") },
    ShortcutGestureArtwork { kind: ShortcutType::GestureRotateCounterclockwise, subtitle: "Rotate counterclockwise", name: "gesture-rotate-anticlockwise-symbolic", png: include_bytes!("resources/gestures/gesture-rotate-anticlockwise-symbolic.symbolic.png") },
    ShortcutGestureArtwork { kind: ShortcutType::GestureTwoFingerSwipeLeft, subtitle: "Two finger swipe left", name: "gesture-two-finger-swipe-left-symbolic", png: include_bytes!("resources/gestures/gesture-two-finger-swipe-left-symbolic.symbolic.png") },
    ShortcutGestureArtwork { kind: ShortcutType::GestureTwoFingerSwipeRight, subtitle: "Two finger swipe right", name: "gesture-two-finger-swipe-right-symbolic", png: include_bytes!("resources/gestures/gesture-two-finger-swipe-right-symbolic.symbolic.png") },
];

impl ShortcutType { fn artwork(self) -> Option<&'static ShortcutGestureArtwork> { SHORTCUT_GESTURE_ARTWORK.iter().find(|a| a.kind == self) } }

struct ShortcutGestureIconProvider { widget: WeakWidgetState }
fn shortcut_gesture_artwork(name: &str) -> Option<&'static [u8]> { SHORTCUT_GESTURE_ARTWORK.iter().find(|a| a.name == name).map(|a| a.png) }
pub(crate) fn builtin_gesture_artwork() -> impl Iterator<Item = (&'static str, &'static [u8])> { SHORTCUT_GESTURE_ARTWORK.iter().map(|a| (a.name, a.png)) }

impl ImageIconProvider for ShortcutGestureIconProvider {
    fn load(&self, req: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        let data = match &req.icon {
            ImageIcon::Name(n) => shortcut_gesture_artwork(n),
            ImageIcon::Gicon(g) => match g.as_ref() { ImageGicon::Themed(ns) => ns.iter().find_map(|n| shortcut_gesture_artwork(n)), _ => None },
        };
        let Some(data) = data else { return Ok(None); };
        let w = self.widget.upgrade().ok_or(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "image: owner dropped"))?;
        let ctx = w.get_style_context().map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "image: invalid source"))?;
        let fg = ctx.get_color(ctx.get_state()).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "image: invalid source"))?;
        let px = ImagePixels::from_png(data, crate::png::PngDecodeOptions::default())?;
        crate::icon_theme::recolor_symbolic_pixels(&px, &crate::icon_theme::IconSymbolicColors { foreground: fg, success: None, warning: None, error: None }).map(Arc::new).map(Some)
    }
}

#[derive(Clone)]
pub enum ShortcutsGroupValue { Title(String), View(Option<String>), Height(usize), SizeGroup(Option<SizeGroup>) }
type GroupSignature = (Option<String>, usize, bool);

struct ShortcutsGroupInner {
    body: WidgetBox, title: Label, rows: RefCell<Vec<ShortcutsShortcut>>, view: RefCell<Option<String>>,
    accelerator_group: RefCell<Option<SizeGroup>>, title_group: RefCell<Option<SizeGroup>>, changed: Signal<ShortcutsGroup>,
}
#[derive(Clone)]
pub struct ShortcutsGroup(Rc<ShortcutsGroupInner>);

impl WidgetObject for ShortcutsGroup {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { WidgetObject::show_all_children(&self.0.body) }
}

impl ShortcutsGroup {
    pub fn new(title: &str) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Vertical, 9);
        body.widget().set_constructed_type("GtkShortcutsGroup", "box");
        let title = crate::SectionHeading::new(title);
        title.set_decoration(crate::LabelDecoration::Trailing);
        title.widget().show()?;
        pack_start(&body, title.clone(), false)?;
        Ok(Self(Rc::new(ShortcutsGroupInner {
            body, title: title.label().clone(), rows: RefCell::new(Vec::new()), view: RefCell::new(None),
            accelerator_group: RefCell::new(None), title_group: RefCell::new(None), changed: Signal::new(),
        })))
    }
    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn rows(&self) -> Vec<ShortcutsShortcut> {
        self.0.rows.borrow_mut().retain(|r| !r.widget().is_destroyed()
            && r.widget().container_parent().is_some_and(|w| w.shares_state_with(&self.widget())));
        self.0.rows.borrow().clone()
    }
    fn height(&self) -> usize { 1 + self.rows().iter().filter(|r| r.widget().is_visible()).count() }
    fn signature(&self) -> GroupSignature { let w = self.widget(); (self.0.view.borrow().clone(), self.height(), w.is_visible() && w.is_child_visible()) }

    pub fn property(&self, name: &str) -> Result<ShortcutsGroupValue, ToolkitError> {
        use ShortcutsGroupValue as V;
        Ok(match name {
            "title" => V::Title(self.0.title.label()), "view" => V::View(self.0.view.borrow().clone()),
            "height" => V::Height(self.height()), "accel-size-group" => V::SizeGroup(self.0.accelerator_group.borrow().clone()),
            "title-size-group" => V::SizeGroup(self.0.title_group.borrow().clone()),
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        })
    }

    pub fn set_property(&self, name: &str, value: ShortcutsGroupValue) -> Result<(), ToolkitError> {
        use ShortcutsGroupValue as V;
        self.widget().ensure_live()?;
        match (name, value) {
            ("title", V::Title(t)) => { self.0.title.set_text(t)?; }
            ("view", V::View(v)) => { self.0.view.replace(v); }
            ("accel-size-group" | "title-size-group", V::SizeGroup(g)) => {
                (if name == "accel-size-group" { &self.0.accelerator_group } else { &self.0.title_group }).replace(g.clone());
                for r in self.rows() { r.set_property(name, ShortcutsShortcutValue::SizeGroup(g.clone()))?; }
            }
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        }
        self.widget().queue_resize()?;
        match name { "title" => self.widget().notify_property("title"), "view" => self.widget().notify_property("view"), _ => {} }
        self.0.changed.emit(self);
        Ok(())
    }

    pub fn add(&self, row: &ShortcutsShortcut) -> Result<(), ToolkitError> {
        if row.widget().has_container_parent() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented")); }
        for (n, g) in [("accel-size-group", self.0.accelerator_group.borrow().clone()), ("title-size-group", self.0.title_group.borrow().clone())] {
            row.set_property(n, ShortcutsShortcutValue::SizeGroup(g))?;
        }
        row.apply_direction_filter()?;
        row.widget().set_margin_start(24);
        pack_start(&self.0.body, row.clone(), false)?;
        self.0.rows.borrow_mut().push(row.clone());
        self.0.changed.emit(self);
        Ok(())
    }

    fn set_view_filter(&self, view: Option<&str>) -> Result<(), ToolkitError> {
        let own = self.0.view.borrow().clone();
        self.widget().set_child_visible(own.as_deref().is_none_or(|o| view.is_none_or(|v| v == o)))?;
        Ok(())
    }
    pub fn connect_changed(&self, cb: impl Fn(&ShortcutsGroup) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.changed.disconnect(id) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShortcutsSectionValue { Title(String), SectionName(Option<String>), ViewName(Option<String>), MaxHeight(usize) }

const SHORTCUT_SECTION_SPACING: i16 = 22;
const SHORTCUT_SECTION_COLUMNS: usize = 2;

struct ShortcutGroupBinding { token: OwnerId, group: ShortcutsGroup, handler: HandlerId, terminal: HandlerId, signature: RefCell<GroupSignature> }
impl Drop for ShortcutGroupBinding {
    fn drop(&mut self) { self.group.disconnect(self.handler); self.group.widget().disconnect_changed(self.terminal); }
}

struct ShortcutSectionColumn { body: WidgetBox, accelerator: SizeGroup, title: SizeGroup }
struct ShortcutSectionPage { id: StackChildId, columns: [ShortcutSectionColumn; SHORTCUT_SECTION_COLUMNS] }

#[derive(Default)]
struct SectionState {
    groups: RefCell<Vec<Rc<ShortcutGroupBinding>>>, pages: RefCell<Vec<Rc<ShortcutSectionPage>>>,
    view: RefCell<Option<String>>, need_reflow: Cell<bool>, reflowing: Cell<bool>,
    mapped: Cell<Option<HandlerId>>, map_before: Cell<Option<HandlerId>>, unmapped: Cell<Option<HandlerId>>,
    direction: Cell<Option<HandlerId>>, show_all_handler: Cell<Option<HandlerId>>,
    controllers: RefCell<Vec<EventController>>, pan: RefCell<Option<GesturePan>>,
}

#[doc(hidden)]
pub struct ShortcutsSectionInner {
    body: WidgetBox, heading: Label, stack: Stack, switcher: StackSwitcher, footer: WidgetBox, show_all: Button,
    registry: SizeGroupRegistry, name: RefCell<Option<String>>, max_height: Cell<usize>,
    changed: Signal<ShortcutsSection>, st: SectionState,
}

impl Drop for ShortcutsSectionInner {
    fn drop(&mut self) {
        use WidgetNativeLifecycleKind as K;
        for (k, h) in [(K::Map, self.st.mapped.take()), (K::Map, self.st.map_before.take()), (K::Unmap, self.st.unmapped.take())] {
            if let Some(h) = h { self.body.widget().disconnect_native_lifecycle(k, h); }
        }
        if let Some(h) = self.st.direction.take() { self.body.widget().disconnect_direction_changed(h); }
        if let Some(h) = self.st.show_all_handler.take() { self.show_all.disconnect_clicked(h); }
        for c in self.st.controllers.get_mut().drain(..) { let _ = c.detach(); }
        if let Some(pan) = self.st.pan.get_mut().take() { let _ = pan.controller().detach(); }
    }
}

#[derive(Clone)]
pub struct ShortcutsSection(Rc<ShortcutsSectionInner>);
crate::impl_rc_handle!(ShortcutsSection => ShortcutsSectionInner);
pub(crate) type WeakShortcutsSection = crate::handle::WeakHandle<ShortcutsSection>;

impl WidgetObject for ShortcutsSection {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { WidgetObject::show_all_children(&self.0.body) }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { WidgetObject::forall_children(&self.0.body) }
}

impl ShortcutsSection {
    pub fn new(name: Option<&str>, title: &str) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Vertical, SHORTCUT_SECTION_SPACING);
        body.widget().set_constructed_type("GtkShortcutsSection", "box");
        let (heading, stack) = (Label::new(title), Stack::embedded());
        stack.widget().get_style_context()?.add_class("shortcuts")?;
        stack.set_homogeneous(true).map_err(section_service)?;
        stack.set_transition_type(StackTransitionType::SlideLeftRight).map_err(section_service)?;
        stack.widget().show()?;
        let switcher = StackSwitcher::new().map_err(section_service)?;
        switcher.set_stack(Some(&stack)).map_err(section_service)?;
        switcher.widget().set_no_show_all(true)?;
        switcher.widget().get_style_context().map_err(section_service)?.remove_class("linked");
        let show_all = Button::new("_Show All");
        show_all.set_use_underline(true)?;
        show_all.widget().set_no_show_all(true)?;
        show_all.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        let footer = WidgetBox::new(BoxOrientation::Horizontal, 20);
        footer.widget().set_no_show_all(true)?;
        footer.set_center_widget(Some(&OwnedWidget::new(switcher.clone())))?;
        footer.pack_end(OwnedWidget::new(show_all.clone()), true, true, 0)?;
        body.pack_start(OwnedWidget::new(stack.clone()), true, true, 0)?;
        body.pack_start(OwnedWidget::new(footer.clone()), false, true, 0)?;
        let owner = Self(Rc::new(ShortcutsSectionInner {
            body, heading, stack, switcher, footer, show_all, registry: SizeGroupRegistry::new(),
            name: RefCell::new(name.map(str::to_owned)), max_height: Cell::new(15),
            changed: Signal::new(), st: SectionState::default(),
        }));
        let w = owner.downgrade();
        owner.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new))?;
        owner.install_section_inputs()?;
        Ok(owner)
    }

    fn install_section_inputs(&self) -> Result<(), ToolkitError> {
        use WidgetNativeLifecycleKind as K;
        let w = self.downgrade();
        self.0.st.map_before.set(Some(self.widget().connect_native_lifecycle(K::Map, false, move |_| {
            if let Some(o) = w.upgrade().filter(|o| o.0.st.need_reflow.get()) { let _ = o.reflow_now(); }
        })?));
        let w = self.downgrade();
        self.0.st.mapped.set(Some(self.widget().connect_native_lifecycle(K::Map, true, move |_| {
            if let Some(o) = w.upgrade() { if o.0.stack.set_mapped(true).is_ok() { let _ = o.maybe_reflow(); } }
        })?));
        let w = self.downgrade();
        self.0.st.unmapped.set(Some(self.widget().connect_native_lifecycle(K::Unmap, true, move |_| {
            if let Some(o) = w.upgrade() { let _ = o.0.stack.set_mapped(false); }
        })?));
        let w = self.downgrade();
        self.0.st.direction.set(Some(self.widget().connect_direction_changed(move |_| {
            if let Some(o) = w.upgrade() { let _ = o.0.stack.set_direction(o.widget().direction()); }
        })?));
        let w = self.downgrade();
        self.0.st.show_all_handler.set(Some(self.0.show_all.connect_clicked(move |_| {
            if let Some(o) = w.upgrade() { let _ = o.set_property("view-name", ShortcutsSectionValue::ViewName(None)); }
        })?));
        for phase in [PropagationPhase::Target, PropagationPhase::Bubble] {
            let key = EventController::with_class(&self.widget(), Rc::new(ShortcutSectionKeys(self.downgrade()))).map_err(section_service)?;
            key.set_propagation_phase(phase).map_err(section_service)?;
            key.set_event_mask(GdkEventMask::KEY_PRESS);
            self.0.st.controllers.borrow_mut().push(key);
        }
        let pan = GesturePan::new_with_orientation(&self.0.stack.widget(), BoxOrientation::Horizontal).map_err(section_service)?;
        let (w, g) = (self.downgrade(), pan.downgrade());
        pan.connect_pan(move |e| {
            if e.offset < 50.0 { return; }
            let off = match e.direction { GesturePanDirection::Left => 1, GesturePanDirection::Right => -1, _ => return };
            if let Some(o) = w.upgrade() {
                let _ = o.change_current_page_default(off);
                if let Some(g) = g.upgrade() { let _ = g.set_state(EventSequenceState::Denied); }
            }
        });
        self.0.st.pan.replace(Some(pan));
        Ok(())
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakShortcutsSection { crate::handle::RcHandle::downgrade(self) }
    pub fn groups(&self) -> Vec<ShortcutsGroup> { self.0.st.groups.borrow().iter().map(|b| b.group.clone()).collect() }
    pub fn stack(&self) -> Stack { self.0.stack.clone() }
    pub fn connect_changed(&self, cb: impl Fn(&ShortcutsSection) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.changed.disconnect(id) }

    pub fn property(&self, name: &str) -> Result<ShortcutsSectionValue, ToolkitError> {
        use ShortcutsSectionValue as V;
        Ok(match name {
            "title" => V::Title(self.0.heading.label()), "section-name" => V::SectionName(self.0.name.borrow().clone()),
            "view-name" => V::ViewName(self.0.st.view.borrow().clone()), "max-height" => V::MaxHeight(self.0.max_height.get()),
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        })
    }

    pub fn set_property(&self, name: &str, value: ShortcutsSectionValue) -> Result<(), ToolkitError> {
        use ShortcutsSectionValue as V;
        self.widget().ensure_live()?;
        match (name, value) {
            ("title", V::Title(t)) => { self.0.heading.set_text(t)?; }
            ("section-name", V::SectionName(n)) => { self.0.name.replace(n); }
            ("view-name", V::ViewName(v)) => {
                if *self.0.st.view.borrow() == v { return Ok(()); }
                self.0.st.view.replace(v); self.0.st.need_reflow.set(true);
                self.refresh_filter()?; self.reflow_now()?;
            }
            ("max-height", V::MaxHeight(h)) => {
                if self.0.max_height.get() == h { return Ok(()); }
                self.0.max_height.set(h); self.0.st.need_reflow.set(true);
                self.maybe_reflow()?;
            }
            _ => return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")),
        }
        self.widget().queue_resize()?;
        self.0.changed.emit(self);
        Ok(())
    }

    fn refresh_filter(&self) -> Result<(), ToolkitError> {
        let (view, mut filtered) = (self.0.st.view.borrow().clone(), false);
        for b in self.0.st.groups.borrow().clone() {
            b.group.set_view_filter(view.as_deref())?;
            filtered |= !b.group.widget().is_child_visible();
            *b.signature.borrow_mut() = b.group.signature();
        }
        self.0.show_all.widget().set_visible(filtered)?;
        self.update_footer()
    }

    fn update_footer(&self) -> Result<(), ToolkitError> {
        let mult = self.0.st.pages.borrow().len() > 1;
        self.0.switcher.widget().set_visible(mult)?;
        self.0.footer.widget().set_visible(mult || self.0.show_all.widget().is_visible())?;
        Ok(())
    }

    pub fn add(&self, group: &ShortcutsGroup) -> Result<(), ToolkitError> {
        if group.widget().has_container_parent() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented")); }
        group.widget().show()?;
        self.ensure_pages(1)?;
        let col = self.0.st.pages.borrow().last().expect("section has a page").columns[SHORTCUT_SECTION_COLUMNS - 1].body.clone();
        let (token, w1, w2) = (OwnerId::new(), self.downgrade(), self.downgrade());
        let handler = group.connect_changed(move |_| { if let Some(o) = w1.upgrade() { let _ = o.group_changed(token); } });
        let terminal = match group.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(o) = w2.upgrade() { o.retire_group(token); } }
        }) { Ok(id) => id, Err(e) => { group.disconnect(handler); return Err(e.into()); } };
        self.0.st.groups.borrow_mut().push(Rc::new(ShortcutGroupBinding { token, group: group.clone(), handler, terminal, signature: RefCell::new(group.signature()) }));
        if let Err(err) = pack_start(&col, group.clone(), false) { drop(self.take_group(token)); return Err(err); }
        self.0.st.need_reflow.set(true);
        self.refresh_filter()?; self.maybe_reflow()?;
        self.0.changed.emit(self);
        Ok(())
    }

    fn take_group(&self, token: OwnerId) -> Vec<Rc<ShortcutGroupBinding>> {
        let mut gs = self.0.st.groups.borrow_mut();
        let (ret, kept) = std::mem::take(&mut *gs).into_iter().partition(|b| b.token == token);
        *gs = kept; ret
    }

    fn retire_group(&self, token: OwnerId) {
        drop(self.take_group(token));
        self.0.st.need_reflow.set(true);
        if !self.widget().is_destroyed() { let _ = self.maybe_reflow(); self.0.changed.emit(self); }
    }

    fn group_changed(&self, token: OwnerId) -> Result<(), ToolkitError> {
        let Some(b) = self.0.st.groups.borrow().iter().find(|b| b.token == token).cloned() else { return Ok(()); };
        let sig = b.group.signature();
        let layout = *b.signature.borrow() != sig;
        if self.0.st.reflowing.get() && !layout { return Ok(()); }
        *b.signature.borrow_mut() = sig;
        if layout {
            self.0.st.need_reflow.set(true);
            if self.0.st.reflowing.get() { return Ok(()); }
            self.refresh_filter()?; self.maybe_reflow()?;
        }
        self.0.changed.emit(self);
        Ok(())
    }

    fn make_column(&self) -> Result<ShortcutSectionColumn, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Vertical, SHORTCUT_SECTION_SPACING);
        let props = SizeGroupProperties { mode: SizeGroupMode::Horizontal, ignore_hidden: true };
        let accelerator = self.0.registry.create_group_with_properties(props).map_err(section_service)?;
        let title = self.0.registry.create_group_with_properties(props).map_err(section_service)?;
        body.widget().show()?;
        Ok(ShortcutSectionColumn { body, accelerator, title })
    }

    fn ensure_pages(&self, count: usize) -> Result<(), ToolkitError> {
        while self.0.st.pages.borrow().len() < count {
            let body = WidgetBox::new(BoxOrientation::Horizontal, SHORTCUT_SECTION_SPACING);
            let columns = [self.make_column()?, self.make_column()?];
            body.set_homogeneous(true)?;
            for c in &columns { pack_start(&body, c.body.clone(), true)?; }
            body.widget().show()?;
            let title = format!("_{}", self.0.st.pages.borrow().len() + 1);
            let id = self.0.stack.add_titled(OwnedWidget::new(body), title.clone(), title).map_err(section_service)?;
            self.0.st.pages.borrow_mut().push(Rc::new(ShortcutSectionPage { id, columns }));
        }
        Ok(())
    }

    pub(crate) fn prepare_layout(&self) -> Result<(), ToolkitError> {
        if self.0.st.need_reflow.get() { self.reflow_now()?; }
        Ok(())
    }

    fn maybe_reflow(&self) -> Result<(), ToolkitError> {
        if self.widget().get_mapped() { self.prepare_layout()?; }
        Ok(())
    }

    fn reflow_now(&self) -> Result<(), ToolkitError> {
        self.0.st.need_reflow.set(true);
        if self.0.st.reflowing.replace(true) { return Ok(()); }
        let mut res = Ok(());
        while res.is_ok() && self.0.st.need_reflow.replace(false) { res = self.reflow_pass(); }
        self.0.st.reflowing.set(false);
        if res.is_err() { self.0.st.need_reflow.set(true); }
        res
    }

    fn reflow_pass(&self) -> Result<(), ToolkitError> {
        let groups = self.0.st.groups.borrow().clone();
        let heights: Vec<usize> = groups.iter().map(|b| match b.group.signature() { (_, h, true) => h, _ => 0 }).collect();
        let plan = section_columns(&heights, self.0.max_height.get());
        let count = plan.len() / SHORTCUT_SECTION_COLUMNS;
        self.ensure_pages(count)?;
        let pages = self.0.st.pages.borrow().clone();
        for (idx, members) in plan.iter().enumerate() {
            let target = &pages[idx / SHORTCUT_SECTION_COLUMNS].columns[idx % SHORTCUT_SECTION_COLUMNS];
            for (pos, m) in members.iter().enumerate() {
                let g = &groups[*m].group;
                let id = place_group(&pages, target, g)?;
                target.body.reorder_child(id, pos as i32)?;
                g.set_property("accel-size-group", ShortcutsGroupValue::SizeGroup(Some(target.accelerator.clone())))?;
                g.set_property("title-size-group", ShortcutsGroupValue::SizeGroup(Some(target.title.clone())))?;
            }
        }
        for page in pages.iter().skip(count).rev() {
            self.0.stack.remove(page.id).map_err(section_service)?;
            self.0.st.pages.borrow_mut().retain(|c| c.id != page.id);
        }
        let ids: Vec<_> = self.0.st.pages.borrow().iter().map(|p| p.id).collect();
        if let Some(first) = ids.first() { self.0.stack.set_visible_child(*first).map_err(section_service)?; }
        for id in ids {
            if let Some(b) = self.0.switcher.button(id) {
                b.button().set_use_underline(true)?;
                b.widget().get_style_context().map_err(section_service)?.add_class("circular").map_err(section_service)?;
            }
        }
        self.update_footer()?;
        self.widget().queue_resize()?;
        Ok(())
    }

    pub(crate) fn change_current_page_default(&self, offset: i32) -> Result<bool, ToolkitError> {
        if !matches!(offset, -1 | 1) { return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")); }
        self.maybe_reflow()?;
        let pages = self.0.stack.snapshot();
        let next = pages.children.iter().position(|p| Some(p.id) == pages.visible_child)
            .and_then(|i| i.checked_add_signed(offset as isize)).and_then(|i| pages.children.get(i));
        if let Some(p) = next { self.0.stack.set_visible_child(p.id).map_err(section_service)?; }
        else { let _ = self.widget().request_error_bell(); }
        Ok(true)
    }

    pub(crate) fn change_current_page(&self, offset: i32) -> Result<bool, ToolkitError> {
        if !matches!(offset, -1 | 1) { return Err(lbl_err(ErrorKind::InvalidProperty, "shortcut label: wrong property")); }
        if self.widget().is_destroyed() { Ok(false) } else { self.change_current_page_default(offset) }
    }
}

fn place_group(pages: &[Rc<ShortcutSectionPage>], target: &ShortcutSectionColumn, group: &ShortcutsGroup) -> Result<WidgetBoxChildId, ToolkitError> {
    let w = group.widget();
    if let Some(old) = w.container_parent().and_then(|p| pages.iter().flat_map(|pg| pg.columns.iter()).find(|c| c.body.widget().shares_state_with(&p))) {
        if let Some(cur) = old.body.snapshot().children.into_iter().find(|c| c.widget.shares_state_with(&w)) {
            if old.body.widget().shares_state_with(&target.body.widget()) { return Ok(cur.id); }
            old.body.remove(cur.id)?;
        }
    }
    Ok(target.body.pack_start(OwnedWidget::new(group.clone()), false, true, 0)?)
}

fn section_columns(heights: &[usize], maximum: usize) -> Vec<Vec<usize>> {
    let (mut cols, mut rows): (Vec<Vec<usize>>, usize) = (Vec::new(), 0);
    for (i, h) in heights.iter().copied().enumerate() {
        if cols.is_empty() || rows + h > maximum { cols.push(Vec::new()); rows = 0; }
        cols.last_mut().expect("open column").push(i);
        rows += h;
    }
    // Balance the last page even when the greedy pass has already started
    // its right column. Keep groups intact and respect the page height.
    if cols.len() % SHORTCUT_SECTION_COLUMNS != 0 { cols.push(Vec::new()); }
    if let [.., left, right] = cols.as_mut_slice() {
        let mut lhs: usize = left.iter().map(|&i| heights[i]).sum();
        let mut rhs: usize = right.iter().map(|&i| heights[i]).sum();
        let mut split = left.len();
        while split > 1 {
            let h = heights[left[split - 1]];
            if rhs + h > maximum || lhs.abs_diff(rhs) <= (lhs - h).abs_diff(rhs + h) { break; }
            lhs -= h;
            rhs += h;
            split -= 1;
        }
        right.splice(..0, left.drain(split..));
    }
    cols
}

struct ShortcutSectionKeys(WeakShortcutsSection);

impl EventControllerClass for ShortcutSectionKeys {
    fn handle_event(&self, _: &EventController, ev: &GdkEvent) -> Result<bool, crate::event_controller::ControllerError> {
        if ev.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let mods = ev.get_state().unwrap_or(0) & ACCEL_MODIFIER_MASK & !(ACCEL_LOCK | ACCEL_MOD2);
        if mods != 0 && mods != ACCEL_CONTROL { return Ok(false); }
        let off = if ev.get_keyval() == Some(keyval_from_name("Page_Up")) { -1 }
            else if ev.get_keyval() == Some(keyval_from_name("Page_Down")) { 1 }
            else { return Ok(false); };
        Ok(self.0.upgrade().is_some_and(|o| o.change_current_page(off).unwrap_or(false)))
    }
}

fn section_service(e: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Label, ErrorKind::Io, format!("shortcut label: section service: {:?}", e.to_string()))
}
