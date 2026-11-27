//! Module: hex_toolkit.tests.verify_hex.h03b.keys_life
//! Purpose: Prove keyboard snapshot, mapper and keysym lifecycles: Xvfb snapshots outliving
//! their connection, mapper policy kept after refused updates and invalidation, stateless
//! keysym tables across threads and Label mnemonics following their text until destroy.
//! Created: 2026-11-25
//! Architecture: Real core keymap and modifier replies come from the Xvfb's own keymap (never
//! modified here); synthetic keymaps pin exact columns for mapper scenarios.

use crate::hex_h03b_support::{FakeServer, connect, key, keymap, window};
use hex_toolkit::Label;
use hex_toolkit::input::InputRouter;
use hex_toolkit::keysym;
use hex_toolkit::x11::{X11Event, X11EventKind, X11EventMask, X11MappingChange, X11MappingKind};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11InputAdapter, X11InputRoutingOutcome, X11SyntheticInputPolicy,
    X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreLockRole, X11CoreModifierSlot, X11CoreTextCommand, X11CoreTextPolicy,
    X11KeyReleaseDisposition, X11KeyRepeatPolicy, X11KeyboardError, X11KeyboardMappingRequest,
    X11KeyboardRange, X11ModifierMappingRequest, X11TextKeyboardMapper,
};
use hex_toolkit::{Button, PixelRect};

const ROOT: u32 = 0x0000_0888;
const XVFB_KEYCODE_A: u8 = 38;
const LOCK: u16 = 1 << 1;
const CONTROL: u16 = 1 << 2;
const MOD2: u16 = 1 << 4;
const MOD5: u16 = 1 << 7;
const FIRST: u8 = 10;
const LETTER_A: u8 = 10;
const INSERT: u8 = 11;
const SLASH: u8 = 12;
const ROWS: [[u32; 4]; 3] = [
    [0x0061, 0x0041, 0x07e1, 0x07c1],
    [0xff63, 0, 0, 0],
    [0x002f, 0x003f, 0, 0],
];

fn rows_keymap() -> hex_toolkit::x11_keyboard::X11CoreKeymap {
    let rows: Vec<&[u32]> = ROWS.iter().map(|row| row.as_slice()).collect();
    keymap(FIRST, 4, &rows)
}

fn metadata() -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: ROOT,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 100, 100).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    }
}

fn policy() -> X11CoreTextPolicy {
    X11CoreTextPolicy {
        group_two_mask: MOD5,
        num_lock_mask: MOD2,
        ignored_modifiers: 0,
        lock_role: X11CoreLockRole::CapsLock,
        repeat: X11KeyRepeatPolicy::Suppress,
    }
}

#[test]
fn xvfb_keyboard_snapshots_outlive_their_connection_and_feed_mappers() {
    let mut connection = connect();
    let range = X11KeyboardRange::from_setup(connection.setup()).unwrap();
    let all = X11KeyboardMappingRequest::all(range).unwrap();
    let wire = all.wire_bytes();
    let keymap = connection.keyboard_mapping().unwrap();
    let modifiers = connection.modifier_mapping().unwrap();
    let subset = connection
        .get_keyboard_mapping(X11KeyboardMappingRequest::new(range, XVFB_KEYCODE_A, 1).unwrap())
        .unwrap();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    drop(connection);

    assert_eq!(keymap.query().range(), range);
    assert_eq!(
        keymap.lookup_unicode_column(XVFB_KEYCODE_A, 0).unwrap(),
        Some('a')
    );
    assert_eq!(
        keymap.lookup_unicode_column(XVFB_KEYCODE_A, 1).unwrap(),
        Some('A')
    );
    assert_eq!(
        subset.row(XVFB_KEYCODE_A).unwrap(),
        &keymap.row(XVFB_KEYCODE_A).unwrap()[..subset.columns() as usize],
        "a subset reply agrees with the full snapshot"
    );
    assert!(matches!(
        subset.row(XVFB_KEYCODE_A + 1),
        Err(X11KeyboardError::MissingKeycode)
    ));
    let derived = modifiers
        .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
        .unwrap();
    assert_eq!(
        derived.lock_role,
        X11CoreLockRole::CapsLock,
        "Xvfb maps Caps_Lock on Lock"
    );
    assert_eq!(derived.num_lock_mask, MOD2, "Xvfb maps Num_Lock on Mod2");
    assert_eq!(
        modifiers
            .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
            .unwrap(),
        derived,
        "derivation is repeatable from the same snapshots"
    );
    assert!(
        modifiers
            .slot(X11CoreModifierSlot::Lock)
            .iter()
            .any(|code| *code != 0)
    );
    let mut mapper = X11TextKeyboardMapper::new(target, ROOT, keymap, derived).unwrap();
    let router = InputRouter::new();
    let button = Button::new("focus");
    let focus = router
        .register_button(&button, PixelRect::new(0, 0, 4, 4).unwrap())
        .unwrap();
    let mut typed = |state: u16| {
        let command = mapper
            .map_event(
                target,
                match &key(target, ROOT, true, XVFB_KEYCODE_A, state).kind {
                    X11EventKind::Input(input) => input,
                    _ => unreachable!(),
                },
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        mapper
            .map_event(
                target,
                match &key(target, ROOT, false, XVFB_KEYCODE_A, state).kind {
                    X11EventKind::Input(input) => input,
                    _ => unreachable!(),
                },
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        command
    };
    assert_eq!(typed(0), Some(X11CoreTextCommand::Character('a')));
    assert_eq!(typed(LOCK), Some(X11CoreTextCommand::Character('A')));
    assert_eq!(typed(LOCK | MOD2), Some(X11CoreTextCommand::Character('A')));

    let mut second = connect();
    assert_eq!(
        X11KeyboardMappingRequest::all(range).unwrap().wire_bytes(),
        wire
    );
    let again = second.get_keyboard_mapping(all).unwrap();
    assert_eq!(
        again.row(XVFB_KEYCODE_A).unwrap(),
        subset.row(XVFB_KEYCODE_A).unwrap()
    );
    assert!(
        second
            .get_modifier_mapping(X11ModifierMappingRequest::new(range))
            .unwrap()
            .keycodes()
            == modifiers.keycodes(),
        "a request value is reusable on another connection with the same setup"
    );
    let (mut fake, _server) = FakeServer::connect(&crate::hex_h03_support::setup_reply(
        &crate::hex_h03_support::FakeSetup {
            minimum_keycode: range.minimum() + 1,
            ..crate::hex_h03_support::FakeSetup::default()
        },
    ));
    let fake = fake.as_mut().unwrap();
    assert!(matches!(
        fake.get_keyboard_mapping(all),
        Err(hex_toolkit::x11::X11Error::Keyboard(
            X11KeyboardError::InvalidRange
        ))
    ));
    assert!(
        !fake.is_closed(),
        "a foreign-range request is refused before any write"
    );
}

#[test]
fn text_mapper_keeps_its_policy_after_refused_updates_and_invalidation() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    let router = InputRouter::new();
    let button = Button::new("focus");
    let focus = router
        .register_button(&button, PixelRect::new(0, 0, 4, 4).unwrap())
        .unwrap();
    let mut mapper = X11TextKeyboardMapper::new(target, ROOT, rows_keymap(), policy()).unwrap();
    let stroke = |mapper: &mut X11TextKeyboardMapper, keycode: u8, state: u16| {
        let input = |press| match key(target, ROOT, press, keycode, state).kind {
            X11EventKind::Input(input) => input,
            _ => unreachable!(),
        };
        let command = mapper
            .map_event(
                target,
                &input(true),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        mapper
            .map_event(
                target,
                &input(false),
                Some(focus),
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        command
    };
    let character = |value| Some(X11CoreTextCommand::Character(value));
    let adapter = X11InputAdapter::new();
    let registration = adapter.register_window(target, metadata()).unwrap();
    let invalidate = |mapper: &mut X11TextKeyboardMapper, kind, first_keycode, count| {
        let change = X11Event {
            sequence: Some(5),
            synthetic: false,
            kind: X11EventKind::MappingChanged(X11MappingChange {
                kind,
                first_keycode,
                count,
            }),
        };
        let outcome = adapter
            .route_with_text_keyboard(
                registration,
                target,
                &change,
                mapper,
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        assert!(matches!(
            outcome,
            X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::MappingChanged(_))
        ));
    };
    assert_eq!(stroke(&mut mapper, LETTER_A, LOCK), character('A'));
    assert_eq!(
        mapper.set_policy(X11CoreTextPolicy {
            num_lock_mask: MOD5,
            ..policy()
        }),
        Err(X11KeyboardError::InvalidModifierPolicy)
    );
    assert_eq!(
        stroke(&mut mapper, LETTER_A, LOCK),
        character('A'),
        "a refused policy changes nothing"
    );
    assert_eq!(stroke(&mut mapper, LETTER_A, MOD5), character('α'));
    assert_eq!(
        stroke(&mut mapper, INSERT, 0),
        Some(X11CoreTextCommand::ToggleOverwrite)
    );

    mapper.set_selection_shortcuts(true);
    assert_eq!(
        stroke(&mut mapper, LETTER_A, CONTROL),
        Some(X11CoreTextCommand::SelectAll)
    );
    assert_eq!(
        stroke(&mut mapper, SLASH, CONTROL | LOCK),
        Some(X11CoreTextCommand::SelectAll)
    );
    invalidate(&mut mapper, X11MappingKind::Modifier, 0, 0);
    assert_eq!(
        stroke(&mut mapper, LETTER_A, 0),
        None,
        "stale modifier roles produce nothing"
    );
    assert_eq!(stroke(&mut mapper, INSERT, 0), None);
    mapper
        .set_policy(X11CoreTextPolicy {
            lock_role: X11CoreLockRole::ShiftLock,
            ..policy()
        })
        .unwrap();
    assert_eq!(
        stroke(&mut mapper, SLASH, LOCK),
        character('?'),
        "ShiftLock after revalidation"
    );
    assert_eq!(
        stroke(&mut mapper, LETTER_A, CONTROL),
        Some(X11CoreTextCommand::SelectAll),
        "selection shortcuts persist across invalidation"
    );
    invalidate(&mut mapper, X11MappingKind::Keyboard, LETTER_A, 1);
    assert_eq!(stroke(&mut mapper, LETTER_A, 0), None);
    mapper.replace_keymap(rows_keymap());
    assert_eq!(stroke(&mut mapper, LETTER_A, 0), character('a'));
    assert_eq!(
        stroke(&mut mapper, LETTER_A, LOCK),
        character('A'),
        "ShiftLock shifts letters"
    );
    assert!(mapper.selection_shortcuts() && mapper.direction_shortcuts());
    let foreign = window(&mut connection, X11EventMask::DEFAULT);
    assert!(matches!(
        X11TextKeyboardMapper::new(foreign, ROOT, rows_keymap(), policy())
            .unwrap()
            .map_event(
                target,
                &match key(target, ROOT, true, LETTER_A, 0).kind {
                    X11EventKind::Input(input) => input,
                    _ => unreachable!(),
                },
                Some(focus),
                X11KeyReleaseDisposition::Genuine
            ),
        Err(X11KeyboardError::ForeignWindow)
    ));
}

#[test]
fn keysym_tables_are_stateless_across_threads() {
    fn table() -> Vec<(u32, u32, u32, Option<char>, Option<String>)> {
        let mut rows = Vec::new();
        for scalar in (0x20u32..0x250).chain(0x370..0x460).chain(0x2000..0x2100) {
            let Some(character) = char::from_u32(scalar) else {
                continue;
            };
            let keyval = keysym::unicode_to_keyval(character);
            rows.push((
                keyval,
                keysym::lower_keyval(keyval),
                keysym::upper_keyval(keyval),
                keysym::keyval_to_unicode(keyval),
                keysym::keyval_name(keyval),
            ));
        }
        rows
    }
    let reference = table();
    for (keyval, lower, upper, unicode, _) in &reference {
        assert!(unicode.is_some(), "keyval {keyval:#x} converts back");
        assert_eq!(
            keysym::lower_keyval(*lower),
            *lower,
            "{keyval:#x} lower is stable"
        );
        assert_eq!(
            keysym::upper_keyval(*upper),
            *upper,
            "{keyval:#x} upper is stable"
        );
        let case = keysym::keyval_case(*keyval);
        assert_eq!((case.lower, case.upper), (*lower, *upper));
    }
    let workers: Vec<_> = (0..4).map(|_| std::thread::spawn(table)).collect();
    for worker in workers {
        assert_eq!(
            worker.join().unwrap(),
            reference,
            "tables give identical results per thread"
        );
    }
    assert_eq!(table(), reference, "repeat use is identical");
}

#[test]
fn label_mnemonic_keyvals_follow_text_until_destroy() {
    let label = Label::new_with_mnemonic("_Hello").unwrap();
    assert_eq!(
        label.mnemonic_keyval(),
        0x68,
        "mnemonics use the lowercase keyval"
    );
    label.set_text_with_mnemonic("_\u{3a9}mega").unwrap();
    assert_eq!(
        label.mnemonic_keyval(),
        keysym::lower_keyval(keysym::unicode_to_keyval('\u{3a9}'))
    );
    assert_eq!(label.mnemonic_keyval(), 0x07f9, "legacy Greek_omega");
    label.set_text_with_mnemonic("_\u{e9}lan").unwrap();
    assert_eq!(label.mnemonic_keyval(), 0xe9);
    label.set_text_with_mnemonic("_\u{c9}lan").unwrap();
    assert_eq!(
        label.mnemonic_keyval(),
        0xe9,
        "uppercase Latin-1 lowers to the same keyval"
    );
    label.set_text_with_mnemonic("plain").unwrap();
    assert_eq!(label.mnemonic_keyval(), keysym::KEYVAL_VOID_SYMBOL);
    label.set_text_with_mnemonic("_x").unwrap();
    label.widget().destroy();
    assert!(
        label.set_text_with_mnemonic("_y").is_err(),
        "a destroyed label refuses text"
    );
    assert_eq!(
        label.mnemonic_keyval(),
        0x78,
        "terminal destroy keeps the last keyval"
    );
}
