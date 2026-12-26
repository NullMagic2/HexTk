//! Win32 keyboard, modifier, pointer, wheel, and hit-testing translation into HexTk X11 input events.
//!
//! Keeps all `unsafe` Win32 API calls inside `crate::win32::ffi` while providing exact
//! virtual-key / scan-code → X11 keycode mapping, PT-BR ABNT2 & international dead-key keysyms,
//! X11 modifier masks, and high-resolution precision-touchpad scroll accumulation.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::keysym::unicode_to_keyval;

// Standard Windows Virtual-Key (VK_*) codes
pub(crate) const VK_BACK: u16 = 0x08;
pub(crate) const VK_TAB: u16 = 0x09;
pub(crate) const VK_RETURN: u16 = 0x0D;
pub(crate) const VK_SHIFT: u16 = 0x10;
pub(crate) const VK_CONTROL: u16 = 0x11;
pub(crate) const VK_MENU: u16 = 0x12;
pub(crate) const VK_PAUSE: u16 = 0x13;
pub(crate) const VK_CAPITAL: u16 = 0x14;
pub(crate) const VK_ESCAPE: u16 = 0x1B;
pub(crate) const VK_SPACE: u16 = 0x20;
pub(crate) const VK_PRIOR: u16 = 0x21;
pub(crate) const VK_NEXT: u16 = 0x22;
pub(crate) const VK_END: u16 = 0x23;
pub(crate) const VK_HOME: u16 = 0x24;
pub(crate) const VK_LEFT: u16 = 0x25;
pub(crate) const VK_UP: u16 = 0x26;
pub(crate) const VK_RIGHT: u16 = 0x27;
pub(crate) const VK_DOWN: u16 = 0x28;
pub(crate) const VK_SNAPSHOT: u16 = 0x2C;
pub(crate) const VK_INSERT: u16 = 0x2D;
pub(crate) const VK_DELETE: u16 = 0x2E;
pub(crate) const VK_LWIN: u16 = 0x5B;
pub(crate) const VK_RWIN: u16 = 0x5C;
pub(crate) const VK_APPS: u16 = 0x5D;
pub(crate) const VK_NUMPAD0: u16 = 0x60;
pub(crate) const VK_NUMPAD1: u16 = 0x61;
pub(crate) const VK_NUMPAD2: u16 = 0x62;
pub(crate) const VK_NUMPAD3: u16 = 0x63;
pub(crate) const VK_NUMPAD4: u16 = 0x64;
pub(crate) const VK_NUMPAD5: u16 = 0x65;
pub(crate) const VK_NUMPAD6: u16 = 0x66;
pub(crate) const VK_NUMPAD7: u16 = 0x67;
pub(crate) const VK_NUMPAD8: u16 = 0x68;
pub(crate) const VK_NUMPAD9: u16 = 0x69;
pub(crate) const VK_MULTIPLY: u16 = 0x6A;
pub(crate) const VK_ADD: u16 = 0x6B;
pub(crate) const VK_SUBTRACT: u16 = 0x6D;
pub(crate) const VK_DECIMAL: u16 = 0x6E;
pub(crate) const VK_DIVIDE: u16 = 0x6F;
pub(crate) const VK_F1: u16 = 0x70;
pub(crate) const VK_F12: u16 = 0x7B;
pub(crate) const VK_NUMLOCK: u16 = 0x90;
pub(crate) const VK_SCROLL: u16 = 0x91;
pub(crate) const VK_LSHIFT: u16 = 0xA0;
pub(crate) const VK_RSHIFT: u16 = 0xA1;
pub(crate) const VK_LCONTROL: u16 = 0xA2;
pub(crate) const VK_RCONTROL: u16 = 0xA3;
pub(crate) const VK_LMENU: u16 = 0xA4;
pub(crate) const VK_RMENU: u16 = 0xA5;
pub(crate) const VK_OEM_1: u16 = 0xBA;
pub(crate) const VK_OEM_PLUS: u16 = 0xBB;
pub(crate) const VK_OEM_COMMA: u16 = 0xBC;
pub(crate) const VK_OEM_MINUS: u16 = 0xBD;
pub(crate) const VK_OEM_PERIOD: u16 = 0xBE;
pub(crate) const VK_OEM_2: u16 = 0xBF;
pub(crate) const VK_OEM_3: u16 = 0xC0;
pub(crate) const VK_ABNT_C1: u16 = 0xC1;
pub(crate) const VK_ABNT_C2: u16 = 0xC2;
pub(crate) const VK_OEM_4: u16 = 0xDB;
pub(crate) const VK_OEM_5: u16 = 0xDC;
pub(crate) const VK_OEM_6: u16 = 0xDD;
pub(crate) const VK_OEM_7: u16 = 0xDE;
pub(crate) const VK_OEM_102: u16 = 0xE2;

// Standard X11 modifier & mouse-button state bits expected by HexTk's GdkKeymap/GdkWindow
pub(crate) const MOD_SHIFT: u16 = 1 << 0;
pub(crate) const MOD_LOCK: u16 = 1 << 1;
pub(crate) const MOD_CONTROL: u16 = 1 << 2;
pub(crate) const MOD_ALT: u16 = 1 << 3;
pub(crate) const MOD_NUMLOCK: u16 = 1 << 4;
pub(crate) const MOD_SUPER: u16 = 1 << 6;
pub(crate) const MOD_ALTGR: u16 = 1 << 7;
pub(crate) const BTN_MASK_1: u16 = 1 << 8;
pub(crate) const BTN_MASK_2: u16 = 1 << 9;
pub(crate) const BTN_MASK_3: u16 = 1 << 10;

/// Standard Windows wheel detent (`WHEEL_DELTA`).
pub(crate) const WHEEL_DELTA: i32 = 120;

/// Builds the X11 modifier mask (`state`) from Windows key/button flags.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32Modifiers {
    pub shift: bool,
    pub caps_lock: bool,
    pub control: bool,
    pub alt: bool,
    pub num_lock: bool,
    pub super_key: bool,
    pub altgr: bool,
    pub button1: bool,
    pub button2: bool,
    pub button3: bool,
}

impl Win32Modifiers {
    pub(crate) const fn to_x11_state(self) -> u16 {
        let mut s = 0u16;
        if self.shift { s |= MOD_SHIFT; }
        if self.caps_lock { s |= MOD_LOCK; }
        if self.control { s |= MOD_CONTROL; }
        if self.alt { s |= MOD_ALT; }
        if self.num_lock { s |= MOD_NUMLOCK; }
        if self.super_key { s |= MOD_SUPER; }
        if self.altgr { s |= MOD_ALTGR; }
        if self.button1 { s |= BTN_MASK_1; }
        if self.button2 { s |= BTN_MASK_2; }
        if self.button3 { s |= BTN_MASK_3; }
        s
    }
}

/// Maps a Windows pointer button index (1=Left, 2=Middle, 3=Right, 8=X1, 9=X2) to X11 button bit.
pub(crate) const fn pointer_button_mask(button: u8) -> u16 {
    match button {
        1 => BTN_MASK_1,
        2 => BTN_MASK_2,
        3 => BTN_MASK_3,
        _ => 0,
    }
}

/// Maps a Windows `(vk, scancode, extended)` key event to an X11 evdev-compatible keycode (`8..=255`).
pub(crate) const fn win32_key_to_x11_keycode(vk: u16, scancode: u8, extended: bool) -> u8 {
    // Disambiguate left/right modifiers and extended navigation keys first.
    match vk {
        VK_SHIFT => return if scancode == 0x36 { 62 } else { 50 },
        VK_LSHIFT => return 50,
        VK_RSHIFT => return 62,
        VK_CONTROL => return if extended { 105 } else { 37 },
        VK_LCONTROL => return 37,
        VK_RCONTROL => return 105,
        VK_MENU => return if extended { 108 } else { 64 },
        VK_LMENU => return 64,
        VK_RMENU => return 108,
        VK_LWIN => return 133,
        VK_RWIN => return 134,
        VK_APPS => return 135,
        VK_RETURN => return if extended { 104 } else { 36 },
        VK_DIVIDE => return 106,
        VK_SNAPSHOT => return 107,
        VK_PAUSE => return 127,
        VK_HOME => return 110,
        VK_UP => return 111,
        VK_PRIOR => return 112,
        VK_LEFT => return 113,
        VK_RIGHT => return 114,
        VK_END => return 115,
        VK_DOWN => return 116,
        VK_NEXT => return 117,
        VK_INSERT => return 118,
        VK_DELETE => return 119,
        VK_ABNT_C1 => return 97,
        VK_ABNT_C2 => return 129,
        VK_OEM_102 => return 94,
        _ => {}
    }

    // Standard PC/AT Set-1 scancodes match Linux evdev keycodes 1:1 with +8 X11 offset.
    if scancode > 0 && scancode <= 0x58 && !extended {
        return scancode + 8;
    }

    // Virtual-key fallback for injected/synthesized events without a hardware scancode.
    match vk {
        VK_ESCAPE => 9,
        0x31..=0x39 => (vk - 0x31) as u8 + 10,
        0x30 => 19,
        VK_OEM_MINUS => 20,
        VK_OEM_PLUS => 21,
        VK_BACK => 22,
        VK_TAB => 23,
        0x51 => 24, // Q
        0x57 => 25, // W
        0x45 => 26, // E
        0x52 => 27, // R
        0x54 => 28, // T
        0x59 => 29, // Y
        0x55 => 30, // U
        0x49 => 31, // I
        0x4F => 32, // O
        0x50 => 33, // P
        VK_OEM_4 => 34,
        VK_OEM_6 => 35,
        0x41 => 38, // A
        0x53 => 39, // S
        0x44 => 40, // D
        0x46 => 41, // F
        0x47 => 42, // G
        0x48 => 43, // H
        0x4A => 44, // J
        0x4B => 45, // K
        0x4C => 46, // L
        VK_OEM_1 => 47,
        VK_OEM_7 => 48,
        VK_OEM_3 => 49,
        VK_OEM_5 => 51,
        0x5A => 52, // Z
        0x58 => 53, // X
        0x43 => 54, // C
        0x56 => 55, // V
        0x42 => 56, // B
        0x4E => 57, // N
        0x4D => 58, // M
        VK_OEM_COMMA => 59,
        VK_OEM_PERIOD => 60,
        VK_OEM_2 => 61,
        VK_MULTIPLY => 63,
        VK_SPACE => 65,
        VK_CAPITAL => 66,
        VK_F1..=0x79 => (vk - VK_F1) as u8 + 67,
        VK_NUMLOCK => 77,
        VK_SCROLL => 78,
        VK_NUMPAD7 => 79,
        VK_NUMPAD8 => 80,
        VK_NUMPAD9 => 81,
        VK_SUBTRACT => 82,
        VK_NUMPAD4 => 83,
        VK_NUMPAD5 => 84,
        VK_NUMPAD6 => 85,
        VK_ADD => 86,
        VK_NUMPAD1 => 87,
        VK_NUMPAD2 => 88,
        VK_NUMPAD3 => 89,
        VK_NUMPAD0 => 90,
        VK_DECIMAL => 91,
        0x7A => 95, // F11
        VK_F12 => 96,
        _ => 0,
    }
}

/// Converts a Unicode character emitted by Windows `ToUnicodeEx` (regular or dead key) into
/// its corresponding X11/GDK keysym.
pub(crate) fn unicode_char_to_keysym(ch: char, is_dead: bool) -> u32 {
    if is_dead {
        return match ch {
            '`' => 0xfe50,       // dead_grave
            '\'' | '´' => 0xfe51, // dead_acute
            '^' => 0xfe52,       // dead_circumflex
            '~' => 0xfe53,       // dead_tilde
            '¨' | '"' => 0xfe57, // dead_diaeresis
            '°' => 0xfe58,       // dead_abovering
            '¸' => 0xfe5b,       // dead_cedilla
            'ˇ' => 0xfe5a,       // dead_caron
            other => unicode_to_keyval(other),
        };
    }
    unicode_to_keyval(ch)
}

/// Default 4-level `[base, shift, altgr, shift+altgr]` X11 keysyms for evdev-style keycodes `8..=255`.
/// Used as baseline and merged with live OS layout probes from `ToUnicodeEx` on Windows.
pub(crate) fn default_x11_keysyms(x11_kc: u8) -> [u32; 4] {
    let letter = |b: u8| [u32::from(b), u32::from(b.to_ascii_uppercase()), 0, 0];
    let pair = |a: u32, b: u32| [a, b, 0, 0];
    let same = |k: u32| [k, k, k, k];
    match x11_kc {
        9 => same(0xff1b),            // Escape
        10 => pair(b'1' as u32, b'!' as u32),
        11 => pair(b'2' as u32, b'@' as u32),
        12 => pair(b'3' as u32, b'#' as u32),
        13 => pair(b'4' as u32, b'$' as u32),
        14 => pair(b'5' as u32, b'%' as u32),
        15 => pair(b'6' as u32, b'^' as u32),
        16 => pair(b'7' as u32, b'&' as u32),
        17 => pair(b'8' as u32, b'*' as u32),
        18 => pair(b'9' as u32, b'(' as u32),
        19 => pair(b'0' as u32, b')' as u32),
        20 => pair(b'-' as u32, b'_' as u32),
        21 => pair(b'=' as u32, b'+' as u32),
        22 => same(0xff08),           // BackSpace
        23 => pair(0xff09, 0xfe20),   // Tab / ISO_Left_Tab
        24..=33 => letter(b"qwertyuiop"[(x11_kc - 24) as usize]),
        34 => pair(b'[' as u32, b'{' as u32),
        35 => pair(b']' as u32, b'}' as u32),
        36 => same(0xff0d),           // Return
        37 => same(0xffe3),           // Control_L
        38..=46 => letter(b"asdfghjkl"[(x11_kc - 38) as usize]),
        47 => pair(b';' as u32, b':' as u32),
        48 => pair(b'\'' as u32, b'"' as u32),
        49 => pair(b'`' as u32, b'~' as u32),
        50 => same(0xffe1),           // Shift_L
        51 => pair(b'\\' as u32, b'|' as u32),
        52..=58 => letter(b"zxcvbnm"[(x11_kc - 52) as usize]),
        59 => pair(b',' as u32, b'<' as u32),
        60 => pair(b'.' as u32, b'>' as u32),
        61 => pair(b'/' as u32, b'?' as u32),
        62 => same(0xffe2),           // Shift_R
        63 => same(0xffaa),           // KP_Multiply
        64 => same(0xffe9),           // Alt_L
        65 => same(0x0020),           // space
        66 => same(0xffe5),           // Caps_Lock
        67..=76 => same(0xffbe + (x11_kc - 67) as u32), // F1..F10
        77 => same(0xff7f),           // Num_Lock
        78 => same(0xff14),           // Scroll_Lock
        79 => pair(0xff95, 0xffb7),   // KP_Home / KP_7
        80 => pair(0xff97, 0xffb8),   // KP_Up / KP_8
        81 => pair(0xff9a, 0xffb9),   // KP_Prior / KP_9
        82 => same(0xffad),           // KP_Subtract
        83 => pair(0xff96, 0xffb4),   // KP_Left / KP_4
        84 => pair(0xff9d, 0xffb5),   // KP_Begin / KP_5
        85 => pair(0xff98, 0xffb6),   // KP_Right / KP_6
        86 => same(0xffab),           // KP_Add
        87 => pair(0xff9c, 0xffb1),   // KP_End / KP_1
        88 => pair(0xff99, 0xffb2),   // KP_Down / KP_2
        89 => pair(0xff9b, 0xffb3),   // KP_Next / KP_3
        90 => pair(0xff9e, 0xffb0),   // KP_Insert / KP_0
        91 => pair(0xff9f, 0xffae),   // KP_Delete / KP_Decimal
        94 => pair(b'\\' as u32, b'|' as u32), // OEM_102 (ISO / ABNT2)
        95 => same(0xffc8),           // F11
        96 => same(0xffc9),           // F12
        97 => pair(b'/' as u32, b'?' as u32),  // ABNT_C1
        104 => same(0xff8d),          // KP_Enter
        105 => same(0xffe4),          // Control_R
        106 => same(0xffaf),          // KP_Divide
        107 => same(0xff61),          // Print
        108 => same(0xfe03),          // ISO_Level3_Shift (AltGr)
        110 => same(0xff50),          // Home
        111 => same(0xff52),          // Up
        112 => same(0xff55),          // Prior / Page_Up
        113 => same(0xff51),          // Left
        114 => same(0xff53),          // Right
        115 => same(0xff57),          // End
        116 => same(0xff54),          // Down
        117 => same(0xff56),          // Next / Page_Down
        118 => same(0xff63),          // Insert
        119 => same(0xffff),          // Delete
        127 => same(0xff13),          // Pause
        129 => same(0xffae),          // KP_Decimal (ABNT_C2)
        133 => same(0xffeb),          // Super_L
        134 => same(0xffec),          // Super_R
        135 => same(0xff67),          // Menu
        _ => [0, 0, 0, 0],
    }
}

/// Accumulates sub-detent `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` deltas from precision touchpads
/// and high-resolution mice, emitting exact X11 scroll buttons (`4`=Up, `5`=Down, `6`=Left, `7`=Right).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct WheelAccumulator {
    vertical: i32,
    horizontal: i32,
}

impl WheelAccumulator {
    /// Feeds a raw signed `WM_MOUSEWHEEL` (`horizontal = false`) or `WM_MOUSEHWHEEL`
    /// (`horizontal = true`) delta and returns the sequence of discrete X11 scroll buttons.
    pub(crate) fn push(&mut self, horizontal: bool, delta: i16) -> Vec<u8> {
        let delta = i32::from(delta);
        if delta == 0 {
            return Vec::new();
        }
        let (acc, pos_btn, neg_btn) = if horizontal {
            // Win32 WM_MOUSEHWHEEL: positive = right (Button 7), negative = left (Button 6)
            (&mut self.horizontal, 7u8, 6u8)
        } else {
            // Win32 WM_MOUSEWHEEL: positive = up (Button 4), negative = down (Button 5)
            (&mut self.vertical, 4u8, 5u8)
        };
        // Reset opposite-direction residual so direction reversals respond immediately.
        if (*acc > 0 && delta < 0) || (*acc < 0 && delta > 0) {
            *acc = 0;
        }
        *acc = acc.saturating_add(delta);
        let mut out = Vec::new();
        while *acc >= WHEEL_DELTA {
            *acc -= WHEEL_DELTA;
            out.push(pos_btn);
        }
        while *acc <= -WHEEL_DELTA {
            *acc += WHEEL_DELTA;
            out.push(neg_btn);
        }
        out
    }

    pub(crate) fn reset(&mut self) {
        self.vertical = 0;
        self.horizontal = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_vk_and_scancodes_map_to_expected_x11_keycodes() {
        // Left vs right Shift, Control, Alt, AltGr, Super
        assert_eq!(win32_key_to_x11_keycode(VK_SHIFT, 0x2A, false), 50);
        assert_eq!(win32_key_to_x11_keycode(VK_SHIFT, 0x36, false), 62);
        assert_eq!(win32_key_to_x11_keycode(VK_CONTROL, 0x1D, false), 37);
        assert_eq!(win32_key_to_x11_keycode(VK_CONTROL, 0x1D, true), 105);
        assert_eq!(win32_key_to_x11_keycode(VK_MENU, 0x38, false), 64);
        assert_eq!(win32_key_to_x11_keycode(VK_MENU, 0x38, true), 108);
        assert_eq!(win32_key_to_x11_keycode(VK_LWIN, 0x5B, true), 133);
        // Arrows & Enter vs KP_Enter
        assert_eq!(win32_key_to_x11_keycode(VK_RETURN, 0x1C, false), 36);
        assert_eq!(win32_key_to_x11_keycode(VK_RETURN, 0x1C, true), 104);
        assert_eq!(win32_key_to_x11_keycode(VK_LEFT, 0x4B, true), 113);
        assert_eq!(win32_key_to_x11_keycode(VK_RIGHT, 0x4D, true), 114);
        // PT-BR ABNT2 extra keys
        assert_eq!(win32_key_to_x11_keycode(VK_OEM_102, 0x56, false), 94);
        assert_eq!(win32_key_to_x11_keycode(VK_ABNT_C1, 0x73, false), 97);
    }

    #[test]
    fn dead_keys_and_portuguese_unicode_convert_to_x11_keysyms() {
        assert_eq!(unicode_char_to_keysym('´', true), 0xfe51); // dead_acute
        assert_eq!(unicode_char_to_keysym('~', true), 0xfe53); // dead_tilde
        assert_eq!(unicode_char_to_keysym('^', true), 0xfe52); // dead_circumflex
        assert_eq!(unicode_char_to_keysym('`', true), 0xfe50); // dead_grave
        assert_eq!(unicode_char_to_keysym('ç', false), 0x00e7); // ccedilla
        assert_eq!(unicode_char_to_keysym('ã', false), 0x00e3); // atilde
    }

    #[test]
    fn wheel_accumulator_handles_high_res_touchpad_and_reversal() {
        let mut wheel = WheelAccumulator::default();
        // Three 40-unit precision touchpad ticks accumulate to one Up notch (Button 4)
        assert!(wheel.push(false, 40).is_empty());
        assert!(wheel.push(false, 40).is_empty());
        assert_eq!(wheel.push(false, 40), vec![4]);
        // Partial residual resets immediately on direction change
        assert!(wheel.push(false, 60).is_empty());
        assert_eq!(wheel.push(false, -120), vec![5]);
        // Horizontal scroll: +120 -> Right (7), -240 -> Left (6, 6)
        assert_eq!(wheel.push(true, 120), vec![7]);
        assert_eq!(wheel.push(true, -240), vec![6, 6]);
    }

    #[test]
    fn win32_modifiers_encode_exact_x11_state_bits() {
        let mods = Win32Modifiers {
            shift: true,
            control: true,
            alt: true,
            super_key: true,
            button1: true,
            ..Win32Modifiers::default()
        };
        assert_eq!(mods.to_x11_state(), MOD_SHIFT | MOD_CONTROL | MOD_ALT | MOD_SUPER | BTN_MASK_1);
    }
}
