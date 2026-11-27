//! Module: hex_toolkit.tests.verify_deep.d05.accel
//! Purpose: Verify GTK 3.24 accelerators: AccelGroup activation through a Window from real
//! keys (accel-activate handlers, closures, the handled accumulator), widget accelerators
//! that click a Button only while it can activate, can-activate-accel overrides,
//! accel-closures-changed on add and remove, group locking, closures that disconnect
//! themselves, and AccelMap change_entry signals, locks, conflicts and replacement.
//! Created: 2026-11-17
//! Architecture: Key scenarios open the d01 Scene on Xvfb, attach a group to its Window and
//! press XTEST chords; map and group scenarios are pure. Emissions go into a NameLog.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene};
use crate::deep_d05_harness::take;
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::accelerator::{
    ACCEL_CONTROL, AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey,
    AcceleratorMap, AcceleratorPolicy, AcceleratorTarget,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const KEY_K: u32 = 0x6b;
const KEY_S: u32 = 0x73;
const KEY_Q: u32 = 0x71;
const SAVE_PATH: &str = "<Deep>/File/Save";
const QUIT_PATH: &str = "<Deep>/File/Quit";

fn ctrl(keyval: u32) -> AcceleratorKey {
    AcceleratorKey {
        keyval,
        modifiers: ACCEL_CONTROL,
    }
}

fn no_key() -> AcceleratorKey {
    AcceleratorKey {
        keyval: 0,
        modifiers: 0,
    }
}

/// A focused Scene whose column holds the buttons, with a fresh group on its Window.
fn accel_scene(buttons: &[&Button]) -> (Scene, AcceleratorGroup) {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    for button in buttons {
        column.add(OwnedWidget::new((*button).clone())).unwrap();
    }
    let scene = Scene::open(&OwnedWidget::new(column));
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    scene.window.add_accel_group(&group).unwrap();
    scene.focus_native();
    (scene, group)
}

fn count_clicks(button: &Button, log: &NameLog, label: &str) {
    let (sink, name) = (log.clone(), label.to_owned());
    button
        .connect_clicked(move |_| sink.push(&format!("{name}:clicked")))
        .unwrap();
}

#[test]
fn a_real_ctrl_chord_runs_accel_activate_handlers_until_one_handles_it() {
    on_scenario_stack(|| {
        let button = Button::new("idle");
        let (scene, group) = accel_scene(&[&button]);
        let log = NameLog::default();
        let sink = log.clone();
        group.connect_activation(None, move |event| {
            sink.push(&format!("any:{:#x}", event.key.keyval));
            false
        });
        let sink = log.clone();
        let closure = AcceleratorClosure::new(move |_| {
            sink.push("closure");
            true
        });
        group
            .connect(ctrl(KEY_S), AcceleratorFlags::VISIBLE, &closure)
            .unwrap();
        let sink = log.clone();
        group.connect_activation(Some(ctrl(KEY_S)), move |_| {
            sink.push("late");
            true
        });
        scene.key("ctrl+s");
        assert!(scene.settle_until(|| log.len() >= 2));
        scene.settle_for(QUIET_PERIOD);
        // _gtk_boolean_handled_accumulator: the closure's TRUE ends the emission.
        assert_eq!(
            take(&log),
            [format!("any:{KEY_S:#x}"), "closure".to_owned()]
        );
        // gtk_window_activate_key looks the chord up in the window's key hash first, so an
        // unbound chord never emits accel-activate, not even to detail-less handlers.
        scene.key("ctrl+q");
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());
    });
}

#[test]
fn a_widget_accelerator_clicks_only_while_the_button_can_activate() {
    on_scenario_stack(|| {
        let target = Button::new("target");
        let other = Button::new("other");
        let (scene, group) = accel_scene(&[&target, &other]);
        let log = NameLog::default();
        count_clicks(&target, &log, "target");
        let sink = log.clone();
        target
            .widget()
            .connect_accel_closures_changed(move |_| sink.push("accel-closures-changed"))
            .unwrap();
        target
            .widget()
            .add_accelerator("clicked", &group, ctrl(KEY_K), AcceleratorFlags::VISIBLE)
            .unwrap();
        assert_eq!(take(&log), ["accel-closures-changed"]);
        let closures = target.widget().list_accel_closures();
        assert_eq!(closures.len(), 1);
        let entry = group.query(ctrl(KEY_K));
        assert_eq!(entry.len(), 1);
        assert!(
            entry[0].flags.bits() & AcceleratorFlags::LOCKED.bits() != 0,
            "widget accelerators are installed locked"
        );
        scene.key("ctrl+k");
        assert!(scene.settle_until(|| log.count("target:clicked") == 1));

        // gtk_widget_real_can_activate_accel: insensitive or hidden widgets refuse.
        target.widget().set_sensitive(false).unwrap();
        scene.key("ctrl+k");
        scene.settle_for(QUIET_PERIOD);
        target.widget().set_sensitive(true).unwrap();
        target.widget().hide().unwrap();
        scene.key("ctrl+k");
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.count("target:clicked"), 1);
        target.widget().show().unwrap();
        scene.settle_for(QUIET_PERIOD);
        scene.key("ctrl+k");
        assert!(scene.settle_until(|| log.count("target:clicked") == 2));
        log.clear();

        assert!(
            target
                .widget()
                .remove_accelerator(&group, ctrl(KEY_K))
                .unwrap()
        );
        assert_eq!(take(&log), ["accel-closures-changed"]);
        assert!(target.widget().list_accel_closures().is_empty());
        assert!(group.query(ctrl(KEY_K)).is_empty());
        assert!(
            !target
                .widget()
                .remove_accelerator(&group, ctrl(KEY_K))
                .unwrap(),
            "removing an absent accelerator reports FALSE"
        );
        scene.key("ctrl+k");
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());
    });
}

#[test]
fn a_can_activate_accel_handler_returning_true_overrides_insensitivity() {
    on_scenario_stack(|| {
        let target = Button::new("target");
        let (scene, group) = accel_scene(&[&target]);
        let log = NameLog::default();
        count_clicks(&target, &log, "target");
        target
            .widget()
            .add_accelerator("clicked", &group, ctrl(KEY_K), AcceleratorFlags::VISIBLE)
            .unwrap();
        let sink = log.clone();
        target
            .widget()
            .connect_can_activate_accel(move |request| {
                sink.push(&format!("can-activate-accel:{}", request.signal));
                true
            })
            .unwrap();
        target.widget().set_sensitive(false).unwrap();
        assert!(target.widget().can_activate_accel("clicked").unwrap());
        assert_eq!(take(&log), ["can-activate-accel:clicked"]);
        scene.key("ctrl+k");
        assert!(scene.settle_until(|| log.count("target:clicked") == 1));
        assert_eq!(
            take(&log),
            ["can-activate-accel:clicked", "target:clicked"],
            "the handled accumulator keeps the handler's TRUE"
        );
    });
}

#[test]
fn a_closure_that_disconnects_itself_runs_once() {
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    let target = AcceleratorTarget::new(());
    let log = NameLog::default();
    let holder: Rc<Cell<Option<AcceleratorClosure>>> = Rc::new(Cell::new(None));
    let (sink, weak_group, slot) = (log.clone(), group.downgrade(), holder.clone());
    let closure = AcceleratorClosure::new(move |_| {
        sink.push("closure");
        let closure = slot.take().expect("installed closure");
        assert!(weak_group.upgrade().unwrap().disconnect(Some(&closure)));
        true
    });
    holder.set(Some(closure.clone()));
    let sink = log.clone();
    group.connect_changed(move |change| {
        sink.push(&format!("accel-changed:{}", change.added));
    });
    group
        .connect(ctrl(KEY_S), AcceleratorFlags::VISIBLE, &closure)
        .unwrap();
    assert!(group.activate(&target, ctrl(KEY_S)));
    assert_eq!(
        take(&log),
        ["accel-changed:true", "closure", "accel-changed:false"]
    );
    assert!(
        !group.activate(&target, ctrl(KEY_S)),
        "nothing is left to handle"
    );
    assert!(closure.group().is_none());
    assert!(log.names().is_empty());
}

#[test]
fn group_connect_rejects_bad_input_and_lock_notifies_at_the_edges() {
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    let closure = AcceleratorClosure::new(|_| true);
    assert!(
        group
            .connect(no_key(), AcceleratorFlags::VISIBLE, &closure)
            .is_err(),
        "keyval 0 is refused"
    );
    group
        .connect(ctrl(KEY_S), AcceleratorFlags::VISIBLE, &closure)
        .unwrap();
    let other = AcceleratorGroup::new(&AcceleratorPolicy::default());
    assert!(
        other
            .connect(ctrl(KEY_Q), AcceleratorFlags::VISIBLE, &closure)
            .is_err(),
        "a closure belongs to one group"
    );
    assert!(
        closure
            .group()
            .is_some_and(|owner| owner.same_group(&group))
    );
    let log = NameLog::default();
    let sink = log.clone();
    group.connect_lock_changed(move |locked| sink.push(&format!("is-locked:{locked}")));
    assert!(!group.get_is_locked());
    group.lock();
    group.lock();
    assert!(group.get_is_locked());
    group.unlock().unwrap();
    assert!(group.get_is_locked(), "locks nest");
    group.unlock().unwrap();
    assert!(!group.get_is_locked());
    assert!(
        group.unlock().is_err(),
        "unlocking an unlocked group is refused"
    );
    assert_eq!(take(&log), ["is-locked:true", "is-locked:false"]);
    assert!(group.disconnect_key(ctrl(KEY_S)));
    assert!(!group.disconnect_key(ctrl(KEY_S)));
}

#[test]
fn change_entry_creates_missing_paths_with_two_changes_and_skips_equal_keys() {
    let map = AcceleratorMap::new(AcceleratorPolicy::default());
    let log = NameLog::default();
    let sink = log.clone();
    map.connect_changed(move |entry| {
        sink.push(&format!("changed:{}:{:#x}", entry.path, entry.key.keyval));
    });
    assert!(map.change_entry(SAVE_PATH, ctrl(KEY_S), false).unwrap());
    // gtk_accel_map_change_entry on a missing path: add_entry with no key, then the change.
    assert_eq!(
        take(&log),
        [
            format!("changed:{SAVE_PATH}:0x0"),
            format!("changed:{SAVE_PATH}:{KEY_S:#x}")
        ]
    );
    assert!(
        !map.change_entry(SAVE_PATH, ctrl(KEY_S), false).unwrap(),
        "an unchanged key reports FALSE without a signal"
    );
    assert!(log.names().is_empty());
    let entry = map.lookup_entry(SAVE_PATH).unwrap().unwrap();
    assert!(entry.changed && entry.default_key == no_key());
    map.lock_path(SAVE_PATH).unwrap();
    assert!(!map.change_entry(SAVE_PATH, ctrl(KEY_Q), true).unwrap());
    map.unlock_path(SAVE_PATH).unwrap();
    assert!(map.change_entry(SAVE_PATH, ctrl(KEY_Q), true).unwrap());
    assert_eq!(take(&log), [format!("changed:{SAVE_PATH}:{KEY_Q:#x}")]);
    assert!(map.change_entry("no-brackets", ctrl(KEY_Q), true).is_err());
}

#[test]
fn change_entry_conflicts_replace_the_other_path_first_unless_locked() {
    on_scenario_stack(|| {
        let save = Button::new("save");
        let quit = Button::new("quit");
        let (scene, group) = accel_scene(&[&save, &quit]);
        let map = AcceleratorMap::new(AcceleratorPolicy::default());
        map.add_entry(SAVE_PATH, ctrl(KEY_S)).unwrap();
        map.add_entry(QUIT_PATH, ctrl(KEY_Q)).unwrap();
        save.widget()
            .set_accel_path(&map, Some(SAVE_PATH), Some(&group))
            .unwrap();
        quit.widget()
            .set_accel_path(&map, Some(QUIT_PATH), Some(&group))
            .unwrap();
        assert_eq!(group.query(ctrl(KEY_S)).len(), 1);
        let log = NameLog::default();
        let sink = log.clone();
        map.connect_changed(move |entry| {
            sink.push(&format!("changed:{}:{:#x}", entry.path, entry.key.keyval));
        });
        assert!(
            !map.change_entry(QUIT_PATH, ctrl(KEY_S), false).unwrap(),
            "the key is taken and replace is FALSE"
        );
        assert!(log.names().is_empty());
        group.lock();
        assert!(
            !map.change_entry(QUIT_PATH, ctrl(KEY_S), true).unwrap(),
            "a locked group keeps its accelerators"
        );
        group.unlock().unwrap();
        assert!(map.change_entry(QUIT_PATH, ctrl(KEY_S), true).unwrap());
        // The displaced path is cleared before the new one is installed.
        assert_eq!(
            take(&log),
            [
                format!("changed:{SAVE_PATH}:0x0"),
                format!("changed:{QUIT_PATH}:{KEY_S:#x}")
            ]
        );
        assert_eq!(group.query(ctrl(KEY_S)).len(), 1);
        assert!(group.query(ctrl(KEY_Q)).is_empty());
        let clicks = NameLog::default();
        count_clicks(&save, &clicks, "save");
        count_clicks(&quit, &clicks, "quit");
        scene.key("ctrl+s");
        assert!(scene.settle_until(|| !clicks.names().is_empty()));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(clicks.names(), ["quit:clicked"]);
    });
}

#[test]
fn mnemonic_labels_list_once_in_insertion_order_and_drop_with_the_label() {
    let target = EventBox::new();
    let first = Label::new("_First");
    let second = Label::new("_Second");
    assert!(target.widget().add_mnemonic_label(&first).unwrap());
    assert!(target.widget().add_mnemonic_label(&second).unwrap());
    let texts: Vec<_> = target
        .widget()
        .list_mnemonic_labels()
        .iter()
        .map(Label::text)
        .collect();
    assert_eq!(texts, ["_First", "_Second"]);
    assert!(target.widget().remove_mnemonic_label(&first));
    assert!(!target.widget().remove_mnemonic_label(&first));
    drop(second);
    assert!(
        target.widget().list_mnemonic_labels().is_empty(),
        "the list holds labels weakly"
    );
}
