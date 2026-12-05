//! Module: hex_toolkit.tests.verify_gtk.s05.accel
//! Purpose: Sweep the accelerator functions and the key-binding sets, entries and
//! gtk_bindings_activate(_event) through their life states against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/accel5.out (V/probes/gtk3-s05/accel5.c). Accelerator
//! function states: no display, the Xvfb display, mask changed and restored, display closed
//! (keycode functions read its keymap); HexTk's mask is the explicit AcceleratorPolicy. Binding
//! sets have no destroy: fresh, populated, skipped, removed and add_path, activated on a button
//! in each widget phase through set_native_key_bindings (registry, target and keymap).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorKey, AcceleratorMap, AcceleratorPolicy, BindingError, BindingRegistry, BindingSet,
    BindingSignal, BindingTarget, accelerator_get_label, accelerator_get_label_with_keycode,
    accelerator_name_with_keycode, accelerator_parse_with_keycode, accelerator_valid,
    bindings_activate, bindings_activate_event,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::gdk_keymap::GdkKeymap;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/accel5.out");
const SHIFT: u32 = 1;
const CONTROL: u32 = 1 << 2;
const MOD4: u32 = 1 << 6;
const SUPER: u32 = 1 << 26;
const HYPER: u32 = 1 << 27;
const META: u32 = 1 << 28;
const ALT: u32 = 1 << 3;
const KEY_X: u32 = 0x78;
const KEY_A: u32 = 0x61;
const KEY_B: u32 = 0x62;
const KEY_C: u32 = 0x63;
const KEY_TAB: u32 = 0xff09;
const KEY_F7: u32 = 0xffc4;
const KEY_F8: u32 = 0xffc5;
const KEYCODE_A: u32 = 38;
/// GtkPathType GTK_PATH_CLASS, GtkPathPriorityType GTK_PATH_PRIO_MASK and an unknown path type.
const GTK_PATH_CLASS: u32 = 2;
const GTK_PATH_PRIO_MASK: u32 = 0x0f;
const INVALID_PATH_TYPE: u32 = 99;
/// GLib's G_TOKEN_NONE, gtk_binding_entry_add_signal_from_string's success value.
const TOKEN_NONE: u32 = 256;
/// Without a display GTK names <Control> and masks 0xd (it reads the keymap); HexTk's explicit
/// AcceleratorPolicy keeps <Primary> and the full mask (contract: explicit primary policy).
const DISPLAYLESS_ROWS: [(&str, &str, &str); 4] = [
    (
        "nodisplay",
        "name x ctrl super mod4",
        "<Primary><Mod4><Super>x",
    ),
    ("nodisplay", "get_default_mod_mask", "1c00000d"),
    (
        "closed",
        "name x ctrl super mod4",
        "<Primary><Mod4><Super>x",
    ),
    ("closed", "name_with_keycode 0 38 ctrl", "<Primary>0x26"),
];

/// "same" when an entry added through one handle is visible through the other (GTK compares
/// the singleton pointer).
fn same_map(a: &AcceleratorMap, b: &AcceleratorMap, tag: &str) -> &'static str {
    let path = format!("<s05>/identity-{tag}");
    let key = AcceleratorKey {
        keyval: KEY_A,
        modifiers: 0,
    };
    a.add_entry(&path, key).unwrap();
    match b.lookup_entry(&path) {
        Ok(Some(_)) => "same",
        _ => "other",
    }
}

fn plain_rows(rows: &mut Rows, policy: &AcceleratorPolicy, state: &str) {
    let mut check = |call: &str, got: String| match DISPLAYLESS_ROWS
        .iter()
        .find(|(named_state, named_call, _)| *named_state == state && *named_call == call)
    {
        Some((_, _, named)) => rows.check_named("accel", state, call, &got, named),
        None => rows.check("accel", state, call, got),
    };
    for text in ["<Control><Shift>F5", "<Super><Mod4>x"] {
        let got = policy.parse(text).map_or("0 0".to_owned(), |key| {
            format!("{:x} {:x}", key.keyval, key.modifiers)
        });
        check(&format!("parse {text}"), got);
    }
    let x = AcceleratorKey {
        keyval: KEY_X,
        modifiers: CONTROL | SUPER | MOD4,
    };
    check("name x ctrl super mod4", policy.name(x));
    check("label x ctrl super mod4", accelerator_get_label(x));
    let valid = |keyval, modifiers| {
        u32::from(accelerator_valid(AcceleratorKey { keyval, modifiers })).to_string()
    };
    check("valid a ctrl", valid(KEY_A, CONTROL));
    check("valid a mod4", valid(KEY_A, MOD4));
    check("valid Tab", valid(KEY_TAB, 0));
    check(
        "get_default_mod_mask",
        format!("{:x}", policy.get_default_mod_mask()),
    );
}

fn keycode_rows(rows: &mut Rows, policy: &AcceleratorPolicy, keymap: &GdkKeymap, state: &str) {
    let parsed = match accelerator_parse_with_keycode(policy, "<Control>a", keymap) {
        Ok(parsed) => format!(
            "{:x} {:x} [{}]",
            parsed.key.keyval,
            parsed.key.modifiers,
            parsed
                .keycodes
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Err(_) => "0 0 []".to_owned(),
    };
    rows.check("accel", state, "parse_with_keycode <Control>a", parsed);
    let bare = AcceleratorKey {
        keyval: 0,
        modifiers: CONTROL,
    };
    let call = "name_with_keycode 0 38 ctrl";
    let name = accelerator_name_with_keycode(policy, bare, KEYCODE_A, keymap);
    match DISPLAYLESS_ROWS
        .iter()
        .find(|(named_state, named_call, _)| *named_state == state && *named_call == call)
    {
        Some((_, _, named)) => rows.check_named("accel", state, call, &name, named),
        None => rows.check("accel", state, call, name),
    }
    let a = AcceleratorKey {
        keyval: KEY_A,
        modifiers: CONTROL,
    };
    rows.check(
        "accel",
        state,
        "label_with_keycode a 38 ctrl",
        accelerator_get_label_with_keycode(a, KEYCODE_A, keymap),
    );
}

#[test]
fn accelerator_functions_answer_alike_without_a_display_with_one_masked_and_after_it_closes() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("accelerator functions in their life states");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let policy = AcceleratorPolicy::default();
        let map = AcceleratorMap::new(policy.clone());
        rows.check("map", "nodisplay", "get", "map");
        rows.check(
            "map",
            "nodisplay",
            "get again",
            same_map(&map.get(), &map, "a"),
        );
        plain_rows(&mut rows, &policy, "nodisplay");
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        let environment = scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let keymap = wait(&scene, GdkKeymap::get_for_display(&display)).unwrap();
        let code = keymap
            .get_entries_for_keyval(KEY_A)
            .first()
            .map_or(0, |entry| entry.keycode);
        rows.check("accel", "display", "keycode of a", code.to_string());
        let x = AcceleratorKey {
            keyval: KEY_X,
            modifiers: CONTROL,
        };
        map.add_entry("<s05>/x", x).unwrap();
        map.lock_path("<s05>/x").unwrap();
        rows.check(
            "map",
            "display",
            "get after add and lock",
            same_map(&map.get(), &map, "b"),
        );
        plain_rows(&mut rows, &policy, "display");
        keycode_rows(&mut rows, &policy, &keymap, "display");
        policy.set_default_mod_mask(MOD4);
        plain_rows(&mut rows, &policy, "masked");
        keycode_rows(&mut rows, &policy, &keymap, "masked");
        policy.set_default_mod_mask(CONTROL | SHIFT | ALT | SUPER | HYPER | META);
        plain_rows(&mut rows, &policy, "restored");
        keycode_rows(&mut rows, &policy, &keymap, "restored");
        display.close();
        plain_rows(&mut rows, &policy, "closed");
        keycode_rows(&mut rows, &policy, &keymap, "closed");
        drop(closer);
        sweep.finish();
    });
}

/// A GtkButton twin target: "clicked" clicks the button; a destroyed button refuses.
struct ClickTarget {
    button: Button,
    own_sets: Vec<String>,
}

impl BindingTarget for ClickTarget {
    fn emit_binding_action(&self, signal: &BindingSignal) -> Result<bool, BindingError> {
        if signal.name != "clicked" {
            return Ok(false);
        }
        self.button
            .clicked()
            .map(|()| true)
            .map_err(|_| BindingError::Destroyed)
    }

    fn binding_sets(&self) -> Vec<String> {
        self.own_sets.clone()
    }
}

fn key_event(keyval: u32, keycode: u32, kind: GdkEventType) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: CONTROL,
            keyval,
            hardware_keycode: u16::try_from(keycode).unwrap(),
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

/// GTK's destroyed button still answers the class signal (handled 1) with every handler
/// disconnected (0 clicks); terminal destroy refuses the emission (Destroyed): "0|0".
const DESTROYED_ROWS: [&str; 7] = [
    "add_signal then activate",
    "add_signall then activate",
    "from_string then activate",
    "add_path then activate",
    "add_path edge then activate",
    "bindings_activate F7",
    "bindings_activate_event F7",
];

#[test]
fn binding_sets_entries_and_widget_activation_follow_every_target_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("binding sets through target phases");
        let environment = scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let keymap = wait(&scene, GdkKeymap::get_for_display(&display)).unwrap();
        let code = |keyval| {
            keymap
                .get_entries_for_keyval(keyval)
                .first()
                .map_or(0, |entry| entry.keycode)
        };
        let registry = BindingRegistry::new(AcceleratorPolicy::default());
        let class_set = registry.by_class("GtkButton").unwrap();
        class_set.add_signal(KEY_F7, CONTROL, "clicked", &[]);
        for phase in Phase::ALL {
            let p = phase.label();
            let mut rows = Rows {
                sweep: &mut sweep,
                table: &table,
            };
            let button = Button::new("b");
            let clicks = Rc::new(Cell::new(0_u32));
            let counter = clicks.clone();
            button
                .connect_clicked(move |_| counter.set(counter.get() + 1))
                .unwrap();
            let target = Rc::new(ClickTarget {
                button: button.clone(),
                own_sets: Vec::new(),
            });
            let installed =
                button
                    .widget()
                    .set_native_key_bindings(registry.clone(), target.clone(), &keymap);
            let placed = scene.place(&OwnedWidget::new(button.clone()), phase);
            let name = format!("s05-{p}");
            let set = registry.new_set(&name).unwrap();
            rows.check("bind", p, "set_new", format!("{}|0", set.name()));
            let same = registry
                .find(&name)
                .is_some_and(|found| found.name() == set.name());
            rows.check(
                "bind",
                p,
                "find",
                format!("{}|0", if same { "same" } else { "other" }),
            );
            let by_class = registry.by_class("GtkButton").unwrap();
            rows.check("bind", p, "by_class", format!("{}|0", by_class.name()));
            let row = |rows: &mut Rows, step: &str, result: Result<bool, BindingError>| {
                let got = format!(
                    "{}|{}",
                    u32::from(result.unwrap_or(false)),
                    clicks.replace(0)
                );
                if phase == Phase::Destroyed && DESTROYED_ROWS.contains(&step) {
                    rows.check_named("bind", p, step, &got, "0|0");
                } else {
                    rows.check("bind", p, step, got);
                }
            };
            let activate =
                |set: &BindingSet, keyval| set.activate(target.as_ref(), keyval, CONTROL);
            set.add_signal(KEY_A, CONTROL, "clicked", &[]);
            row(&mut rows, "add_signal then activate", activate(&set, KEY_A));
            set.add_signall(
                KEY_B,
                CONTROL,
                BindingSignal {
                    name: "clicked".to_owned(),
                    arguments: Vec::new(),
                },
            );
            row(
                &mut rows,
                "add_signall then activate",
                activate(&set, KEY_B),
            );
            let token = set
                .add_signal_from_string("bind \"<Control>c\" { \"clicked\" () }")
                .map_or_else(|_| "error".to_owned(), |()| TOKEN_NONE.to_string());
            rows.check("bind", p, "add_signal_from_string", format!("{token}|0"));
            row(
                &mut rows,
                "from_string then activate",
                activate(&set, KEY_C),
            );
            set.skip(KEY_A, CONTROL);
            row(&mut rows, "skip then activate", activate(&set, KEY_A));
            set.remove(KEY_B, CONTROL);
            row(&mut rows, "remove then activate", activate(&set, KEY_B));
            set.add_path(0, "*", 0);
            row(&mut rows, "add_path then activate", activate(&set, KEY_C));
            set.add_path(GTK_PATH_CLASS, "", GTK_PATH_PRIO_MASK);
            row(
                &mut rows,
                "add_path edge then activate",
                activate(&set, KEY_C),
            );
            assert!(
                installed.is_ok(),
                "{p}: bindings install on the live button"
            );
            let widget = button.widget();
            let calls: [(&str, u32, u32); 4] = [
                ("bindings_activate F7", KEY_F7, CONTROL),
                ("bindings_activate F7 shift", KEY_F7, CONTROL | SHIFT),
                ("bindings_activate own set key", KEY_C, CONTROL),
                ("bindings_activate keyval 0", 0, 0),
            ];
            for (step, keyval, modifiers) in calls {
                row(
                    &mut rows,
                    step,
                    bindings_activate(&widget, keyval, modifiers),
                );
            }
            let events = [
                ("bindings_activate_event F7", KEY_F7, GdkEventType::KeyPress),
                (
                    "bindings_activate_event F7 release",
                    KEY_F7,
                    GdkEventType::KeyRelease,
                ),
                (
                    "bindings_activate_event unbound",
                    KEY_F8,
                    GdkEventType::KeyPress,
                ),
            ];
            for (step, keyval, kind) in events {
                let event = key_event(keyval, code(keyval), kind);
                row(&mut rows, step, bindings_activate_event(&widget, &event));
            }
            let other = GdkEvent::new(GdkEventType::ButtonPress);
            assert_eq!(
                bindings_activate_event(&widget, &other),
                Ok(false),
                "{p}: a non-key event activates nothing"
            );
            drop(placed);
        }
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        // GTK 3.24.52 aborts (g_assert_not_reached in gtkrc.c) on an unknown path type; HexTk's
        // deprecated add_path ignores every pattern, as the contract says, and keeps working.
        let set = registry.new_set("s05-type99").unwrap();
        set.add_path(INVALID_PATH_TYPE, "Gtk*Nothing", 0);
        rows.check_named(
            "bind",
            "any",
            "add_path type 99",
            "returned|0",
            "returned|0",
        );
        sweep.finish();
    });
}
