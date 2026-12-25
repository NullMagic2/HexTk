//! Native keyboard maps, modifier roles, and key translations (XKB and core X11).

use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_LOCK, ACCEL_META, ACCEL_SHIFT, ACCEL_SUPER,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkDisplay, GdkNativeDisplay, GdkNativeDisplayManager};
use crate::keysym::{lower_keyval, upper_keyval};
use crate::signal::{HandlerId, Signal};
use crate::x11::{
    X11DesktopOperation, X11DesktopResult, X11Event, X11EventKind, X11NativeDesktopOperation,
    X11NativeDesktopResult, X11Reply, X11XkbMapObservation, X11XkbNotification, X11XkbState,
};
use crate::x11_keyboard::{X11CoreKeymap, X11CoreModifierMap};
use crate::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CORE_MODIFIERS: usize = 8;
const FIRST_MAPPABLE_MODIFIER: usize = 4;
const XKB_GROUPS: usize = 4;
const XKB_VIRTUAL_MODIFIERS: usize = 16;
const XKB_GROUP_COUNT_MASK: u8 = 0x0f;
const XKB_GROUP_ACTION_MASK: u8 = 0xc0;
const XKB_GROUP_CLAMP: u8 = 0x40;
const XKB_GROUP_REDIRECT: u8 = 0x80;
const XKB_REDIRECT_GROUP_MASK: u8 = 0x30;
const XKB_REDIRECT_GROUP_SHIFT: u8 = 4;
const XKB_CORE_GROUP_MASK: u32 = (1 << 13) | (1 << 14);
const XKB_REQUESTED_COMPONENTS: u16 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 6);
const XKB_VIRTUAL_NAMES: u32 = 1 << 11;
const XKB_MAP_FIXED_BYTES: usize = 40;
const CORE_REPLY_BYTES: usize = 32;
const REPLY_DATA_OFFSET: usize = 8;
const WIRE_WORD_BYTES: usize = 4;
const MIN_NATIVE_KEYCODE: u8 = 8;
const CORE_LEVELS: usize = 2;
const NO_SYMBOL: u32 = 0;
const KEY_TAB: u32 = 0xff09;
const KEY_ISO_LEFT_TAB: u32 = 0xfe20;
const KEY_MODE_SWITCH: u32 = 0xff7e;
const KEY_NUM_LOCK: u32 = 0xff7f;
const KEY_SCROLL_LOCK: u32 = 0xff14;
const KEY_CAPS_LOCK: u32 = 0xffe5;
const KEY_SHIFT_LOCK: u32 = 0xffe6;
const KEY_META: [u32; 2] = [0xffe7, 0xffe8];
const KEY_SUPER: [u32; 2] = [0xffeb, 0xffec];
const KEY_HYPER: [u32; 2] = [0xffed, 0xffee];

pub(crate) type GdkKeymapEventSelection = Rc<Result<bool, ToolkitError>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkKeymapKey { pub keycode: u32, pub group: u8, pub level: u8 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkKeyTranslation {
    pub keyval: u32,
    pub effective_group: u8,
    pub level: u8,
    pub consumed_modifiers: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkModifierIntent {
    PrimaryAccelerator, ContextMenu, ExtendSelection, ModifySelection,
    NoTextInput, ShiftGroup, DefaultModMask,
}

fn err_closed() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk keymap: closed") }
fn err_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "gdk keymap: stale") }
fn err_invalid() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk keymap: invalid reply") }

#[derive(Clone, Debug, Eq, PartialEq)]
struct KeyTypeEntry { active: bool, mask: u8, level: u8, preserve: u8 }

#[derive(Clone, Debug, Eq, PartialEq)]
struct KeyType { mask: u8, levels: u8, entries: Vec<KeyTypeEntry> }

#[derive(Clone, Debug, Eq, PartialEq)]
struct KeyRow { types: [u8; XKB_GROUPS], group_info: u8, width: u8, symbols: Vec<u32> }

#[derive(Clone, Debug, Eq, PartialEq)]
struct KeyMap {
    minimum: u8,
    rows: Vec<KeyRow>,
    types: Vec<KeyType>,
    virtual_roles: [u32; CORE_MODIFIERS],
    num_lock: u8,
    scroll_lock: u8,
    group_switch: u8,
    core_lock: u32,
    xkb: bool,
    num_groups: u8,
    modifier_keys: Vec<u8>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct KeymapLocks { caps: bool, num: bool, scroll: bool, modifiers: u8 }

#[derive(Clone, Copy)]
struct KeymapState { group: u8, locks: KeymapLocks }

impl KeymapState {
    fn new(modifiers: u8, locked: u8, group: u8, map: &KeyMap) -> Self {
        Self {
            group,
            locks: KeymapLocks {
                caps: u32::from(locked) & ACCEL_LOCK != 0,
                num: locked & map.num_lock != 0,
                scroll: locked & map.scroll_lock != 0,
                modifiers,
            },
        }
    }
    fn from_query(s: X11XkbState, map: &KeyMap) -> Self { Self::new(s.modifiers, s.locked_modifiers, s.group, map) }
}

struct KeymapInner {
    display: GdkDisplay,
    worker: X11Worker,
    mapping: RefCell<KeyMap>,
    state: Cell<Option<KeymapState>>,
    revision: Cell<u64>,
    native_mapping_pending: Cell<bool>,
    lock_state_observed: Cell<bool>,
    keys_changed: Signal<GdkKeymap>,
    state_changed: Signal<GdkKeymap>,
}

#[derive(Clone)]
pub struct GdkKeymap(Rc<KeymapInner>);

impl GdkKeymap {
    pub(crate) async fn get_for_display(display: &GdkNativeDisplay) -> Result<Self, ToolkitError> {
        if display.is_closed() { return Err(err_closed()); }
        if let Some(keymap) = display.cached_keymap() { return Ok(keymap); }
        let worker = display.worker();
        let (mapping, state) = read_mapping(&worker).await?;
        if display.is_closed() { return Err(err_closed()); }
        let keymap = Self(Rc::new(KeymapInner {
            display: display.identity(), worker, mapping: RefCell::new(mapping), state: Cell::new(state),
            revision: Cell::new(0), native_mapping_pending: Cell::new(false), lock_state_observed: Cell::new(false),
            keys_changed: Signal::new(), state_changed: Signal::new(),
        }));
        Ok(display.publish_keymap(keymap))
    }

    pub async fn get_default(manager: &GdkNativeDisplayManager) -> Result<Self, ToolkitError> {
        let display = manager.get_default_display().ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk keymap: no default display")
        })?;
        Self::get_for_display(&display).await
    }

    pub fn get_display(&self) -> GdkDisplay { self.0.display.clone() }

    pub(crate) fn native_source_revision(&self, display: &GdkNativeDisplay) -> Result<u64, ToolkitError> {
        if display.is_closed() || self.0.display != display.identity() { return Err(err_stale()); }
        self.mapping_revision()
    }

    pub(crate) fn mapping_revision(&self) -> Result<u64, ToolkitError> {
        self.ensure_open()?;
        if self.0.native_mapping_pending.get() { Err(err_stale()) } else { Ok(self.0.revision.get()) }
    }

    pub(crate) fn invalidate_native_mapping(&self) {
        self.0.native_mapping_pending.set(true);
        self.bump_revision();
    }

    pub(crate) fn native_mapping_pending(&self) -> bool { self.0.native_mapping_pending.get() }
    pub(crate) fn same_keymap(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    fn ensure_open(&self) -> Result<(), ToolkitError> { if self.0.display.is_closed() { Err(err_closed()) } else { Ok(()) } }
    fn bump_revision(&self) { self.0.revision.set(self.0.revision.get().wrapping_add(1)); }

    pub async fn refresh(&self) -> Result<(), ToolkitError> { self.refresh_mapping(None).await }

    pub(crate) async fn refresh_native_mapping(&self, events: &[X11Event]) -> Result<(), ToolkitError> {
        let result = self.refresh_mapping(Some(events)).await;
        if result.is_err() { self.invalidate_native_mapping(); }
        result
    }

    async fn refresh_mapping(&self, native: Option<&[X11Event]>) -> Result<(), ToolkitError> {
        self.ensure_open()?;
        let revision = self.0.revision.get();
        let (mapping, queried) = read_mapping(&self.0.worker).await?;
        self.ensure_open()?;
        if self.0.revision.get() != revision { return Err(err_stale()); }
        let events = native.unwrap_or_default();
        let from_query = events.is_empty();
        validate_state(&mapping, queried)?;
        let changed = *self.0.mapping.borrow() != mapping;
        let xkb = mapping.xkb;
        let prev_state = self.0.state.get();
        *self.0.mapping.borrow_mut() = mapping;
        self.0.state.set(match (xkb, from_query) {
            (false, _) => None,
            (true, true) => queried,
            (true, false) => prev_state.or(queried),
        });
        if from_query { self.0.lock_state_observed.set(xkb); }
        self.bump_revision();
        self.0.native_mapping_pending.set(false);
        let keys_emissions = match native {
            None => usize::from(changed),
            Some([]) => 1,
            Some(ev) => ev.iter().filter(|e| native_mapping_event(e)).count(),
        };
        for _ in 0..keys_emissions { self.0.keys_changed.emit(self); }
        if !from_query {
            for event in events {
                if let X11EventKind::Xkb(ev) = &event.kind {
                    if let X11XkbNotification::State { modifiers, locked_modifiers, group, .. } = ev.notification {
                        if xkb {
                            let state = KeymapState::new(modifiers, locked_modifiers, group, &self.0.mapping.borrow());
                            self.commit_state(state, !self.0.lock_state_observed.get())?;
                        }
                    }
                }
            }
            return Ok(());
        }
        if state_values(prev_state) != state_values(self.0.state.get()) {
            self.0.state_changed.emit(self);
        }
        Ok(())
    }

    fn commit_state(&self, state: KeymapState, notify: bool) -> Result<(), ToolkitError> {
        validate_state(&self.0.mapping.borrow(), Some(state))?;
        let changed = notify || state_values(self.0.state.get()) != Some(state.locks);
        self.0.state.set(Some(state));
        self.0.lock_state_observed.set(true);
        if changed { self.0.state_changed.emit(self); }
        Ok(())
    }

    pub(crate) fn get_entries_for_keycode(&self, keycode: u32) -> Vec<(GdkKeymapKey, u32)> {
        if self.0.display.is_closed() { return Vec::new(); }
        let map = self.0.mapping.borrow();
        let Some(row) = map.row(keycode) else { return Vec::new(); };
        let width = map.row_width(row);
        if width == 0 { return Vec::new(); }
        row.symbols.iter().enumerate().map(|(i, v)| (key_at(keycode, i, width), *v)).collect()
    }

    pub(crate) fn get_entries_for_keyval(&self, keyval: u32) -> Vec<GdkKeymapKey> {
        if self.0.display.is_closed() || keyval == NO_SYMBOL { return Vec::new(); }
        let map = self.0.mapping.borrow();
        let mut result = Vec::new();
        for (offset, row) in map.rows.iter().enumerate() {
            let width = map.row_width(row);
            if width == 0 { continue; }
            let keycode = u32::from(map.minimum) + offset as u32;
            for (i, &v) in row.symbols.iter().enumerate() {
                if v == keyval { result.push(key_at(keycode, i, width)); }
            }
        }
        result
    }

    pub(crate) fn translate_keyboard_state(&self, keycode: u32, state: u32, group: u8) -> Option<GdkKeyTranslation> {
        if self.0.display.is_closed() || usize::from(group) >= XKB_GROUPS { return None; }
        let map = self.0.mapping.borrow();
        let row = map.row(keycode)?;
        let res = if map.xkb { translate_xkb(&map, row, state, group) } else { translate_core(&map, row, state, group) };
        (res.keyval != NO_SYMBOL).then_some(res)
    }

    pub(crate) fn key_is_modifier(&self, keycode: u32) -> bool {
        u8::try_from(keycode).is_ok_and(|c| self.0.mapping.borrow().modifier_keys.contains(&c))
    }

    pub(crate) fn group_for_state(&self, state: u32) -> u8 {
        let map = self.0.mapping.borrow();
        if map.xkb { ((state & XKB_CORE_GROUP_MASK) >> XKB_CORE_GROUP_MASK.trailing_zeros()) as u8 }
        else { u8::from(state & u32::from(map.group_switch) != 0) }
    }

    pub(crate) fn add_virtual_modifiers(&self, state: &mut u32) {
        let map = self.0.mapping.borrow();
        for slot in FIRST_MAPPABLE_MODIFIER..CORE_MODIFIERS {
            if *state & (1 << slot) != 0 { *state |= map.virtual_roles[slot]; }
        }
    }

    pub(crate) fn map_virtual_modifiers(&self, state: &mut u32) -> bool {
        let map = self.0.mapping.borrow();
        let mut unambiguous = true;
        for role in [ACCEL_SUPER, ACCEL_HYPER, ACCEL_META] {
            if *state & role == 0 { continue; }
            for slot in FIRST_MAPPABLE_MODIFIER..CORE_MODIFIERS {
                if map.virtual_roles[slot] & role != 0 {
                    if *state & (1 << slot) != 0 { unambiguous = false; } else { *state |= 1 << slot; }
                }
            }
        }
        unambiguous
    }

    pub(crate) fn get_modifier_mask(&self, intent: GdkModifierIntent) -> u32 {
        match intent {
            GdkModifierIntent::PrimaryAccelerator | GdkModifierIntent::ModifySelection => ACCEL_CONTROL,
            GdkModifierIntent::ContextMenu => 0,
            GdkModifierIntent::ExtendSelection => ACCEL_SHIFT,
            GdkModifierIntent::NoTextInput => ACCEL_ALT | ACCEL_CONTROL,
            GdkModifierIntent::ShiftGroup => u32::from(self.0.mapping.borrow().group_switch),
            GdkModifierIntent::DefaultModMask => ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META,
        }
    }

    crate::signal_methods! {
        pub connect connect_keys_changed(&Self) => [0.keys_changed];
        pub connect connect_state_changed(&Self) => [0.state_changed];
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.keys_changed.disconnect(id) || self.0.state_changed.disconnect(id)
    }
}

impl KeyMap {
    fn row(&self, keycode: u32) -> Option<&KeyRow> {
        self.rows.get(usize::try_from(keycode.checked_sub(u32::from(self.minimum))?).ok()?)
    }
    fn row_width(&self, row: &KeyRow) -> usize { if self.xkb { usize::from(row.width) } else { CORE_LEVELS } }
}

fn key_at(keycode: u32, i: usize, w: usize) -> GdkKeymapKey { GdkKeymapKey { keycode, group: (i / w) as u8, level: (i % w) as u8 } }
fn state_values(s: Option<KeymapState>) -> Option<KeymapLocks> { s.map(|s| s.locks) }

fn native_mapping_event(event: &X11Event) -> bool {
    match &event.kind {
        X11EventKind::MappingChanged(_) => true,
        X11EventKind::Xkb(ev) => matches!(ev.notification, X11XkbNotification::NewKeyboard { .. } | X11XkbNotification::Map { .. }),
        _ => false,
    }
}

async fn operation(worker: &X11Worker, value: X11Operation) -> Result<X11OperationResult, ToolkitError> {
    worker.submit(value)
        .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk keymap: worker: {:?}", e.error)))?
        .await
        .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk keymap: worker: {e:?}")))
}

async fn read_mapping(worker: &X11Worker) -> Result<(KeyMap, Option<KeymapState>), ToolkitError> {
    let X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::XkbMap(observation))) =
        operation(worker, X11Operation::Desktop(X11DesktopOperation::Native(X11NativeDesktopOperation::XkbMap))).await?
    else { return Err(err_invalid()); };
    if let Some(obs) = observation {
        let query = obs.state;
        let map = parse_xkb(obs)?;
        let state = KeymapState::from_query(query, &map);
        return Ok((map, Some(state)));
    }
    let X11OperationResult::KeyboardMapped(keys) = operation(worker, X11Operation::KeyboardMapping).await?
    else { return Err(err_invalid()); };
    let X11OperationResult::ModifiersMapped(mods) = operation(worker, X11Operation::ModifierMapping).await?
    else { return Err(err_invalid()); };
    Ok((parse_core(keys, mods)?, None))
}

fn core_symbol(row: &KeyRow, group: u8, level: u8) -> u32 {
    let groups = row.symbols.len().div_ceil(CORE_LEVELS);
    if groups == 0 || usize::from(level) >= CORE_LEVELS { return NO_SYMBOL; }
    row.symbols.get((usize::from(group) % groups) * CORE_LEVELS + usize::from(level)).copied().unwrap_or(NO_SYMBOL)
}

fn core_set_symbol(row: &mut KeyRow, group: u8, level: u8, value: u32) {
    let groups = row.symbols.len().div_ceil(CORE_LEVELS);
    if groups == 0 { return; }
    if let Some(s) = row.symbols.get_mut((usize::from(group) % groups) * CORE_LEVELS + usize::from(level)) { *s = value; }
}

fn parse_core(keys: X11CoreKeymap, modifiers: X11CoreModifierMap) -> Result<KeyMap, ToolkitError> {
    if keys.query().range() != modifiers.range() { return Err(err_invalid()); }
    let mut rows = Vec::new();
    for offset in 0..keys.query().keycode_count() {
        let code = keys.query().first_keycode().checked_add(offset).ok_or_else(err_invalid)?;
        let mut row = KeyRow {
            types: [0; XKB_GROUPS], group_info: 0, width: CORE_LEVELS as u8,
            symbols: keys.row(code).map_err(|_| err_invalid())?.to_vec(),
        };
        for group in 0..CORE_LEVELS as u8 {
            if core_symbol(&row, group, 0) == KEY_TAB { core_set_symbol(&mut row, group, 1, KEY_ISO_LEFT_TAB); }
        }
        if core_symbol(&row, 0, 1) == NO_SYMBOL {
            let v = core_symbol(&row, 0, 0);
            let (lo, hi) = (lower_keyval(v), upper_keyval(v));
            if lo != hi { core_set_symbol(&mut row, 0, 0, lo); core_set_symbol(&mut row, 0, 1, hi); }
        }
        rows.push(row);
    }
    let mut map = KeyMap {
        minimum: keys.query().first_keycode(), rows, types: Vec::new(), virtual_roles: [0; CORE_MODIFIERS],
        num_lock: 0, scroll_lock: 0, group_switch: 0, core_lock: NO_SYMBOL, xkb: false, num_groups: 0,
        modifier_keys: modifiers.keycodes().iter().copied().filter(|&c| c != 0).collect(),
    };
    let slots = modifiers.keycodes_per_modifier() as usize;
    if slots != 0 {
        for (index, code) in modifiers.keycodes().iter().copied().enumerate() {
            let slot = index / slots;
            let Some(row) = map.row(u32::from(code)) else { continue; };
            for symbol in row.symbols.clone() {
                map.virtual_roles[slot] |= if KEY_META.contains(&symbol) { ACCEL_META }
                    else if KEY_SUPER.contains(&symbol) { ACCEL_SUPER }
                    else if KEY_HYPER.contains(&symbol) { ACCEL_HYPER } else { 0 };
                if 1 << slot == ACCEL_LOCK {
                    if symbol == KEY_CAPS_LOCK || (symbol == KEY_SHIFT_LOCK && map.core_lock == NO_SYMBOL) { map.core_lock = symbol; }
                } else if slot >= FIRST_MAPPABLE_MODIFIER {
                    if symbol == KEY_NUM_LOCK { map.num_lock |= 1 << slot; }
                    if symbol == KEY_SCROLL_LOCK { map.scroll_lock |= 1 << slot; }
                    if symbol == KEY_MODE_SWITCH { map.group_switch |= 1 << slot; }
                }
            }
        }
    }
    Ok(map)
}

fn core_translate_one(map: &KeyMap, row: &KeyRow, state: u32, mut group: u8) -> GdkKeyTranslation {
    let shift = ACCEL_SHIFT | if map.core_lock == KEY_SHIFT_LOCK { ACCEL_LOCK } else { 0 };
    if core_symbol(row, group, 0) == NO_SYMBOL && core_symbol(row, group, 1) == NO_SYMBOL { group = 0; }
    let second = core_symbol(row, group, 1);
    let keypad = u32::from(map.num_lock) & state != 0
        && ((0xff80..=0xffbd).contains(&second) || (0x1100_0000..=0x1100_ffff).contains(&second));
    let mut level = u8::from(if keypad { state & shift == 0 } else { state & shift != 0 });
    if core_symbol(row, group, level) == NO_SYMBOL && core_symbol(row, group, 0) != NO_SYMBOL { level = 0; }
    let mut keyval = core_symbol(row, group, level);
    if !keypad && map.core_lock == KEY_CAPS_LOCK && state & ACCEL_LOCK != 0 { keyval = upper_keyval(keyval); }
    GdkKeyTranslation { keyval, effective_group: group, level, consumed_modifiers: 0 }
}

fn translate_core(map: &KeyMap, row: &KeyRow, state: u32, group: u8) -> GdkKeyTranslation {
    let mut res = core_translate_one(map, row, state, group);
    for slot in 0..CORE_MODIFIERS {
        let bit = 1 << slot;
        let (lo, hi) = if bit == u32::from(map.group_switch) { (0, 1) } else { (group, group) };
        if core_translate_one(map, row, state & !bit, lo).keyval != core_translate_one(map, row, state | bit, hi).keyval {
            res.consumed_modifiers |= bit;
        }
    }
    res
}

fn translate_xkb(map: &KeyMap, row: &KeyRow, state: u32, mut group: u8) -> GdkKeyTranslation {
    let groups = row.group_info & XKB_GROUP_COUNT_MASK;
    let mut res = GdkKeyTranslation { keyval: NO_SYMBOL, effective_group: 0, level: 0, consumed_modifiers: 0 };
    if groups == 0 { return res; }
    if group >= groups {
        group = match row.group_info & XKB_GROUP_ACTION_MASK {
            XKB_GROUP_CLAMP => groups - 1,
            XKB_GROUP_REDIRECT => {
                let r = (row.group_info & XKB_REDIRECT_GROUP_MASK) >> XKB_REDIRECT_GROUP_SHIFT;
                if r < groups { r } else { 0 }
            }
            _ => group % groups,
        };
    }
    let base = usize::from(group) * usize::from(row.width);
    let kind = &map.types[usize::from(row.types[usize::from(group)])];
    let (mut preserve, mut found) = (0, false);
    for entry in &kind.entries {
        if !entry.active || row.symbols[base + usize::from(entry.level)] == row.symbols[base] { continue; }
        let matches = state as u8 & kind.mask == entry.mask;
        if entry.mask.count_ones() == 1 || matches { res.consumed_modifiers |= u32::from(entry.mask & !entry.preserve); }
        if matches && !found { res.level = entry.level; preserve = entry.preserve; found = true; }
    }
    res.consumed_modifiers &= !u32::from(preserve);
    res.keyval = row.symbols[base + usize::from(res.level)];
    if state & !res.consumed_modifiers & ACCEL_LOCK != 0 { res.keyval = upper_keyval(res.keyval); }
    res.consumed_modifiers |= ACCEL_LOCK | XKB_CORE_GROUP_MASK;
    res.effective_group = group;
    res
}

struct Wire<'a> { bytes: &'a [u8], pos: usize }
impl<'a> Wire<'a> {
    fn new(bytes: &'a [u8]) -> Self { Self { bytes, pos: 0 } }
    fn take(&mut self, n: usize) -> Result<&'a [u8], ToolkitError> {
        let end = self.pos.checked_add(n).ok_or_else(err_invalid)?;
        let v = self.bytes.get(self.pos..end).ok_or_else(err_invalid)?;
        self.pos = end;
        Ok(v)
    }
    fn skip(&mut self, n: usize) -> Result<(), ToolkitError> { self.take(n).map(|_| ()) }
    fn u8(&mut self) -> Result<u8, ToolkitError> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> Result<u16, ToolkitError> { let b = self.take(2)?; Ok(u16::from_le_bytes([b[0], b[1]])) }
    fn u32(&mut self) -> Result<u32, ToolkitError> { let b = self.take(4)?; Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])) }
    fn boolean(&mut self) -> Result<bool, ToolkitError> { match self.u8()? { 0 => Ok(false), 1 => Ok(true), _ => Err(err_invalid()) } }
    fn align(&mut self) -> Result<(), ToolkitError> { self.skip((WIRE_WORD_BYTES - self.pos % WIRE_WORD_BYTES) % WIRE_WORD_BYTES) }
    fn finish(self) -> Result<(), ToolkitError> { if self.pos == self.bytes.len() { Ok(()) } else { Err(err_invalid()) } }
}

fn reply_bytes(reply: &X11Reply) -> Result<Vec<u8>, ToolkitError> {
    let l = &reply.header[4..REPLY_DATA_OFFSET];
    let declared = u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize;
    if reply.header[0] != 1 || declared.checked_mul(WIRE_WORD_BYTES) != Some(reply.additional.len()) {
        return Err(err_invalid());
    }
    let mut bytes = reply.header.to_vec();
    bytes.extend_from_slice(&reply.additional);
    Ok(bytes)
}

fn parse_xkb(obs: X11XkbMapObservation) -> Result<KeyMap, ToolkitError> {
    if obs.num_groups > XKB_GROUPS as u8 || (obs.num_groups != 0 && obs.state.group >= obs.num_groups) { return Err(err_invalid()); }
    let bytes = reply_bytes(&obs.mapping)?;
    if bytes.len() < XKB_MAP_FIXED_BYTES { return Err(err_invalid()); }
    let mut w = Wire::new(&bytes);
    w.skip(REPLY_DATA_OFFSET + 2)?;
    let (minimum, maximum, present) = (w.u8()?, w.u8()?, w.u16()?);
    let (first_type, n_types, total_types, first_symbol) = (w.u8()?, w.u8()?, w.u8()?, w.u8()?);
    let (total_symbols, n_symbols) = (w.u16()?, w.u8()?);
    w.skip(1)?;
    let (total_actions, n_actions) = (w.u16()?, w.u8()?);
    w.skip(1)?;
    let (n_behaviors, total_behaviors) = (w.u8()?, w.u8()?);
    w.skip(1)?;
    let (n_explicit, total_explicit, first_mod, n_mods, total_mods) = (w.u8()?, w.u8()?, w.u8()?, w.u8()?, w.u8()?);
    w.skip(1)?;
    let (n_vmod, total_vmod) = (w.u8()?, w.u8()?);
    w.skip(1)?;
    let virtual_mask = w.u16()?;
    let count = usize::from(maximum).checked_sub(usize::from(minimum)).and_then(|c| c.checked_add(1)).ok_or_else(err_invalid)?;
    if minimum < MIN_NATIVE_KEYCODE || present != XKB_REQUESTED_COMPONENTS || first_type != 0 || n_types == 0
        || n_types != total_types || first_symbol != minimum || usize::from(n_symbols) != count
        || first_mod != minimum || usize::from(n_mods) != count || total_actions != 0 || n_actions != 0
        || n_behaviors != 0 || total_behaviors != 0 || n_explicit != 0 || total_explicit != 0 || n_vmod != 0 || total_vmod != 0
    { return Err(err_invalid()); }
    let mut types = Vec::with_capacity(usize::from(n_types));
    for _ in 0..n_types {
        let mask = w.u8()?; w.skip(3)?;
        let (levels, entries_count, preserve) = (w.u8()?, w.u8()?, w.boolean()?); w.skip(1)?;
        if levels == 0 { return Err(err_invalid()); }
        let mut entries = Vec::with_capacity(usize::from(entries_count));
        for _ in 0..entries_count {
            let (active, emask, level) = (w.boolean()?, w.u8()?, w.u8()?); w.skip(5)?;
            if level >= levels { return Err(err_invalid()); }
            entries.push(KeyTypeEntry { active, mask: emask, level, preserve: 0 });
        }
        if preserve { for e in &mut entries { e.preserve = w.u8()?; w.skip(3)?; } }
        types.push(KeyType { mask, levels, entries });
    }
    let mut rows = Vec::with_capacity(usize::from(n_symbols));
    let mut symbol_total = 0usize;
    for _ in 0..n_symbols {
        let types_for_groups: [u8; XKB_GROUPS] = w.take(XKB_GROUPS)?.try_into().map_err(|_| err_invalid())?;
        let (group_info, width, n) = (w.u8()?, w.u8()?, usize::from(w.u16()?));
        let groups = usize::from(group_info & XKB_GROUP_COUNT_MASK);
        if groups > XKB_GROUPS || groups > usize::from(obs.num_groups) || n != groups * usize::from(width)
            || (groups != 0 && width == 0)
            || types_for_groups[..groups].iter().any(|k| types.get(usize::from(*k)).is_none_or(|t| t.levels > width))
        { return Err(err_invalid()); }
        let mut symbols = Vec::with_capacity(n);
        for _ in 0..n { symbols.push(w.u32()?); }
        symbol_total += n;
        rows.push(KeyRow { types: types_for_groups, group_info, width, symbols });
    }
    if symbol_total != usize::from(total_symbols) { return Err(err_invalid()); }
    let mut vbindings = [0u8; XKB_VIRTUAL_MODIFIERS];
    for (i, b) in vbindings.iter_mut().enumerate() { if virtual_mask & (1 << i) != 0 { *b = w.u8()?; } }
    w.align()?;
    let mut real_mods = [0u8; u8::MAX as usize + 1];
    for _ in 0..total_mods {
        let (code, mask) = (w.u8()?, w.u8()?);
        if code < minimum || code > maximum || mask == 0 || real_mods[usize::from(code)] != 0 { return Err(err_invalid()); }
        real_mods[usize::from(code)] = mask;
    }
    w.align()?; w.finish()?;
    let names_bytes = reply_bytes(&obs.names)?;
    let mut names = Wire::new(&names_bytes);
    names.skip(REPLY_DATA_OFFSET)?;
    if names.u32()? != XKB_VIRTUAL_NAMES { return Err(err_invalid()); }
    names.skip(4)?;
    let named_virtuals = names.u16()?;
    names.skip(CORE_REPLY_BYTES - names.pos)?;
    let mut virtual_roles = [0u32; CORE_MODIFIERS];
    for (i, binding) in vbindings.into_iter().enumerate() {
        if named_virtuals & (1 << i) == 0 { continue; }
        let atom = names.u32()?;
        for (ri, role) in [ACCEL_META, ACCEL_SUPER, ACCEL_HYPER].into_iter().enumerate() {
            if obs.virtual_role_atoms[ri].is_some_and(|v| v.id() == atom) {
                for (slot, roles) in virtual_roles.iter_mut().enumerate() {
                    if binding & (1 << slot) != 0 { *roles |= role; }
                }
            }
        }
    }
    names.finish()?;
    let mut map = KeyMap {
        minimum, rows, types, virtual_roles, num_lock: 0, scroll_lock: 0, group_switch: 0,
        core_lock: KEY_CAPS_LOCK, xkb: true, num_groups: obs.num_groups,
        modifier_keys: (0..=u8::MAX).filter(|c| real_mods[usize::from(*c)] != 0).collect(),
    };
    for (offset, row) in map.rows.iter().enumerate() {
        let mask = real_mods[usize::from(minimum) + offset];
        if row.symbols.contains(&KEY_NUM_LOCK) { map.num_lock |= mask; }
        if row.symbols.contains(&KEY_SCROLL_LOCK) { map.scroll_lock |= mask; }
    }
    Ok(map)
}

fn validate_state(map: &KeyMap, state: Option<KeymapState>) -> Result<(), ToolkitError> {
    if !map.xkb || map.num_groups == 0 { return Ok(()); }
    if state.ok_or_else(err_invalid)?.group >= map.num_groups { return Err(err_invalid()); }
    Ok(())
}
