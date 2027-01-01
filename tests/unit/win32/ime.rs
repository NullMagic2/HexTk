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
