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
