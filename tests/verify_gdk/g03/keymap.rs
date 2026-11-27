//! Module: hex_toolkit.tests.verify_gdk.g03.keymap
//! Purpose: Prove GdkKeymap on fake X servers: keys-changed, state-changed and direction-changed
//! after setxkbmap, xmodmap and XTEST key presses, lock and modifier state, virtual modifiers,
//! lookups at the edges of the map and the keymap's life with its display.
//! Created: 2026-11-21
//! Architecture: Each test owns a FakeX and a FakeSession; client tools change the server's
//! keyboard and native events are pumped through the session's manager (bounded) so the keymap
//! refreshes. Expected values come from V/probes/g03/keymap_probe.c and keymap2_probe.c run
//! against GTK 3.24.52 on the same kind of server.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{SignalLog, pump_for, pump_until};
use hex_toolkit::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_LOCK, ACCEL_META, ACCEL_MOD2, ACCEL_MOD3,
    ACCEL_MOD4, ACCEL_MOD5, ACCEL_SHIFT, ACCEL_SUPER,
};
use hex_toolkit::gdk_desktop::GdkNativeDisplayManager;
use hex_toolkit::gdk_keymap::{
    GdkKeymap, GdkKeymapDirection, GdkKeymapDirectionClass, GdkKeymapError, GdkKeymapKey,
    GdkModifierIntent,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const KEYCODE_A: u32 = 38;
const KEYCODE_HEBREW_ALEPH: u32 = 28;
const KEYVAL_A: u32 = 0x61;
const KEYVAL_SHIFTED_A: u32 = 0x41;
const KEYVAL_HEBREW_SHIN: u32 = 0xcf9;
const KEYVAL_HEBREW_ALEPH: u32 = 0xce0;
const KEYVAL_HEBREW_QAMATS: u32 = 0x10005b0;
const NO_SYMBOL: u32 = 0;
/// Levels per group of the us,il map on keycode 38, as GTK lists them.
const BIDI_LEVELS: u8 = 4;
const SETTLE: Duration = Duration::from_millis(150);

fn keymap_of(session: &FakeSession) -> GdkKeymap {
    session
        .run(GdkKeymap::get_for_display(&session.display))
        .unwrap()
}

/// Counts emissions of one keymap signal.
#[derive(Clone, Default)]
struct Count(Rc<Cell<usize>>);

impl Count {
    fn bump(&self) {
        self.0.set(self.0.get() + 1);
    }

    fn get(&self) -> usize {
        self.0.get()
    }

    fn reset(&self) {
        self.0.set(0);
    }
}

fn key(keycode: u32, group: u8, level: u8) -> GdkKeymapKey {
    GdkKeymapKey {
        keycode,
        group,
        level,
    }
}

#[test]
fn keymaps_are_one_per_display_and_refuse_closed_displays() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    assert_eq!(keymap.get_display(), session.display.identity());
    let default = session
        .run(GdkKeymap::get_default(&session.manager))
        .unwrap();
    assert!(default.same_keymap(&keymap), "the default display's keymap");
    assert!(
        keymap_of(&session).same_keymap(&keymap),
        "cached per display"
    );
    // A second display on the same server has its own keymap; the default one follows the
    // manager's default display.
    let second = session.open_more(&fake.name());
    let other = session.run(GdkKeymap::get_for_display(&second)).unwrap();
    assert!(!other.same_keymap(&keymap));
    assert_eq!(other.get_display(), second.identity());
    assert_eq!(
        other.get_entries_for_keycode(KEYCODE_A),
        keymap.get_entries_for_keycode(KEYCODE_A)
    );
    session.manager.set_default_display(Some(&second)).unwrap();
    let followed = session
        .run(GdkKeymap::get_default(&session.manager))
        .unwrap();
    assert!(followed.same_keymap(&other));

    // Closing a display retires its keymap: lookups answer nothing, queries fail.
    second.close();
    assert!(matches!(
        session.run(GdkKeymap::get_for_display(&second)),
        Err(GdkKeymapError::Closed)
    ));
    assert!(other.get_entries_for_keycode(KEYCODE_A).is_empty());
    assert!(other.get_entries_for_keyval(KEYVAL_A).is_empty());
    assert_eq!(other.lookup_key(key(KEYCODE_A, 0, 0)), NO_SYMBOL);
    assert!(other.translate_keyboard_state(KEYCODE_A, 0, 0).is_none());
    assert!(matches!(
        other.have_bidi_layouts(),
        Err(GdkKeymapError::Closed)
    ));
    assert!(session.run(other.get_caps_lock_state()).is_err());
    assert!(session.run(other.get_num_lock_state()).is_err());
    assert!(session.run(other.get_scroll_lock_state()).is_err());
    assert!(session.run(other.get_modifier_state()).is_err());
    assert!(session.run(other.get_direction()).is_err());
    // The surviving display's keymap is untouched.
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 0, 0)), KEYVAL_A);
    session.display.close();
    assert!(matches!(
        session.run(GdkKeymap::get_default(&session.manager)),
        Err(GdkKeymapError::NoDefaultDisplay)
    ));
    // A manager that never opened a display has no default keymap.
    let empty = GdkNativeDisplayManager::new();
    assert!(matches!(
        session.run(GdkKeymap::get_default(&empty)),
        Err(GdkKeymapError::NoDefaultDisplay)
    ));
}

#[test]
fn lookups_answer_nothing_outside_the_map() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    assert_eq!(
        keymap.get_entries_for_keycode(KEYCODE_A),
        [
            (key(KEYCODE_A, 0, 0), KEYVAL_A),
            (key(KEYCODE_A, 0, 1), KEYVAL_SHIFTED_A)
        ]
    );
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 0, 0)), KEYVAL_A);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 0, 1)), KEYVAL_SHIFTED_A);
    // GTK reads past the key's levels and groups here (its probe printed stray symbols); the
    // bounded lookup answers NoSymbol, as for a missing group 4 and unknown keycodes.
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 0, 5)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 1, 0)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 4, 0)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, u8::MAX, 0)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(3, 0, 0)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(300, 0, 0)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(u32::MAX, 0, 0)), NO_SYMBOL);
    // As probed: no keys for keyval 0 or VoidSymbol, none on keycodes 0 and 8.
    assert!(keymap.get_entries_for_keyval(0).is_empty());
    assert!(keymap.get_entries_for_keyval(0xffffff).is_empty());
    assert!(keymap.get_entries_for_keycode(0).is_empty());
    assert!(keymap.get_entries_for_keycode(8).is_empty());
    assert!(keymap.get_entries_for_keycode(u32::MAX).is_empty());
    assert!(
        keymap
            .get_entries_for_keyval(KEYVAL_HEBREW_ALEPH)
            .is_empty(),
        "no Hebrew group yet"
    );
}

#[test]
fn virtual_modifiers_and_intent_masks_follow_the_modifier_map() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    // add_virtual_modifiers and map_virtual_modifiers as probed with Xvfb's default map:
    // Super on mod4, Meta_L on mod1 (not considered), Hyper on nothing.
    let added = |state: u32| {
        let mut state = state;
        keymap.add_virtual_modifiers(&mut state);
        state
    };
    let mapped = |state: u32| {
        let mut state = state;
        let unambiguous = keymap.map_virtual_modifiers(&mut state);
        (state, unambiguous)
    };
    assert_eq!(added(0), 0);
    assert_eq!(added(ACCEL_MOD4), ACCEL_MOD4 | ACCEL_SUPER);
    assert_eq!(added(ACCEL_SUPER), ACCEL_SUPER);
    assert_eq!(added(ACCEL_ALT), ACCEL_ALT, "mod1 is not a virtual source");
    assert_eq!(added(ACCEL_MOD2), ACCEL_MOD2);
    assert_eq!(added(ACCEL_MOD5), ACCEL_MOD5);
    assert_eq!(
        added(ACCEL_SHIFT | ACCEL_CONTROL),
        ACCEL_SHIFT | ACCEL_CONTROL
    );
    assert_eq!(mapped(0), (0, true));
    assert_eq!(mapped(ACCEL_MOD4), (ACCEL_MOD4, true));
    assert_eq!(mapped(ACCEL_SUPER), (ACCEL_SUPER | ACCEL_MOD4, true));
    assert_eq!(
        mapped(ACCEL_SUPER | ACCEL_MOD4),
        (ACCEL_SUPER | ACCEL_MOD4, false),
        "the real modifier was already set"
    );
    assert_eq!(mapped(ACCEL_HYPER), (ACCEL_HYPER, true));
    assert_eq!(mapped(ACCEL_META), (ACCEL_META, true));
    let all = ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;
    assert_eq!(added(all), all);
    assert_eq!(mapped(all), (all | ACCEL_MOD4, true));
    // GdkModifierIntent masks, in GDK's enum order, as probed.
    let intents = [
        (GdkModifierIntent::PrimaryAccelerator, ACCEL_CONTROL),
        (GdkModifierIntent::ContextMenu, 0),
        (GdkModifierIntent::ExtendSelection, ACCEL_SHIFT),
        (GdkModifierIntent::ModifySelection, ACCEL_CONTROL),
        (GdkModifierIntent::NoTextInput, ACCEL_ALT | ACCEL_CONTROL),
        (GdkModifierIntent::ShiftGroup, 0),
        (
            GdkModifierIntent::DefaultModMask,
            ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | all,
        ),
    ];
    for (intent, mask) in intents {
        assert_eq!(keymap.get_modifier_mask(intent), mask, "{intent:?}");
    }

    // Hyper joins mod4: mod4 adds both, and Super with Hyper now collide on one modifier.
    let keys = Count::default();
    let counter = keys.clone();
    keymap.connect_keys_changed(move |_| counter.bump());
    fake.tool_ok("xmodmap", &["-e", "add mod4 = Hyper_L"]);
    assert!(pump_until(&session, || keys.get() >= 1));
    pump_for(&session, SETTLE);
    assert_eq!(added(ACCEL_MOD4), ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER);
    assert_eq!(mapped(ACCEL_MOD4), (ACCEL_MOD4, true));
    assert_eq!(
        mapped(ACCEL_SUPER | ACCEL_HYPER),
        (ACCEL_SUPER | ACCEL_HYPER | ACCEL_MOD4, false)
    );
    assert_eq!(
        mapped(ACCEL_SUPER | ACCEL_MOD4),
        (ACCEL_SUPER | ACCEL_MOD4, false)
    );
    for (intent, mask) in intents {
        assert_eq!(
            keymap.get_modifier_mask(intent),
            mask,
            "{intent:?} unchanged"
        );
    }
    // A closed display keeps the last map for these pure mask queries.
    session.display.close();
    assert_eq!(
        keymap.get_modifier_mask(GdkModifierIntent::ExtendSelection),
        ACCEL_SHIFT
    );
    assert_eq!(added(ACCEL_MOD4), ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER);
    assert_eq!(mapped(ACCEL_SUPER), (ACCEL_SUPER | ACCEL_MOD4, true));
}

#[test]
fn a_new_layout_emits_keys_changed_and_handlers_see_the_new_map() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    assert!(!keymap.have_bidi_layouts().unwrap());
    let log = SignalLog::default();
    // The first handler reads the map during emission and disconnects itself; the second stays.
    let (first_log, seen) = (log.clone(), Rc::new(RefCell::new(Vec::new())));
    let (sink, own_id) = (seen.clone(), Rc::new(Cell::new(None)));
    let id_slot = own_id.clone();
    let first = keymap.connect_keys_changed(move |keymap| {
        first_log.push("first".to_owned());
        sink.borrow_mut()
            .push(keymap.get_entries_for_keyval(KEYVAL_HEBREW_ALEPH));
        if let Some(id) = id_slot.take() {
            assert!(keymap.disconnect(id), "a handler disconnects itself");
        }
    });
    own_id.set(Some(first));
    let second_log = log.clone();
    keymap.connect_keys_changed(move |keymap| {
        second_log.push(format!("second bidi={:?}", keymap.have_bidi_layouts().ok()));
    });
    let states = Count::default();
    let counter = states.clone();
    keymap.connect_state_changed(move |_| counter.bump());

    fake.tool_ok("setxkbmap", &["-layout", "us,il"]);
    assert!(pump_until(&session, || log.len() >= 2));
    pump_for(&session, SETTLE);
    let entries = log.take();
    assert_eq!(entries[0], "first", "handlers run in connection order");
    assert_eq!(entries[1], "second bidi=Some(true)");
    assert!(
        entries[2..]
            .iter()
            .all(|entry| entry == "second bidi=Some(true)"),
        "the disconnected handler is not called again: {entries:?}"
    );
    assert_eq!(
        *seen.borrow(),
        [vec![key(KEYCODE_HEBREW_ALEPH, 1, 0)]],
        "the handler already sees the new map"
    );
    assert_eq!(
        states.get(),
        0,
        "a layout change alone changes no lock state"
    );
    // The new map, as GTK lists it: four levels per group, two groups.
    let entries = keymap.get_entries_for_keycode(KEYCODE_A);
    assert_eq!(entries.len(), usize::from(BIDI_LEVELS) * 2);
    assert_eq!(entries[0], (key(KEYCODE_A, 0, 0), KEYVAL_A));
    assert_eq!(entries[4], (key(KEYCODE_A, 1, 0), KEYVAL_HEBREW_SHIN));
    assert_eq!(entries[6], (key(KEYCODE_A, 1, 2), KEYVAL_HEBREW_QAMATS));
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 1, 0)), KEYVAL_HEBREW_SHIN);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 1, 1)), KEYVAL_SHIFTED_A);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 0, BIDI_LEVELS)), NO_SYMBOL);
    assert_eq!(keymap.lookup_key(key(KEYCODE_A, 2, 0)), NO_SYMBOL);
    assert!(keymap.have_bidi_layouts().unwrap());

    // Back to one group: the bidi layout and the Hebrew keys are gone.
    fake.tool_ok("setxkbmap", &["-layout", "us"]);
    assert!(pump_until(&session, || log.len() >= 1));
    pump_for(&session, SETTLE);
    assert!(
        log.take()
            .iter()
            .all(|entry| entry == "second bidi=Some(false)")
    );
    assert!(!keymap.have_bidi_layouts().unwrap());
    assert!(
        keymap
            .get_entries_for_keyval(KEYVAL_HEBREW_ALEPH)
            .is_empty()
    );
    assert_eq!(keymap.get_entries_for_keycode(KEYCODE_A).len(), 2);
    // Without native changes an explicit refresh of the same map emits nothing.
    session.run(keymap.refresh()).unwrap();
    pump_for(&session, SETTLE);
    assert_eq!(log.len(), 0);
}

#[test]
fn caps_lock_toggles_emit_state_changed_once_each() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    assert!(!session.run(keymap.get_caps_lock_state()).unwrap());
    assert_eq!(session.run(keymap.get_modifier_state()).unwrap(), 0);
    let states = Count::default();
    let counter = states.clone();
    // The handler calls back into the keymap for synchronous lookups during the emission.
    let lookups = Rc::new(Cell::new(0));
    let looked = lookups.clone();
    keymap.connect_state_changed(move |keymap| {
        counter.bump();
        if keymap.lookup_key(key(KEYCODE_A, 0, 0)) == KEYVAL_A {
            looked.set(looked.get() + 1);
        }
    });
    fake.tool_ok("xdotool", &["key", "Caps_Lock"]);
    assert!(pump_until(&session, || states.get() >= 1));
    pump_for(&session, SETTLE);
    assert_eq!(
        states.get(),
        1,
        "press and release change the lock state once"
    );
    assert_eq!(lookups.get(), 1);
    assert!(session.run(keymap.get_caps_lock_state()).unwrap());
    assert_eq!(
        session.run(keymap.get_modifier_state()).unwrap(),
        ACCEL_LOCK
    );
    assert!(!session.run(keymap.get_num_lock_state()).unwrap());
    assert_eq!(states.get(), 1, "reading the state emits nothing");

    // A key that changes no state emits nothing.
    states.reset();
    fake.tool_ok("xdotool", &["key", "a"]);
    pump_for(&session, SETTLE * 2);
    assert_eq!(states.get(), 0);

    fake.tool_ok("xdotool", &["key", "Caps_Lock"]);
    assert!(pump_until(&session, || states.get() >= 1));
    pump_for(&session, SETTLE);
    assert_eq!(states.get(), 1);
    assert!(!session.run(keymap.get_caps_lock_state()).unwrap());
    assert_eq!(session.run(keymap.get_modifier_state()).unwrap(), 0);

    // A held Shift is modifier state too: down and up each emit once.
    states.reset();
    fake.tool_ok("xdotool", &["keydown", "Shift_L"]);
    assert!(pump_until(&session, || states.get() >= 1));
    assert_eq!(
        session.run(keymap.get_modifier_state()).unwrap(),
        ACCEL_SHIFT
    );
    assert!(
        !session.run(keymap.get_caps_lock_state()).unwrap(),
        "a held Shift is no caps lock"
    );
    fake.tool_ok("xdotool", &["keyup", "Shift_L"]);
    assert!(pump_until(&session, || states.get() >= 2));
    pump_for(&session, SETTLE);
    assert_eq!(states.get(), 2);
    assert_eq!(session.run(keymap.get_modifier_state()).unwrap(), 0);
}

#[test]
fn num_and_scroll_lock_follow_their_modifiers() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    let states = Count::default();
    let counter = states.clone();
    keymap.connect_state_changed(move |_| counter.bump());
    assert!(!session.run(keymap.get_num_lock_state()).unwrap());
    fake.tool_ok("xdotool", &["key", "Num_Lock"]);
    assert!(pump_until(&session, || states.get() >= 1));
    assert!(session.run(keymap.get_num_lock_state()).unwrap());
    assert_eq!(
        session.run(keymap.get_modifier_state()).unwrap(),
        ACCEL_MOD2,
        "Num_Lock locks mod2"
    );
    fake.tool_ok("xdotool", &["key", "Num_Lock"]);
    assert!(pump_until(&session, || states.get() >= 2));
    assert!(!session.run(keymap.get_num_lock_state()).unwrap());

    // Scroll_Lock bound to no modifier locks nothing.
    states.reset();
    fake.tool_ok("xdotool", &["key", "Scroll_Lock"]);
    pump_for(&session, SETTLE * 2);
    assert_eq!(states.get(), 0);
    assert!(!session.run(keymap.get_scroll_lock_state()).unwrap());
    assert_eq!(session.run(keymap.get_modifier_state()).unwrap(), 0);
    // Once it is on mod3 it locks it.
    let keys = Count::default();
    let key_counter = keys.clone();
    keymap.connect_keys_changed(move |_| key_counter.bump());
    fake.tool_ok("xmodmap", &["-e", "add mod3 = Scroll_Lock"]);
    assert!(pump_until(&session, || keys.get() >= 1));
    fake.tool_ok("xdotool", &["key", "Scroll_Lock"]);
    assert!(pump_until(&session, || states.get() >= 1));
    assert!(session.run(keymap.get_scroll_lock_state()).unwrap());
    assert_eq!(
        session.run(keymap.get_modifier_state()).unwrap(),
        ACCEL_MOD3
    );
    fake.tool_ok("xdotool", &["key", "Scroll_Lock"]);
    assert!(pump_until(&session, || states.get() >= 2));
    assert!(!session.run(keymap.get_scroll_lock_state()).unwrap());
}

/// Records the class handler's place among the direction-changed handlers.
struct ClassRecorder(SignalLog);

impl GdkKeymapDirectionClass for ClassRecorder {
    fn direction_changed(&self, _keymap: &GdkKeymap) {
        self.0.push("class".to_owned());
    }
}

#[test]
fn direction_changes_on_the_next_state_event_after_a_layout_change() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    assert_eq!(
        session.run(keymap.get_direction()).unwrap(),
        GdkKeymapDirection::LeftToRight
    );
    let log = SignalLog::default();
    let (ordinary, after) = (log.clone(), log.clone());
    let ordinary_id =
        keymap.connect_direction_changed(false, move |_| ordinary.push("ordinary".to_owned()));
    keymap.connect_direction_changed(true, move |_| after.push("after".to_owned()));
    keymap.set_direction_class(Some(Rc::new(ClassRecorder(log.clone()))));
    let state_log = log.clone();
    keymap.connect_state_changed(move |_| state_log.push("state".to_owned()));

    // A Hebrew first group: the cached direction stays until the next XKB state event.
    fake.tool_ok("setxkbmap", &["-layout", "il,us"]);
    pump_for(&session, SETTLE * 2);
    assert!(
        log.take().is_empty(),
        "no direction or state signal for keys"
    );
    assert_eq!(
        session.run(keymap.get_direction()).unwrap(),
        GdkKeymapDirection::LeftToRight
    );
    fake.tool_ok("xdotool", &["keydown", "Shift_L", "keyup", "Shift_L"]);
    assert!(pump_until(&session, || log.len() >= 5));
    pump_for(&session, SETTLE);
    assert_eq!(
        log.take(),
        ["ordinary", "class", "after", "state", "state"],
        "direction-changed runs before state-changed; class handler between the stages"
    );
    assert_eq!(
        session.run(keymap.get_direction()).unwrap(),
        GdkKeymapDirection::RightToLeft
    );
    assert!(keymap.have_bidi_layouts().unwrap());

    // Stopping the emission in an ordinary handler skips the class and after stages.
    let stopper = keymap.connect_direction_changed(false, |keymap| {
        assert!(keymap.stop_direction_changed());
    });
    fake.tool_ok("setxkbmap", &["-layout", "us,il"]);
    pump_for(&session, SETTLE * 2);
    log.take();
    fake.tool_ok("xdotool", &["keydown", "Shift_L", "keyup", "Shift_L"]);
    assert!(pump_until(&session, || log.len() >= 3));
    pump_for(&session, SETTLE);
    assert_eq!(log.take(), ["ordinary", "state", "state"]);
    assert_eq!(
        session.run(keymap.get_direction()).unwrap(),
        GdkKeymapDirection::LeftToRight
    );
    assert!(!keymap.stop_direction_changed(), "no emission is running");
    // A state event without a direction change emits no direction-changed.
    assert!(keymap.disconnect(stopper));
    fake.tool_ok("xdotool", &["keydown", "Shift_L", "keyup", "Shift_L"]);
    assert!(pump_until(&session, || log.len() >= 2));
    pump_for(&session, SETTLE);
    assert_eq!(log.take(), ["state", "state"]);
    // A blocked handler is skipped while the class and after stages still run.
    assert!(keymap.block_direction_handler(ordinary_id, true));
    fake.tool_ok("setxkbmap", &["-layout", "il,us"]);
    pump_for(&session, SETTLE * 2);
    log.take();
    fake.tool_ok("xdotool", &["keydown", "Shift_L", "keyup", "Shift_L"]);
    assert!(pump_until(&session, || log.len() >= 4));
    pump_for(&session, SETTLE);
    assert_eq!(log.take(), ["class", "after", "state", "state"]);
    assert!(keymap.block_direction_handler(ordinary_id, false));
    // Handlers are gone with the display: nothing is emitted after close.
    keymap.set_direction_class(None);
    session.display.close();
    fake.tool_ok("setxkbmap", &["-layout", "il"]);
    pump_for(&session, SETTLE);
    assert!(log.take().is_empty());
}

#[test]
fn keymap_handlers_run_in_order_skip_removed_peers_and_stop_with_the_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let keymap = keymap_of(&session);
    let log = SignalLog::default();
    // keys-changed: the first handler removes the second before it runs and connects a late
    // handler, which joins only from the next emission on (GObject emission rules).
    let peer = Rc::new(Cell::new(None));
    let (first_log, peer_slot, late_log) = (log.clone(), peer.clone(), log.clone());
    let connected_late = Rc::new(Cell::new(false));
    let late_flag = connected_late.clone();
    keymap.connect_keys_changed(move |keymap| {
        first_log.push("keys first".to_owned());
        if let Some(id) = peer_slot.take() {
            assert!(keymap.disconnect(id));
        }
        if !late_flag.replace(true) {
            let late = late_log.clone();
            keymap.connect_keys_changed(move |_| late.push("keys late".to_owned()));
        }
    });
    let second_log = log.clone();
    peer.set(Some(keymap.connect_keys_changed(move |_| {
        second_log.push("keys second".to_owned());
    })));
    let third_log = log.clone();
    keymap.connect_keys_changed(move |_| third_log.push("keys third".to_owned()));
    fake.tool_ok("setxkbmap", &["-layout", "us,il"]);
    assert!(pump_until(&session, || log.len() >= 2));
    pump_for(&session, SETTLE);
    let entries = log.take();
    assert_eq!(entries[..2], ["keys first", "keys third"], "{entries:?}");
    assert!(
        !entries.contains(&"keys second".to_owned()),
        "a removed handler never runs"
    );
    if entries.len() > 2 {
        assert_eq!(entries[2..5], ["keys first", "keys third", "keys late"]);
    }
    // state-changed: connection order; a handler that disconnects itself runs once.
    let own = Rc::new(Cell::new(None));
    let (state_log, own_slot) = (log.clone(), own.clone());
    own.set(Some(keymap.connect_state_changed(move |keymap| {
        state_log.push("state once".to_owned());
        if let Some(id) = own_slot.take() {
            assert!(keymap.disconnect(id));
        }
    })));
    let (state_log, kept_count) = (log.clone(), Count::default());
    let kept_counter = kept_count.clone();
    let kept = keymap.connect_state_changed(move |_| {
        kept_counter.bump();
        state_log.push("state kept".to_owned());
    });
    fake.tool_ok("xdotool", &["key", "Caps_Lock"]);
    assert!(pump_until(&session, || kept_count.get() >= 1));
    pump_for(&session, SETTLE);
    let entries: Vec<String> = log
        .take()
        .into_iter()
        .filter(|entry| entry.starts_with("state"))
        .collect();
    assert_eq!(entries, ["state once", "state kept"]);
    fake.tool_ok("xdotool", &["key", "Caps_Lock"]);
    assert!(pump_until(&session, || kept_count.get() >= 2));
    pump_for(&session, SETTLE);
    let entries: Vec<String> = log
        .take()
        .into_iter()
        .filter(|entry| entry.starts_with("state"))
        .collect();
    assert_eq!(entries, ["state kept"]);
    // Once the display is closed no keymap signal is emitted; handlers can still be removed.
    session.display.close();
    fake.tool_ok("setxkbmap", &["-layout", "us"]);
    fake.tool_ok("xdotool", &["key", "Caps_Lock"]);
    pump_for(&session, SETTLE * 2);
    assert!(log.take().is_empty());
    assert!(keymap.disconnect(kept));
    assert!(!keymap.disconnect(kept), "a handler is removed once");
    assert!(session.run(keymap.refresh()).is_err());
    assert!(session.run(keymap.refresh_state()).is_err());
}
