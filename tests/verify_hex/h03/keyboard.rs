//! Module: hex_toolkit.tests.verify_hex.h03.keyboard
//! Purpose: Prove core keymap snapshots, modifier roles, action and text mappers and keysyms.
//! Created: 2026-11-18
//! Architecture: Keymaps and modifier maps are parsed from exact synthetic GetKeyboardMapping
//! and GetModifierMapping replies, so every column is known. Mapper scopes use real window
//! tokens from an Xvfb connection; focus identities come from a local InputRouter.

use crate::hex_h03_support::{
    FAKE_MAX_KEYCODE, FAKE_MIN_KEYCODE, connect, core_reply, key, keymap, modifier_map, window,
};
use hex_toolkit::entry::EntryCursorMovement;
use hex_toolkit::input::{ActivationKey, FocusDirection, InputRouter, InputTargetId};
use hex_toolkit::keysym;
use hex_toolkit::x11::{
    X11Event, X11EventKind, X11EventMask, X11InputKind, X11MappingChange, X11MappingKind,
    X11Request, X11Window,
};
use hex_toolkit::x11_input::X11KeyAction;
use hex_toolkit::x11_keyboard::{
    X11_GET_KEYBOARD_MAPPING_OPCODE, X11_GET_MODIFIER_MAPPING_OPCODE, X11CoreKeyPolicy,
    X11CoreKeymap, X11CoreLockRole, X11CoreModifierMap, X11CoreModifierSlot, X11CoreTextCommand,
    X11CoreTextPolicy, X11KeyReleaseDisposition, X11KeyRepeatPolicy, X11KeyboardError,
    X11KeyboardMapper, X11KeyboardMappingRequest, X11KeyboardRange, X11ModifierMappingRequest,
    X11TextKeyboardMapper,
};
use hex_toolkit::{Button, PixelRect};

const ROOT: u32 = 0x0000_0777;
const SHIFT: u16 = 1;
const LOCK: u16 = 1 << 1;
const CONTROL: u16 = 1 << 2;
const MOD1: u16 = 1 << 3;
const MOD2: u16 = 1 << 4;
const MOD5: u16 = 1 << 7;
const UNKNOWN_STATE: u16 = 1 << 13;
const FIRST: u8 = 10;
const RETURN: u8 = 10;
const TAB: u8 = 11;
const SPACE: u8 = 12;
const LETTER_A: u8 = 13;
const KEYPAD_END: u8 = 14;
const LETTER_Q: u8 = 15;
const NUM_LOCK: u8 = 16;
const CAPS_LOCK: u8 = 17;
const MODE_SWITCH: u8 = 18;
const BACKSPACE: u8 = 19;
const DELETE: u8 = 20;
const LEFT: u8 = 21;
const HOME: u8 = 22;
const INSERT: u8 = 23;
const SLASH: u8 = 24;
const LETTER_T: u8 = 25;
const SHIFT_LOCK: u8 = 26;
const EMPTY: u8 = 27;
const KEYPAD_INSERT: u8 = 28;
const ESCAPE: u8 = 29;
const OUTSIDE: u8 = 40;
const ROWS: [[u32; 4]; 20] = [
    [0xff0d, 0, 0, 0],
    [0xff09, 0xfe20, 0, 0],
    [0x0020, 0, 0, 0],
    [0x0061, 0x0041, 0x07e1, 0x07c1],
    [0xff9c, 0xffb1, 0, 0],
    [0x0071, 0, 0, 0],
    [0xff7f, 0, 0, 0],
    [0xffe5, 0, 0, 0],
    [0xff7e, 0, 0, 0],
    [0xff08, 0, 0, 0],
    [0xffff, 0, 0, 0],
    [0xff51, 0, 0, 0],
    [0xff50, 0, 0, 0],
    [0xff63, 0, 0, 0],
    [0x002f, 0x003f, 0, 0],
    [0x0074, 0x0054, 0, 0],
    [0xffe6, 0, 0, 0],
    [0, 0, 0, 0],
    [0xff9e, 0xffb0, 0, 0],
    [0xff1b, 0, 0, 0],
];

fn fixture_keymap() -> X11CoreKeymap {
    let rows: Vec<&[u32]> = ROWS.iter().map(|row| row.as_slice()).collect();
    keymap(FIRST, 4, &rows)
}

fn fixture_modifiers(lock: [u8; 2]) -> X11CoreModifierMap {
    modifier_map([
        &[0, 0],
        &lock,
        &[0, 0],
        &[NUM_LOCK, 0],
        &[NUM_LOCK, 0],
        &[0, 0],
        &[0, 0],
        &[MODE_SWITCH, MODE_SWITCH],
    ])
}

/// Two locally registered focus identities for mapper focus arguments.
fn focus_ids() -> (InputRouter, Button, InputTargetId, InputTargetId) {
    let router = InputRouter::new();
    let button = Button::new("focus");
    let bounds = PixelRect::new(0, 0, 4, 4).unwrap();
    let first = router.register_button(&button, bounds).unwrap();
    let second = router.register_button(&button, bounds).unwrap();
    (router, button, first, second)
}

fn scope() -> (hex_toolkit::x11::X11Connection, X11Window) {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    (connection, target)
}

fn press(target: X11Window, keycode: u8, state: u16) -> X11Event {
    key(target, ROOT, true, keycode, state)
}

fn release(target: X11Window, keycode: u8, state: u16) -> X11Event {
    key(target, ROOT, false, keycode, state)
}

fn input(event: &X11Event) -> &hex_toolkit::x11::X11InputEvent {
    match &event.kind {
        X11EventKind::Input(input) => input,
        _ => unreachable!(),
    }
}

fn change(kind: X11MappingKind, first: u8, count: u8) -> X11MappingChange {
    X11MappingChange {
        kind,
        first_keycode: first,
        count,
    }
}

#[test]
fn keyboard_requests_validate_setup_ranges_and_encode_exact_wire_bytes() {
    assert_eq!(
        X11KeyboardRange::new(7, 255),
        Err(X11KeyboardError::InvalidRange)
    );
    assert_eq!(
        X11KeyboardRange::new(20, 19),
        Err(X11KeyboardError::InvalidRange)
    );
    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let all = X11KeyboardMappingRequest::all(range).unwrap();
    assert_eq!((all.first_keycode(), all.keycode_count()), (8, 248));
    assert_eq!(
        all.wire_bytes(),
        [X11_GET_KEYBOARD_MAPPING_OPCODE, 0, 2, 0, 8, 248, 0, 0]
    );
    let subset = X11KeyboardMappingRequest::new(range, 38, 4).unwrap();
    assert_eq!(subset.wire_bytes()[4..6], [38, 4]);
    assert_eq!(subset.range(), range);
    for (first, count) in [(7, 1), (38, 0), (250, 7), (8, 249), (8, u16::MAX)] {
        assert_eq!(
            X11KeyboardMappingRequest::new(range, first, count),
            Err(X11KeyboardError::InvalidRange),
            "{first} {count}"
        );
    }
    assert!(X11KeyboardMappingRequest::new(range, 255, 1).is_ok());
    let narrow = X11KeyboardRange::new(8, 8).unwrap();
    assert_eq!(
        X11KeyboardMappingRequest::all(narrow)
            .unwrap()
            .keycode_count(),
        1
    );
    let modifiers = X11ModifierMappingRequest::new(range);
    assert_eq!(
        modifiers.wire_bytes(),
        [X11_GET_MODIFIER_MAPPING_OPCODE, 0, 1, 0]
    );
    assert_eq!(modifiers.range(), range);
}

#[test]
fn keymap_snapshots_correlate_reply_shape_and_keep_raw_columns_and_nosymbol() {
    let map = fixture_keymap();
    assert_eq!(map.columns(), 4);
    assert_eq!(map.symbols().len(), ROWS.len() * 4);
    assert_eq!(map.row(LETTER_A).unwrap(), &ROWS[3]);
    assert_eq!(map.lookup_column(LETTER_A, 3).unwrap(), Some(0x07c1));
    assert_eq!(map.lookup_column(RETURN, 1).unwrap(), None);
    assert_eq!(map.lookup_unicode_column(LETTER_A, 2).unwrap(), Some('α'));
    assert_eq!(map.lookup_unicode_column(RETURN, 0).unwrap(), Some('\r'));
    assert_eq!(map.lookup_unicode_column(NUM_LOCK, 0).unwrap(), None);
    assert_eq!(
        map.lookup_column(LETTER_A, 4),
        Err(X11KeyboardError::MissingColumn)
    );
    assert_eq!(map.row(FIRST - 1), Err(X11KeyboardError::MissingKeycode));
    assert_eq!(map.row(OUTSIDE), Err(X11KeyboardError::MissingKeycode));
    let direct = keymap(FIRST, 2, &[&[0x0100_20ac, 0x0100_d800]]);
    assert_eq!(
        direct.lookup_unicode_column(FIRST, 0).unwrap(),
        Some('€'),
        "directly encoded scalar"
    );
    assert_eq!(
        direct.lookup_unicode_column(FIRST, 1).unwrap(),
        None,
        "surrogates are not scalars"
    );

    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let query = X11KeyboardMappingRequest::new(range, FIRST, 2).unwrap();
    let request = X11Request {
        sequence: 3,
        opcode: X11_GET_KEYBOARD_MAPPING_OPCODE,
    };
    let symbols: Vec<u8> = [1u32, 2, 3, 4]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    let parsed =
        X11CoreKeymap::from_reply(query, request, &core_reply(3, 2, symbols.clone())).unwrap();
    assert_eq!(parsed.symbols(), &[1, 2, 3, 4]);
    assert_eq!(parsed.query(), query);
    let empty = X11CoreKeymap::from_reply(query, request, &core_reply(3, 0, Vec::new())).unwrap();
    assert_eq!((empty.columns(), empty.symbols().len()), (0, 0));
    assert_eq!(empty.row(FIRST).unwrap(), &[] as &[u32]);
    assert_eq!(
        empty.lookup_column(FIRST, 0),
        Err(X11KeyboardError::MissingColumn)
    );
    let mismatched = [
        core_reply(4, 2, symbols.clone()),
        {
            let mut reply = core_reply(3, 2, symbols.clone());
            reply.header[0] = 0;
            reply
        },
        {
            let mut reply = core_reply(3, 2, symbols.clone());
            reply.header[2] = 9;
            reply
        },
    ];
    for reply in &mismatched {
        assert_eq!(
            X11CoreKeymap::from_reply(query, request, reply).unwrap_err(),
            X11KeyboardError::MismatchedReply
        );
    }
    let wrong_opcode = X11Request {
        sequence: 3,
        opcode: X11_GET_MODIFIER_MAPPING_OPCODE,
    };
    assert_eq!(
        X11CoreKeymap::from_reply(query, wrong_opcode, &core_reply(3, 2, symbols.clone()))
            .unwrap_err(),
        X11KeyboardError::MismatchedReply
    );
    let unsent = X11Request {
        sequence: 0,
        opcode: X11_GET_KEYBOARD_MAPPING_OPCODE,
    };
    assert!(X11CoreKeymap::from_reply(query, unsent, &core_reply(0, 2, symbols.clone())).is_err());
    assert_eq!(
        X11CoreKeymap::from_reply(query, request, &core_reply(3, 3, symbols.clone())).unwrap_err(),
        X11KeyboardError::InvalidReply
    );
    let mut short = core_reply(3, 2, symbols.clone());
    short.additional.truncate(12);
    assert_eq!(
        X11CoreKeymap::from_reply(query, request, &short).unwrap_err(),
        X11KeyboardError::InvalidReply
    );
}

#[test]
fn modifier_maps_keep_raw_slots_and_derive_caps_numlock_and_mode_switch_roles() {
    let keymap = fixture_keymap();
    let modifiers = fixture_modifiers([CAPS_LOCK, SHIFT_LOCK]);
    assert_eq!(modifiers.keycodes_per_modifier(), 2);
    assert_eq!(modifiers.keycodes().len(), 16);
    assert_eq!(modifiers.slot(X11CoreModifierSlot::Shift), &[0, 0]);
    assert_eq!(
        modifiers.slot(X11CoreModifierSlot::Mod5),
        &[MODE_SWITCH, MODE_SWITCH]
    );
    assert_eq!(X11CoreModifierSlot::Mod5.mask(), MOD5);
    let policy = modifiers
        .derive_text_policy(&keymap, CONTROL, X11KeyRepeatPolicy::RepeatPressActions)
        .unwrap();
    assert_eq!(policy.lock_role, X11CoreLockRole::CapsLock);
    assert_eq!(
        policy.num_lock_mask, MOD2,
        "Mod1 Num_Lock is ignored as in GTK3"
    );
    assert_eq!(policy.group_two_mask, MOD5);
    assert_eq!(
        (policy.ignored_modifiers, policy.repeat),
        (CONTROL, X11KeyRepeatPolicy::RepeatPressActions)
    );
    let shift_lock = fixture_modifiers([SHIFT_LOCK, 0])
        .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
        .unwrap();
    assert_eq!(shift_lock.lock_role, X11CoreLockRole::ShiftLock);
    let no_effect = fixture_modifiers([ESCAPE, 0])
        .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
        .unwrap();
    assert_eq!(no_effect.lock_role, X11CoreLockRole::NoEffect);

    let overlapping = modifier_map([
        &[0, 0],
        &[0, 0],
        &[0, 0],
        &[0, 0],
        &[0, 0],
        &[NUM_LOCK, MODE_SWITCH],
        &[0, 0],
        &[0, 0],
    ]);
    assert_eq!(
        overlapping
            .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
            .unwrap_err(),
        X11KeyboardError::InvalidModifierPolicy
    );
    let outside = modifier_map([&[OUTSIDE], &[0], &[0], &[0], &[0], &[0], &[0], &[0]]);
    assert_eq!(
        outside
            .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
            .unwrap_err(),
        X11KeyboardError::MissingKeycode
    );
    assert_eq!(
        fixture_modifiers([CAPS_LOCK, 0])
            .derive_text_policy(
                &keymap,
                X11CoreModifierSlot::Mod2.mask(),
                X11KeyRepeatPolicy::Suppress
            )
            .unwrap_err(),
        X11KeyboardError::InvalidModifierPolicy
    );

    let narrow = X11KeyboardRange::new(9, FAKE_MAX_KEYCODE).unwrap();
    let request = X11Request {
        sequence: 9,
        opcode: X11_GET_MODIFIER_MAPPING_OPCODE,
    };
    let foreign = X11CoreModifierMap::from_reply(
        X11ModifierMappingRequest::new(narrow),
        request,
        &core_reply(9, 1, vec![0; 8]),
    )
    .unwrap();
    assert_eq!(
        foreign
            .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
            .unwrap_err(),
        X11KeyboardError::IncompatibleSnapshots
    );
    let range = X11KeyboardRange::new(FAKE_MIN_KEYCODE, FAKE_MAX_KEYCODE).unwrap();
    let query = X11ModifierMappingRequest::new(range);
    let empty =
        X11CoreModifierMap::from_reply(query, request, &core_reply(9, 0, Vec::new())).unwrap();
    assert!(empty.keycodes().is_empty());
    assert!(empty.slot(X11CoreModifierSlot::Lock).is_empty());
    let mut low = vec![0; 8];
    low[1] = 5;
    assert_eq!(
        X11CoreModifierMap::from_reply(
            X11ModifierMappingRequest::new(narrow),
            request,
            &core_reply(9, 1, {
                let mut codes = vec![0; 8];
                codes[0] = 8;
                codes
            })
        )
        .unwrap_err(),
        X11KeyboardError::InvalidRange
    );
    assert_eq!(
        X11CoreModifierMap::from_reply(query, request, &core_reply(9, 1, low)).unwrap_err(),
        X11KeyboardError::InvalidRange
    );
    assert_eq!(
        X11CoreModifierMap::from_reply(query, request, &core_reply(9, 2, vec![0; 8])).unwrap_err(),
        X11KeyboardError::InvalidReply
    );
    assert_eq!(
        X11CoreModifierMap::from_reply(query, request, &core_reply(8, 1, vec![0; 8])).unwrap_err(),
        X11KeyboardError::MismatchedReply
    );
}

#[test]
fn action_mapper_presses_enter_and_tab_and_activates_space_on_a_matching_release() {
    let (_connection, target) = scope();
    let (_router, _button, focus, other) = focus_ids();
    let mut mapper =
        X11KeyboardMapper::new(target, ROOT, fixture_keymap(), X11CoreKeyPolicy::default())
            .unwrap();
    let genuine = X11KeyReleaseDisposition::Genuine;
    let map = |mapper: &mut X11KeyboardMapper, event: &X11Event, focus, release| {
        mapper
            .map_event(target, input(event), focus, release)
            .unwrap()
    };
    assert_eq!(
        map(&mut mapper, &press(target, RETURN, 0), Some(focus), genuine),
        X11KeyAction::Activate(ActivationKey::Enter)
    );
    assert_eq!(
        map(&mut mapper, &press(target, RETURN, 0), Some(focus), genuine),
        X11KeyAction::Ignore,
        "held Enter is suppressed by default"
    );
    assert_eq!(
        map(
            &mut mapper,
            &release(target, RETURN, 0),
            Some(focus),
            genuine
        ),
        X11KeyAction::Ignore
    );
    assert_eq!(
        map(&mut mapper, &press(target, RETURN, 0), None, genuine),
        X11KeyAction::Ignore
    );
    map(&mut mapper, &release(target, RETURN, 0), None, genuine);
    assert_eq!(
        map(&mut mapper, &press(target, TAB, 0), None, genuine),
        X11KeyAction::Traverse(FocusDirection::Forward)
    );
    map(&mut mapper, &release(target, TAB, 0), None, genuine);
    assert_eq!(
        map(&mut mapper, &press(target, TAB, SHIFT), None, genuine),
        X11KeyAction::Traverse(FocusDirection::Backward)
    );
    map(&mut mapper, &release(target, TAB, SHIFT), None, genuine);

    assert_eq!(
        map(&mut mapper, &press(target, SPACE, 0), Some(focus), genuine),
        X11KeyAction::Ignore
    );
    assert_eq!(
        map(
            &mut mapper,
            &release(target, SPACE, 0),
            Some(focus),
            X11KeyReleaseDisposition::AutoRepeat
        ),
        X11KeyAction::Ignore
    );
    assert_eq!(
        map(&mut mapper, &press(target, SPACE, 0), Some(focus), genuine),
        X11KeyAction::Ignore
    );
    assert_eq!(
        map(
            &mut mapper,
            &release(target, SPACE, 0),
            Some(focus),
            genuine
        ),
        X11KeyAction::Activate(ActivationKey::Space)
    );
    map(&mut mapper, &press(target, SPACE, 0), Some(focus), genuine);
    assert_eq!(
        map(
            &mut mapper,
            &release(target, SPACE, 0),
            Some(other),
            genuine
        ),
        X11KeyAction::Ignore,
        "focus changed between press and release"
    );
    map(&mut mapper, &press(target, SPACE, 0), Some(focus), genuine);
    mapper.reset_pressed();
    assert_eq!(
        map(
            &mut mapper,
            &release(target, SPACE, 0),
            Some(focus),
            genuine
        ),
        X11KeyAction::Ignore
    );

    for state in [LOCK, CONTROL, MOD1, UNKNOWN_STATE] {
        assert_eq!(
            map(
                &mut mapper,
                &press(target, RETURN, state),
                Some(focus),
                genuine
            ),
            X11KeyAction::Ignore,
            "{state:#x}"
        );
        map(
            &mut mapper,
            &release(target, RETURN, state),
            Some(focus),
            genuine,
        );
    }
    mapper
        .set_policy(X11CoreKeyPolicy {
            ignored_modifiers: CONTROL,
            lock_role: X11CoreLockRole::ShiftLock,
            repeat: X11KeyRepeatPolicy::RepeatPressActions,
            group_two_mask: 0,
        })
        .unwrap();
    assert_eq!(
        map(
            &mut mapper,
            &press(target, RETURN, CONTROL),
            Some(focus),
            genuine
        ),
        X11KeyAction::Activate(ActivationKey::Enter)
    );
    assert_eq!(
        map(
            &mut mapper,
            &press(target, RETURN, CONTROL),
            Some(focus),
            genuine
        ),
        X11KeyAction::Activate(ActivationKey::Enter),
        "explicit repeat policy repeats Enter"
    );
    map(
        &mut mapper,
        &release(target, RETURN, 0),
        Some(focus),
        genuine,
    );
    assert_eq!(
        map(&mut mapper, &press(target, TAB, LOCK), None, genuine),
        X11KeyAction::Traverse(FocusDirection::Backward)
    );

    let foreign = window(&mut connect(), X11EventMask::DEFAULT);
    assert_eq!(
        mapper.map_event(foreign, input(&press(foreign, RETURN, 0)), None, genuine),
        Err(X11KeyboardError::ForeignWindow)
    );
    let mut other_root = press(target, RETURN, 0);
    if let X11EventKind::Input(input) = &mut other_root.kind {
        input.root = ROOT + 1;
    }
    assert_eq!(
        mapper.map_event(target, input(&other_root), None, genuine),
        Err(X11KeyboardError::ForeignWindow)
    );
    let mut button = press(target, 1, 0);
    if let X11EventKind::Input(input) = &mut button.kind {
        input.kind = X11InputKind::ButtonPress;
    }
    assert_eq!(
        mapper.map_event(target, input(&button), None, genuine),
        Err(X11KeyboardError::NotKeyEvent)
    );
    assert_eq!(
        mapper.map_event(target, input(&press(target, OUTSIDE, 0)), None, genuine),
        Err(X11KeyboardError::MissingKeycode)
    );
    for invalid in [
        X11CoreKeyPolicy {
            group_two_mask: SHIFT,
            ..X11CoreKeyPolicy::default()
        },
        X11CoreKeyPolicy {
            ignored_modifiers: LOCK,
            ..X11CoreKeyPolicy::default()
        },
        X11CoreKeyPolicy {
            group_two_mask: MOD5,
            ignored_modifiers: MOD5,
            ..X11CoreKeyPolicy::default()
        },
    ] {
        assert_eq!(
            mapper.set_policy(invalid),
            Err(X11KeyboardError::InvalidModifierPolicy)
        );
    }
    assert!(matches!(
        X11KeyboardMapper::new(target, 0, fixture_keymap(), X11CoreKeyPolicy::default()),
        Err(X11KeyboardError::ForeignWindow)
    ));
    assert_eq!((mapper.window(), mapper.root()), (target, ROOT));
}

#[test]
fn mapping_notifications_invalidate_exactly_until_explicit_replacement() {
    let (_connection, target) = scope();
    let (_router, _button, focus, _) = focus_ids();
    let genuine = X11KeyReleaseDisposition::Genuine;
    let mut mapper =
        X11KeyboardMapper::new(target, ROOT, fixture_keymap(), X11CoreKeyPolicy::default())
            .unwrap();
    let enter = |mapper: &mut X11KeyboardMapper| {
        let action = mapper
            .map_event(
                target,
                input(&press(target, RETURN, 0)),
                Some(focus),
                genuine,
            )
            .unwrap();
        mapper
            .map_event(
                target,
                input(&release(target, RETURN, 0)),
                Some(focus),
                genuine,
            )
            .unwrap();
        action
    };
    let activated = X11KeyAction::Activate(ActivationKey::Enter);
    mapper
        .mapping_changed(target, &change(X11MappingKind::Keyboard, OUTSIDE, 2))
        .unwrap();
    assert!(mapper.validity().keymap_current);
    assert_eq!(enter(&mut mapper), activated);

    mapper
        .map_event(
            target,
            input(&press(target, SPACE, 0)),
            Some(focus),
            genuine,
        )
        .unwrap();
    mapper
        .mapping_changed(target, &change(X11MappingKind::Pointer, 0, 0))
        .unwrap();
    assert_eq!(
        mapper
            .map_event(
                target,
                input(&release(target, SPACE, 0)),
                Some(focus),
                genuine
            )
            .unwrap(),
        X11KeyAction::Activate(ActivationKey::Space),
        "pointer mapping changes keep keyboard state"
    );

    mapper
        .map_event(
            target,
            input(&press(target, SPACE, 0)),
            Some(focus),
            genuine,
        )
        .unwrap();
    mapper
        .mapping_changed(target, &change(X11MappingKind::Keyboard, SPACE, 1))
        .unwrap();
    assert!(!mapper.validity().keymap_current);
    assert!(mapper.validity().modifier_policy_current);
    assert_eq!(enter(&mut mapper), X11KeyAction::Ignore);
    mapper.replace_keymap(fixture_keymap());
    assert!(mapper.validity().keymap_current);
    assert_eq!(
        mapper
            .map_event(
                target,
                input(&release(target, SPACE, 0)),
                Some(focus),
                genuine
            )
            .unwrap(),
        X11KeyAction::Ignore,
        "invalidation retired the held Space"
    );
    assert_eq!(enter(&mut mapper), activated);

    mapper
        .mapping_changed(target, &change(X11MappingKind::Modifier, 0, 0))
        .unwrap();
    assert!(!mapper.validity().modifier_policy_current);
    assert_eq!(enter(&mut mapper), X11KeyAction::Ignore);
    mapper.set_policy(X11CoreKeyPolicy::default()).unwrap();
    assert_eq!(enter(&mut mapper), activated);

    mapper
        .mapping_changed(target, &change(X11MappingKind::Unknown(9), 1, 1))
        .unwrap();
    assert!(!mapper.validity().keymap_current && !mapper.validity().modifier_policy_current);
    mapper.replace_keymap(fixture_keymap());
    assert_eq!(enter(&mut mapper), X11KeyAction::Ignore);
    mapper.set_policy(X11CoreKeyPolicy::default()).unwrap();
    assert_eq!(enter(&mut mapper), activated);

    for malformed in [
        change(X11MappingKind::Keyboard, OUTSIDE, 0),
        change(X11MappingKind::Keyboard, 4, 2),
        change(X11MappingKind::Keyboard, 250, 10),
    ] {
        mapper.replace_keymap(fixture_keymap());
        mapper.mapping_changed(target, &malformed).unwrap();
        assert!(!mapper.validity().keymap_current, "{malformed:?}");
    }
    let foreign = window(&mut connect(), X11EventMask::DEFAULT);
    assert_eq!(
        mapper.mapping_changed(foreign, &change(X11MappingKind::Modifier, 0, 0)),
        Err(X11KeyboardError::ForeignWindow)
    );
}

#[test]
fn core_text_mapper_selects_levels_groups_locks_and_keypad_members() {
    let (_connection, target) = scope();
    let (_router, _button, focus, _) = focus_ids();
    let policy = X11CoreTextPolicy {
        group_two_mask: MOD5,
        num_lock_mask: MOD2,
        ignored_modifiers: 0,
        lock_role: X11CoreLockRole::CapsLock,
        repeat: X11KeyRepeatPolicy::Suppress,
    };
    let mut mapper = X11TextKeyboardMapper::new(target, ROOT, fixture_keymap(), policy).unwrap();
    let mut typed = |keycode: u8, state: u16| {
        let command = mapper
            .map_event(
                target,
                input(&press(target, keycode, state)),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        let released = mapper
            .map_event(
                target,
                input(&release(target, keycode, state)),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        assert_eq!(released, None, "releases never produce commands");
        command
    };
    let character = |value| Some(X11CoreTextCommand::Character(value));
    assert_eq!(typed(LETTER_A, 0), character('a'));
    assert_eq!(typed(LETTER_A, SHIFT), character('A'));
    assert_eq!(typed(LETTER_A, LOCK), character('A'));
    assert_eq!(typed(LETTER_A, SHIFT | LOCK), character('A'));
    assert_eq!(typed(LETTER_A, MOD5), character('α'));
    assert_eq!(typed(LETTER_A, MOD5 | SHIFT), character('Α'));
    assert_eq!(
        typed(LETTER_Q, SHIFT),
        character('Q'),
        "case pair of a single column"
    );
    assert_eq!(
        typed(LETTER_Q, MOD5),
        character('q'),
        "empty second group uses the first"
    );
    assert_eq!(
        typed(KEYPAD_END, 0),
        Some(X11CoreTextCommand::Move {
            movement: EntryCursorMovement::End,
            extend: false
        })
    );
    assert_eq!(typed(KEYPAD_END, MOD2), character('1'));
    assert_eq!(
        typed(KEYPAD_END, MOD2 | SHIFT),
        Some(X11CoreTextCommand::Move {
            movement: EntryCursorMovement::End,
            extend: true
        })
    );
    assert_eq!(typed(TAB, 0), None, "Tab is traversal, not text");
    assert_eq!(typed(TAB, SHIFT), None);
    assert_eq!(typed(EMPTY, 0), None);
    assert_eq!(typed(ESCAPE, 0), None);
    assert_eq!(typed(SPACE, 0), character(' '));
    assert_eq!(typed(LETTER_A, MOD1), None, "unresolved Mod1 is rejected");
    assert_eq!(typed(LETTER_A, UNKNOWN_STATE), None);

    mapper
        .set_policy(X11CoreTextPolicy {
            lock_role: X11CoreLockRole::ShiftLock,
            ignored_modifiers: MOD1,
            ..policy
        })
        .unwrap();
    let mut typed = |keycode: u8, state: u16| {
        let command = mapper
            .map_event(
                target,
                input(&press(target, keycode, state)),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        mapper
            .map_event(
                target,
                input(&release(target, keycode, state)),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        command
    };
    assert_eq!(
        typed(SLASH, LOCK),
        character('?'),
        "ShiftLock selects the shifted member"
    );
    assert_eq!(typed(LETTER_A, MOD1), character('a'));
    let unresolved = X11CoreTextPolicy {
        lock_role: X11CoreLockRole::Unresolved,
        ..policy
    };
    mapper.set_policy(unresolved).unwrap();
    assert_eq!(
        mapper
            .map_event(
                target,
                input(&press(target, LETTER_A, LOCK)),
                Some(focus),
                X11KeyReleaseDisposition::Genuine
            )
            .unwrap(),
        None
    );
    for invalid in [
        X11CoreTextPolicy {
            num_lock_mask: MOD5,
            ..policy
        },
        X11CoreTextPolicy {
            num_lock_mask: SHIFT,
            ..policy
        },
        X11CoreTextPolicy {
            ignored_modifiers: MOD2,
            ..policy
        },
    ] {
        assert_eq!(
            mapper.set_policy(invalid),
            Err(X11KeyboardError::InvalidModifierPolicy)
        );
        assert!(matches!(
            X11TextKeyboardMapper::new(target, ROOT, fixture_keymap(), invalid),
            Err(X11KeyboardError::InvalidModifierPolicy)
        ));
    }
}

#[test]
fn core_text_commands_cover_editing_shortcuts_insert_and_repeat_rules() {
    let (_connection, target) = scope();
    let (_router, _button, focus, other) = focus_ids();
    let policy = X11CoreTextPolicy {
        num_lock_mask: MOD2,
        ..X11CoreTextPolicy::default()
    };
    let mut mapper = X11TextKeyboardMapper::new(target, ROOT, fixture_keymap(), policy).unwrap();
    assert!(!mapper.selection_shortcuts());
    assert!(mapper.direction_shortcuts());
    let genuine = X11KeyReleaseDisposition::Genuine;
    let stroke = |mapper: &mut X11TextKeyboardMapper, keycode: u8, state: u16| {
        let command = mapper
            .map_event(
                target,
                input(&press(target, keycode, state)),
                Some(focus),
                genuine,
            )
            .unwrap();
        mapper
            .map_event(
                target,
                input(&release(target, keycode, state)),
                Some(focus),
                genuine,
            )
            .unwrap();
        command
    };
    let movement = |movement, extend| Some(X11CoreTextCommand::Move { movement, extend });
    assert_eq!(
        stroke(&mut mapper, BACKSPACE, 0),
        Some(X11CoreTextCommand::Backspace)
    );
    assert_eq!(
        stroke(&mut mapper, DELETE, 0),
        Some(X11CoreTextCommand::DeleteForward)
    );
    assert_eq!(
        stroke(&mut mapper, LEFT, SHIFT),
        movement(EntryCursorMovement::Backward, true)
    );
    assert_eq!(
        stroke(&mut mapper, HOME, 0),
        movement(EntryCursorMovement::Start, false)
    );
    assert_eq!(
        stroke(&mut mapper, INSERT, 0),
        Some(X11CoreTextCommand::ToggleOverwrite)
    );
    assert_eq!(
        stroke(&mut mapper, INSERT, MOD2),
        Some(X11CoreTextCommand::ToggleOverwrite)
    );
    assert_eq!(
        stroke(&mut mapper, INSERT, SHIFT),
        None,
        "Shift+Insert is paste, not overwrite"
    );
    assert_eq!(stroke(&mut mapper, INSERT, CONTROL), None);
    assert_eq!(
        stroke(&mut mapper, KEYPAD_INSERT, 0),
        Some(X11CoreTextCommand::ToggleOverwrite)
    );
    assert_eq!(
        stroke(&mut mapper, KEYPAD_INSERT, MOD2),
        Some(X11CoreTextCommand::Character('0'))
    );

    assert_eq!(stroke(&mut mapper, LETTER_A, CONTROL), None);
    mapper.set_selection_shortcuts(true);
    assert!(mapper.selection_shortcuts());
    assert_eq!(
        stroke(&mut mapper, LETTER_A, CONTROL),
        Some(X11CoreTextCommand::SelectAll)
    );
    assert_eq!(
        stroke(&mut mapper, LETTER_A, CONTROL | MOD2),
        Some(X11CoreTextCommand::SelectAll)
    );
    assert_eq!(
        stroke(&mut mapper, SLASH, CONTROL),
        Some(X11CoreTextCommand::SelectAll)
    );
    assert_eq!(stroke(&mut mapper, SLASH, CONTROL | SHIFT), None);
    assert_eq!(
        stroke(&mut mapper, LETTER_T, CONTROL | SHIFT),
        Some(X11CoreTextCommand::ToggleDirection)
    );
    mapper.set_direction_shortcuts(false);
    assert_eq!(stroke(&mut mapper, LETTER_T, CONTROL | SHIFT), None);
    mapper.set_selection_shortcuts(false);
    assert_eq!(stroke(&mut mapper, LETTER_A, CONTROL), None);

    assert_eq!(
        mapper
            .map_event(target, input(&press(target, LETTER_A, 0)), None, genuine)
            .unwrap(),
        None,
        "no focused target, no command"
    );
    mapper
        .map_event(target, input(&release(target, LETTER_A, 0)), None, genuine)
        .unwrap();
    let held = |mapper: &mut X11TextKeyboardMapper, focus| {
        mapper
            .map_event(
                target,
                input(&press(target, LETTER_A, 0)),
                Some(focus),
                genuine,
            )
            .unwrap()
    };
    assert_eq!(
        held(&mut mapper, focus),
        Some(X11CoreTextCommand::Character('a'))
    );
    assert_eq!(
        held(&mut mapper, focus),
        None,
        "repeats are suppressed by default"
    );
    mapper
        .map_event(
            target,
            input(&release(target, LETTER_A, 0)),
            Some(focus),
            X11KeyReleaseDisposition::AutoRepeat,
        )
        .unwrap();
    assert_eq!(
        held(&mut mapper, focus),
        None,
        "autorepeat release keeps the held key"
    );
    mapper
        .map_event(
            target,
            input(&release(target, LETTER_A, 0)),
            Some(focus),
            genuine,
        )
        .unwrap();
    mapper
        .set_policy(X11CoreTextPolicy {
            repeat: X11KeyRepeatPolicy::RepeatPressActions,
            ..policy
        })
        .unwrap();
    assert_eq!(
        held(&mut mapper, focus),
        Some(X11CoreTextCommand::Character('a'))
    );
    assert_eq!(
        held(&mut mapper, focus),
        Some(X11CoreTextCommand::Character('a'))
    );
    assert_eq!(
        held(&mut mapper, other),
        None,
        "a repeat needs the same focus"
    );
    mapper.set_selection_shortcuts(true);
    assert_eq!(
        held(&mut mapper, focus),
        Some(X11CoreTextCommand::Character('a'))
    );
    mapper.replace_keymap(fixture_keymap());
    assert_eq!(
        held(&mut mapper, focus),
        Some(X11CoreTextCommand::Character('a'))
    );
    assert_eq!(mapper.core().window(), target);
}

#[test]
fn keysym_tables_convert_names_unicode_and_case_pairs() {
    assert_eq!(keysym::keyval_name(0x61).as_deref(), Some("a"));
    assert_eq!(keysym::keyval_name(0xff0d).as_deref(), Some("Return"));
    assert_eq!(keysym::keyval_name(0).as_deref(), None);
    assert_eq!(keysym::keyval_name(0x0100_20ac).as_deref(), Some("U+20AC"));
    assert_eq!(
        keysym::keyval_name(0x00fe_fefe).as_deref(),
        Some("0xfefefe")
    );
    assert_eq!(keysym::keyval_from_name("Return"), 0xff0d);
    assert_eq!(
        keysym::keyval_from_name("XF86Back"),
        keysym::keyval_from_name("Back")
    );
    assert_eq!(
        keysym::keyval_from_name("no-such-key"),
        keysym::KEYVAL_VOID_SYMBOL
    );
    assert_eq!(keysym::unicode_to_keyval('a'), 0x61);
    assert_eq!(keysym::unicode_to_keyval('ä'), 0xe4);
    assert_eq!(keysym::unicode_to_keyval('€'), 0x20ac);
    assert_eq!(keysym::unicode_to_keyval('Ω'), 0x07d9);
    assert_eq!(keysym::unicode_to_keyval('ʬ'), 0x0100_02ac);
    assert_eq!(keysym::keyval_to_unicode(0x07d9), Some('Ω'));
    assert_eq!(keysym::keyval_to_unicode(0x0100_02ac), Some('ʬ'));
    assert_eq!(keysym::keyval_to_unicode(0xff0d), Some('\r'));
    assert_eq!(keysym::keyval_to_unicode(0xffe1), None);
    assert_eq!(keysym::keyval_to_unicode(0x0111_0000), None);
    assert_eq!(keysym::keyval_to_unicode(0x0100_d800), None);

    assert_eq!(keysym::lower_keyval(0x41), 0x61);
    assert_eq!(keysym::upper_keyval(0xe4), 0xc4);
    assert_eq!(keysym::upper_keyval(0xdf), 0xdf);
    assert_eq!(keysym::upper_keyval(0x07e1), 0x07c1);
    assert_eq!(keysym::upper_keyval(0x07b1), 0x07a1);
    assert_eq!(keysym::upper_keyval(0x07b5), 0x07a5);
    assert_eq!(
        keysym::upper_keyval(0x07b6),
        0x07b6,
        "iota accent dieresis excluded"
    );
    assert_eq!(
        keysym::upper_keyval(0x07ba),
        0x07ba,
        "upsilon accent dieresis excluded"
    );
    assert_eq!(
        keysym::lower_keyval(0x0100_0410),
        0x06c1,
        "Unicode results prefer the legacy Cyrillic keysym as GDK does"
    );
    assert_eq!(keysym::upper_keyval(0x0100_0101), 0x03c0);
    assert_eq!(keysym::upper_keyval(0xff0d), 0xff0d);
    let pair = keysym::keyval_case(0x61);
    assert_eq!((pair.lower, pair.upper), (0x61, 0x41));
    assert!(keysym::keyval_is_lower(0x61) && !keysym::keyval_is_upper(0x61));
    assert!(keysym::keyval_is_upper(0x41));
    assert!(!keysym::keyval_is_lower(0) && !keysym::keyval_is_upper(0));
    assert_eq!(
        keysym::lower_keyval(0x0111_0041),
        0x0111_0041,
        "invalid encodings unchanged"
    );
}
