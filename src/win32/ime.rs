//! Win32 IMM32 Input Method Editor (IME) bridge for HexTk's `ImContext`.
//!
//! Handles `WM_IME_STARTCOMPOSITION`, `WM_IME_COMPOSITION` (`GCS_COMPSTR`, `GCS_COMPATTR`,
//! `GCS_CURSORPOS`, `GCS_RESULTSTR`), `WM_IME_ENDCOMPOSITION`, `WM_CHAR` surrogate pairs
//! (`Win+.` emoji picker), and caret positioning (`ImmSetCompositionWindow` /
//! `ImmSetCandidateWindow`). All `unsafe` `imm32.dll` calls are isolated inside `native_imm`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::geometry::GdkRectangle;
use crate::im_context::{ImContext, ImContextClass, ImError, ImPreedit, ImPreeditAttribute};
use crate::text_attributes::{TextAttributeKey, TextTagStyle, TextUnderline};
use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::{Arc, Mutex, PoisonError};

// IMM32 composition string query flags
pub(crate) const GCS_COMPSTR: u32 = 0x0008;
pub(crate) const GCS_COMPATTR: u32 = 0x0010;
pub(crate) const GCS_CURSORPOS: u32 = 0x0080;
pub(crate) const GCS_RESULTSTR: u32 = 0x0800;

// Composition / candidate form positioning styles
pub(crate) const CFS_POINT: u32 = 0x0002;
pub(crate) const CFS_FORCE_POSITION: u32 = 0x0020;
pub(crate) const CFS_CANDIDATEPOS: u32 = 0x0040;
pub(crate) const CFS_EXCLUDE: u32 = 0x0080;

// IMM32 composition clause attributes
pub(crate) const ATTR_INPUT: u8 = 0x00;
pub(crate) const ATTR_TARGET_CONVERTED: u8 = 0x01;
pub(crate) const ATTR_CONVERTED: u8 = 0x02;
pub(crate) const ATTR_TARGET_NOTCONVERTED: u8 = 0x03;

// ImmNotifyIME action/index for canceling composition
pub(crate) const NI_COMPOSITIONSTR: u32 = 0x0015;
pub(crate) const CPS_CANCEL: u32 = 0x0004;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CandidateForm {
    pub dw_index: u32,
    pub dw_style: u32,
    pub pt_current_pos: super::ffi::Point,
    pub rc_area: super::ffi::Rect,
}
const _: () = assert!(size_of::<CandidateForm>() == 32);

/// High-level IME event produced by the Win32 worker thread for HexTk's `ImContext`.
#[derive(Clone, Debug, PartialEq)]
pub enum Win32ImeEvent {
    PreeditStart { win_id: u32 },
    PreeditChanged { win_id: u32, preedit: ImPreedit },
    PreeditEnd { win_id: u32 },
    Commit { win_id: u32, text: String },
}

/// Command sent from UI-thread `ImContext` to the Win32 worker thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Win32ImeCommand {
    SetCursorLocation { win_id: u32, rect: GdkRectangle },
    Cancel { win_id: u32 },
}

/// Decodes a UTF-16 slice (possibly containing surrogate pairs from `Win+.` emoji or CJK
/// extension characters) into UTF-8 while stripping embedded NULs.
pub(crate) fn decode_utf16_text(units: &[u16]) -> String {
    let trimmed = units.iter().copied().take_while(|&u| u != 0);
    char::decode_utf16(trimmed)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Builds a validated HexTk `ImPreedit` from Windows IMM32 UTF-16 composition units,
/// optional per-UTF16-unit `GCS_COMPATTR` attribute bytes, and UTF-16 cursor index.
pub(crate) fn build_preedit(
    utf16_comp: &[u16],
    attrs: &[u8],
    cursor_utf16: usize,
) -> ImPreedit {
    let valid_len = utf16_comp.iter().position(|&u| u == 0).unwrap_or(utf16_comp.len());
    let units = &utf16_comp[..valid_len];
    let mut text = String::new();
    let mut cursor_characters = 0usize;
    let mut char_spans: Vec<(usize, usize, u8)> = Vec::new();
    let mut i = 0usize;
    let mut char_idx = 0usize;

    while i < units.len() {
        let u = units[i];
        let (ch, consumed) = if (0xD800..=0xDBFF).contains(&u)
            && i + 1 < units.len()
            && (0xDC00..=0xDFFF).contains(&units[i + 1])
        {
            let hi = u32::from(u - 0xD800);
            let lo = u32::from(units[i + 1] - 0xDC00);
            let scalar = 0x10000 + ((hi << 10) | lo);
            (char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER), 2)
        } else {
            (char::from_u32(u32::from(u)).unwrap_or(char::REPLACEMENT_CHARACTER), 1)
        };
        if i < cursor_utf16 {
            cursor_characters = char_idx + 1;
        }
        let start = text.len();
        text.push(ch);
        let end = text.len();
        let attr = attrs.get(i).copied().unwrap_or(ATTR_INPUT);
        char_spans.push((start, end, attr));
        i += consumed;
        char_idx += 1;
    }

    let mut attributes: Vec<ImPreeditAttribute> = Vec::new();
    for (start, end, attr) in char_spans {
        let underline = match attr {
            ATTR_TARGET_CONVERTED | ATTR_TARGET_NOTCONVERTED => TextUnderline::Double,
            ATTR_CONVERTED => TextUnderline::Low,
            _ => TextUnderline::Single,
        };
        if let Some(last) = attributes.last_mut()
            && last.end_byte == start
            && last.style.values.underline == underline
        {
            last.end_byte = end;
            continue;
        }
        let mut style = TextTagStyle::default();
        style.values.underline = underline;
        style.set_enabled(TextAttributeKey::Underline, true);
        attributes.push(ImPreeditAttribute { start_byte: start, end_byte: end, style });
    }

    ImPreedit { text, cursor_characters, attributes }
}

/// Accumulates UTF-16 high/low surrogate pairs arriving via `WM_CHAR` (e.g., `Win+.` emoji).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Utf16SurrogateAccumulator {
    pending_high: Option<u16>,
}

impl Utf16SurrogateAccumulator {
    /// Feeds a single UTF-16 code unit from `WM_CHAR`, returning a complete Unicode scalar
    /// once ready (ignoring ASCII control chars `< 0x20` handled via `WM_KEYDOWN`).
    pub(crate) fn push(&mut self, unit: u16) -> Option<char> {
        if (0xD800..=0xDBFF).contains(&unit) {
            self.pending_high = Some(unit);
            return None;
        }
        if (0xDC00..=0xDFFF).contains(&unit) {
            if let Some(hi) = self.pending_high.take() {
                let scalar = 0x10000 + ((u32::from(hi - 0xD800) << 10) | u32::from(unit - 0xDC00));
                return char::from_u32(scalar);
            }
            return None;
        }
        self.pending_high = None;
        if unit < 0x20 || unit == 0x7F {
            return None;
        }
        char::from_u32(u32::from(unit))
    }

    pub(crate) fn reset(&mut self) {
        self.pending_high = None;
    }
}

type ImeListener = Arc<dyn Fn(Win32ImeEvent) + Send + Sync>;

#[derive(Default)]
struct Win32ImeBridgeState {
    commands: VecDeque<Win32ImeCommand>,
    events: VecDeque<Win32ImeEvent>,
    active_preedit: Option<(u32, ImPreedit)>,
    listeners: Vec<(u64, ImeListener)>,
    next_listener_id: u64,
}

/// Thread-safe bridge connecting the Win32 IMM32 worker thread with HexTk's `ImContext`.
#[derive(Clone, Default)]
pub struct Win32ImeBridge {
    inner: Arc<Mutex<Win32ImeBridgeState>>,
}

impl Win32ImeBridge {
    pub(crate) fn set_cursor_location(&self, win_id: u32, rect: GdkRectangle) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.commands.push_back(Win32ImeCommand::SetCursorLocation { win_id, rect });
    }

    pub(crate) fn cancel_composition(&self, win_id: u32) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.commands.push_back(Win32ImeCommand::Cancel { win_id });
    }

    pub(crate) fn drain_commands(&self) -> Vec<Win32ImeCommand> {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.commands.drain(..).collect()
    }

    pub(crate) fn emit(&self, event: Win32ImeEvent) {
        let listeners = {
            let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            match &event {
                Win32ImeEvent::PreeditChanged { win_id, preedit } => {
                    st.active_preedit = Some((*win_id, preedit.clone()));
                }
                Win32ImeEvent::PreeditEnd { win_id } => {
                    if st.active_preedit.as_ref().is_some_and(|(id, _)| id == win_id) {
                        st.active_preedit = None;
                    }
                }
                Win32ImeEvent::Commit { win_id, .. } => {
                    if st.active_preedit.as_ref().is_some_and(|(id, _)| id == win_id) {
                        st.active_preedit = None;
                    }
                }
                Win32ImeEvent::PreeditStart { .. } => {}
            }
            if st.events.len() >= 512 {
                st.events.pop_front();
            }
            st.events.push_back(event.clone());
            st.listeners.iter().map(|(_, cb)| Arc::clone(cb)).collect::<Vec<_>>()
        };
        for cb in listeners {
            cb(event.clone());
        }
    }

    pub fn active_preedit(&self, win_id: u32) -> ImPreedit {
        let st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.active_preedit
            .as_ref()
            .filter(|(id, _)| *id == win_id)
            .map_or_else(ImPreedit::default, |(_, p)| p.clone())
    }

    pub fn poll_events(&self) -> Vec<Win32ImeEvent> {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.events.drain(..).collect()
    }

    pub fn add_event_listener(&self, listener: ImeListener) -> u64 {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.next_listener_id = st.next_listener_id.saturating_add(1).max(1);
        let id = st.next_listener_id;
        st.listeners.push((id, listener));
        id
    }

    pub fn remove_event_listener(&self, id: u64) -> bool {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let before = st.listeners.len();
        st.listeners.retain(|(existing, _)| *existing != id);
        st.listeners.len() != before
    }
}

/// `ImContextClass` implementation backed by `Win32ImeBridge` for native Windows IME support.
pub struct Win32ImContextClass {
    bridge: Win32ImeBridge,
    win_id: u32,
}

impl Win32ImContextClass {
    pub fn new(bridge: Win32ImeBridge, win_id: u32) -> Self {
        Self { bridge, win_id }
    }
}

impl ImContextClass for Win32ImContextClass {
    fn get_preedit_string(&self, _context: &ImContext) -> Result<ImPreedit, ImError> {
        Ok(self.bridge.active_preedit(self.win_id))
    }

    fn set_cursor_location(&self, _context: &ImContext, rectangle: GdkRectangle) -> Result<(), ImError> {
        self.bridge.set_cursor_location(self.win_id, rectangle);
        Ok(())
    }

    fn reset(&self, _context: &ImContext) -> Result<(), ImError> {
        self.bridge.cancel_composition(self.win_id);
        Ok(())
    }
}

/// Applies a `Win32ImeEvent` commit onto a HexTk `ImContext`.
pub fn dispatch_ime_commit(event: &Win32ImeEvent, context: &ImContext) -> Result<bool, ImError> {
    if let Win32ImeEvent::Commit { text, .. } = event
        && !text.is_empty()
    {
        context.emit_commit(text)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub(crate) mod native_imm {
    use super::super::ffi::{
        Bool32, CompositionForm, Dword, Himc, Hwnd, Long, Point, Rect,
    };
    use super::{
        CFS_CANDIDATEPOS, CFS_EXCLUDE, CFS_POINT, CPS_CANCEL, CandidateForm, GCS_COMPATTR,
        GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, NI_COMPOSITIONSTR, build_preedit,
        decode_utf16_text,
    };
    use crate::im_context::ImPreedit;
    use libloading::Library;
    use std::ffi::c_void;
    use std::ptr;

    pub(crate) struct Imm32Api {
        _lib: Library,
        imm_get_context: unsafe extern "system" fn(Hwnd) -> Himc,
        imm_release_context: unsafe extern "system" fn(Hwnd, Himc) -> Bool32,
        imm_get_composition_string_w:
            unsafe extern "system" fn(Himc, Dword, *mut c_void, Dword) -> Long,
        imm_set_composition_window: unsafe extern "system" fn(Himc, *const CompositionForm) -> Bool32,
        imm_set_candidate_window: unsafe extern "system" fn(Himc, *const CandidateForm) -> Bool32,
        imm_notify_ime: unsafe extern "system" fn(Himc, Dword, Dword, Dword) -> Bool32,
    }

    impl Imm32Api {
        pub(crate) fn load() -> Option<Self> {
            let lib = unsafe { Library::new("imm32.dll") }.ok()?;
            unsafe {
                let imm_get_context = *lib.get(b"ImmGetContext\0").ok()?;
                let imm_release_context = *lib.get(b"ImmReleaseContext\0").ok()?;
                let imm_get_composition_string_w = *lib.get(b"ImmGetCompositionStringW\0").ok()?;
                let imm_set_composition_window = *lib.get(b"ImmSetCompositionWindow\0").ok()?;
                let imm_set_candidate_window = *lib.get(b"ImmSetCandidateWindow\0").ok()?;
                let imm_notify_ime = *lib.get(b"ImmNotifyIME\0").ok()?;
                Some(Self {
                    _lib: lib,
                    imm_get_context,
                    imm_release_context,
                    imm_get_composition_string_w,
                    imm_set_composition_window,
                    imm_set_candidate_window,
                    imm_notify_ime,
                })
            }
        }

        /// Reads live preedit and/or committed result strings from `hwnd` during `WM_IME_COMPOSITION`.
        pub(crate) fn read_composition(
            &self,
            hwnd: usize,
            lparam: isize,
        ) -> (Option<ImPreedit>, Option<String>) {
            if hwnd == 0 {
                return (None, None);
            }
            let himc = unsafe { (self.imm_get_context)(hwnd as Hwnd) };
            if himc.is_null() {
                return (None, None);
            }
            let flags = lparam as u32;
            let mut preedit = None;
            let mut result = None;

            if (flags & GCS_COMPSTR) != 0 {
                let bytes = unsafe {
                    (self.imm_get_composition_string_w)(himc, GCS_COMPSTR, ptr::null_mut(), 0)
                };
                if bytes >= 0 {
                    let mut units = vec![0u16; (bytes as usize) / 2];
                    if bytes > 0 {
                        let _ = unsafe {
                            (self.imm_get_composition_string_w)(
                                himc,
                                GCS_COMPSTR,
                                units.as_mut_ptr().cast(),
                                bytes as Dword,
                            )
                        };
                    }
                    let mut attrs = Vec::new();
                    if (flags & GCS_COMPATTR) != 0 {
                        let abytes = unsafe {
                            (self.imm_get_composition_string_w)(himc, GCS_COMPATTR, ptr::null_mut(), 0)
                        };
                        if abytes > 0 {
                            attrs.resize(abytes as usize, 0);
                            let _ = unsafe {
                                (self.imm_get_composition_string_w)(
                                    himc,
                                    GCS_COMPATTR,
                                    attrs.as_mut_ptr().cast(),
                                    abytes as Dword,
                                )
                            };
                        }
                    }
                    let cursor = if (flags & GCS_CURSORPOS) != 0 {
                        let pos = unsafe {
                            (self.imm_get_composition_string_w)(himc, GCS_CURSORPOS, ptr::null_mut(), 0)
                        };
                        pos.max(0) as usize
                    } else {
                        units.len()
                    };
                    preedit = Some(build_preedit(&units, &attrs, cursor));
                }
            }

            if (flags & GCS_RESULTSTR) != 0 {
                let bytes = unsafe {
                    (self.imm_get_composition_string_w)(himc, GCS_RESULTSTR, ptr::null_mut(), 0)
                };
                if bytes > 0 {
                    let mut units = vec![0u16; (bytes as usize) / 2];
                    let _ = unsafe {
                        (self.imm_get_composition_string_w)(
                            himc,
                            GCS_RESULTSTR,
                            units.as_mut_ptr().cast(),
                            bytes as Dword,
                        )
                    };
                    let text = decode_utf16_text(&units);
                    if !text.is_empty() {
                        result = Some(text);
                    }
                }
            }

            let _ = unsafe { (self.imm_release_context)(hwnd as Hwnd, himc) };
            (preedit, result)
        }

        /// Positions both the IMM32 composition window and candidate popup at the widget caret.
        pub(crate) fn set_caret_rect(&self, hwnd: usize, x: i32, y: i32, w: i32, h: i32) {
            if hwnd == 0 {
                return;
            }
            let himc = unsafe { (self.imm_get_context)(hwnd as Hwnd) };
            if himc.is_null() {
                return;
            }
            let area = Rect {
                left: x,
                top: y,
                right: x.saturating_add(w.max(1)),
                bottom: y.saturating_add(h.max(1)),
            };
            let comp = CompositionForm {
                dw_style: CFS_POINT,
                pt_current_pos: Point { x, y: area.bottom },
                rc_area: area,
            };
            let _ = unsafe { (self.imm_set_composition_window)(himc, &comp) };
            let cand = CandidateForm {
                dw_index: 0,
                dw_style: CFS_EXCLUDE | CFS_CANDIDATEPOS,
                pt_current_pos: Point { x, y: area.bottom },
                rc_area: area,
            };
            let _ = unsafe { (self.imm_set_candidate_window)(himc, &cand) };
            let _ = unsafe { (self.imm_release_context)(hwnd as Hwnd, himc) };
        }

        pub(crate) fn cancel_composition(&self, hwnd: usize) {
            if hwnd == 0 {
                return;
            }
            let himc = unsafe { (self.imm_get_context)(hwnd as Hwnd) };
            if himc.is_null() {
                return;
            }
            let _ = unsafe { (self.imm_notify_ime)(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0) };
            let _ = unsafe { (self.imm_release_context)(hwnd as Hwnd, himc) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn build_preedit_merges_imm32_clauses_and_maps_utf16_surrogate_cursor() {
        // "日本🚀" in UTF-16: '日' (1), '本' (1), '🚀' (2 units: 0xD83D, 0xDE80)
        let units: Vec<u16> = "日本🚀".encode_utf16().collect();
        assert_eq!(units.len(), 4);
        let attrs = [ATTR_TARGET_CONVERTED, ATTR_TARGET_CONVERTED, ATTR_INPUT, ATTR_INPUT];
        let preedit = build_preedit(&units, &attrs, 2);
        assert_eq!(preedit.text, "日本🚀");
        assert_eq!(preedit.cursor_characters, 2);
        assert_eq!(preedit.attributes.len(), 2);
        assert_eq!(preedit.attributes[0].start_byte, 0);
        assert_eq!(preedit.attributes[0].end_byte, "日本".len());
        assert_eq!(preedit.attributes[0].style.values.underline, TextUnderline::Double);
        assert_eq!(preedit.attributes[1].start_byte, "日本".len());
        assert_eq!(preedit.attributes[1].end_byte, "日本🚀".len());
        assert_eq!(preedit.attributes[1].style.values.underline, TextUnderline::Single);
    }

    #[test]
    fn surrogate_accumulator_decodes_win_dot_emoji_and_ignores_controls() {
        let mut acc = Utf16SurrogateAccumulator::default();
        assert_eq!(acc.push(0x000D), None); // CR ignored
        assert_eq!(acc.push('ç' as u16), Some('ç'));
        // Rocket emoji U+1F680 = 0xD83D, 0xDE80
        assert_eq!(acc.push(0xD83D), None);
        assert_eq!(acc.push(0xDE80), Some('🚀'));
    }

    #[test]
    fn win32_ime_bridge_tracks_preedit_caret_and_dispatches_commits() {
        let bridge = Win32ImeBridge::default();
        let class = Rc::new(Win32ImContextClass::new(bridge.clone(), 42));
        let ctx = ImContext::with_class(class);
        let committed = Rc::new(RefCell::new(Vec::new()));
        let committed_clone = Rc::clone(&committed);
        ctx.connect_commit(move |text| committed_clone.borrow_mut().push(text.clone()));

        let caret = GdkRectangle { x: 120, y: 48, width: 2, height: 18 };
        ctx.set_cursor_location(caret).unwrap();
        assert_eq!(
            bridge.drain_commands(),
            vec![Win32ImeCommand::SetCursorLocation { win_id: 42, rect: caret }]
        );

        let units: Vec<u16> = "かんじ".encode_utf16().collect();
        let preedit = build_preedit(&units, &[ATTR_INPUT; 3], 3);
        bridge.emit(Win32ImeEvent::PreeditChanged { win_id: 42, preedit: preedit.clone() });
        assert_eq!(ctx.get_preedit_string().unwrap().text, "かんじ");

        let ev = Win32ImeEvent::Commit { win_id: 42, text: "漢字".to_owned() };
        bridge.emit(ev.clone());
        assert!(dispatch_ime_commit(&ev, &ctx).unwrap());
        assert_eq!(committed.borrow().as_slice(), ["漢字"]);
        assert!(ctx.get_preedit_string().unwrap().text.is_empty());
    }
}
