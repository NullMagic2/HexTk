//! Module: hex_toolkit.tests.verify_gtk.gm.radio
//! Purpose: Check writes of GtkRadioAction's "value" property and their notifications against
//! GTK 3.24 in every radio group state.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/radiogm.out (V/probes/gtk-missing/radiogm.c): r1 (1), r2 (2)
//! and r3 (3), grouped states with r3 active; writes go to r3 through the generic property write
//! (g_object_set's twin). The log holds r3's notify names, r1's current-value notify and r1's
//! changed emissions with the current value.

use crate::fixture::on_scenario_stack;
use crate::gtk_gm_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{
    Action, ActionEnvironment, ActionProperty, ActionPropertyValue, RadioAction, ToggleAction,
};

const TABLE: &str = include_str!("probes/radiogm.out");
const KEY_FIELDS: usize = 3;
const WRITES: [(&str, i32); 7] = [
    ("set 9", 9),
    ("set 9 again", 9),
    ("set 0", 0),
    ("set -5", -5),
    ("set max", i32::MAX),
    ("set min", i32::MIN),
    ("set 3 back", 3),
];

fn value_of(radio: &RadioAction) -> i32 {
    match radio.action().property(ActionProperty::Value) {
        Ok(ActionPropertyValue::Integer(value)) => value,
        _ => panic!("a radio action reads its value property"),
    }
}

#[test]
fn radio_action_value_writes_notify_every_time_and_move_the_current_value_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("radio value writes");
        let env = ActionEnvironment::default();
        for state in ["alone", "grouped", "left", "peer-dropped"] {
            let r1 = RadioAction::new(&env, "r1", Some("R1"), None, None, 1).unwrap();
            let r2 = RadioAction::new(&env, "r2", Some("R2"), None, None, 2).unwrap();
            let r3 = RadioAction::new(&env, "r3", Some("R3"), None, None, 3).unwrap();
            if state != "alone" {
                r2.join_group(Some(&r1)).unwrap();
                r3.join_group(Some(&r1)).unwrap();
                r3.toggle().set_active(true).unwrap();
            }
            if state == "left" {
                r3.join_group(None).unwrap();
            }
            if state == "peer-dropped" {
                drop(r2);
            }
            let log = Log::default();
            let sink = log.clone();
            r3.action()
                .connect_notify(None, move |event| sink.push(format!("r3:n:{}", event.name)));
            let sink = log.clone();
            r1.action()
                .connect_notify(Some("current-value"), move |event| {
                    sink.push(format!("r1:n:{}", event.name))
                });
            let sink = log.clone();
            r1.connect_changed(move |event| {
                sink.push(format!("r1:changed:{}", event.current.get_current_value()))
            });
            let row = |step: &str, sweep: &mut Sweep| {
                let got = format!(
                    "{} {}|{}",
                    value_of(&r3),
                    r1.get_current_value(),
                    log.take()
                );
                let want = table.want(&format!("radio|{state}|{step}"));
                sweep.check(step, state, got.as_str(), want);
            };
            row("start", &mut sweep);
            for (step, value) in WRITES {
                let written = r3
                    .action()
                    .set_property(ActionProperty::Value, ActionPropertyValue::Integer(value));
                assert!(written.is_ok(), "{state} {step}: value is writable");
                row(step, &mut sweep);
            }
            let _ = r1.set_current_value(2);
            row("set_current_value 2", &mut sweep);
            let _ = r1.set_current_value(3);
            row("set_current_value 3", &mut sweep);
        }
        sweep.finish();
    });
}

#[test]
fn radio_action_typed_value_setter_is_the_property_write_and_only_radios_have_value() {
    on_scenario_stack(|| {
        let env = ActionEnvironment::default();
        let radio = RadioAction::new(&env, "r", Some("R"), None, None, 4).unwrap();
        let log = Log::default();
        let sink = log.clone();
        radio
            .action()
            .connect_notify(None, move |event| sink.push(event.name));
        radio.set_value(4).unwrap();
        radio.set_value(6).unwrap();
        assert_eq!(
            log.take(),
            "[value,value]",
            "every write notifies, an equal one too"
        );
        assert_eq!((radio.value(), radio.get_current_value()), (6, 6));
        // GtkAction and GtkToggleAction have no "value" property.
        let plain = Action::new(&env, "plain", None, None, None).unwrap();
        let toggle = ToggleAction::new(&env, "toggle", None, None, None).unwrap();
        for action in [&plain, toggle.action()] {
            let write = ActionPropertyValue::Integer(1);
            assert!(action.set_property(ActionProperty::Value, write).is_err());
            assert!(action.property(ActionProperty::Value).is_err());
        }
    });
}
