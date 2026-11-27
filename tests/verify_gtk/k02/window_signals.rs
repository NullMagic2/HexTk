//! Module: hex_toolkit.tests.verify_gtk.k02.window_signals
//! Purpose: Verify the GtkWindow action signals (dispatch, self-disconnect, destroy in a
//! handler, emission after destroy) and the activation virtual methods against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A fresh mapped scene toplevel holding one button runs each signal through the
//! k01 signal steps (live, self-off, destroy, after). The vfunc rows drive activate_default and
//! activate_focus, the activate-* class handlers, the enable-debugging class handler and the
//! idle keys-changed after mnemonic changes. Expected rows: probes/window_signals.out from
//! V/probes/gtk-k02/window_signals.c. Activations count the button's activate action signal.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::PHASE_SETTLE;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{Button, ButtonAction};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowActivationKind};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/window_signals.out");
const KEY_FIELDS: usize = 2;
const KEY_M: u32 = 0x06d;
const KEY_N: u32 = 0x06e;
const IDLE_PERIOD: Duration = Duration::from_millis(50);

type Action = Rc<dyn Fn(&Window)>;
type Connect = fn(&Window, Action) -> HandlerId;
type Disconnect = fn(&Window, HandlerId) -> bool;
type Trigger = fn(&Window, &OwnedWidget);

struct Row {
    name: &'static str,
    connect: Connect,
    disconnect: Disconnect,
    trigger: Trigger,
}

fn rows() -> [Row; 5] {
    [
        Row {
            name: "activate-default",
            connect: |window, action| window.connect_activate_default(move |w| action(w)),
            disconnect: |window, id| window.disconnect_activate_default(id),
            trigger: |window, _| window.emit_activate_action(WindowActivationKind::Default),
        },
        Row {
            name: "activate-focus",
            connect: |window, action| window.connect_activate_focus(move |w| action(w)),
            disconnect: |window, id| window.disconnect_activate_focus(id),
            trigger: |window, _| window.emit_activate_action(WindowActivationKind::Focus),
        },
        Row {
            name: "keys-changed",
            connect: |window, action| window.connect_keys_changed(move |w| action(w)),
            disconnect: |window, id| window.disconnect_keys_changed(id),
            trigger: |window, _| {
                let _ = window.keys_changed();
            },
        },
        Row {
            name: "enable-debugging",
            connect: |window, action| {
                window.connect_enable_debugging(move |request| {
                    action(&request.window);
                    false
                })
            },
            disconnect: |window, id| window.disconnect_enable_debugging(id),
            trigger: |window, _| {
                window.emit_enable_debugging(false);
            },
        },
        Row {
            name: "set-focus",
            connect: |window, action| {
                window.connect_set_focus(false, move |request| action(&request.window))
            },
            disconnect: |window, id| window.disconnect_set_focus(id),
            trigger: |window, target| {
                let next = window.get_focus().is_none().then_some(target);
                let _ = window.set_focus(next);
            },
        },
    ]
}

/// A mapped toplevel holding one button, as the probe's fresh().
fn fresh(scene: &Scene) -> (Window, Button, OwnedWidget) {
    let window = scene.window();
    let button = Button::new("b");
    let target = OwnedWidget::new(button.clone());
    window.set_child(Some(&target)).unwrap();
    button.widget().show().unwrap();
    window.widget().show().unwrap();
    let widget = window.widget();
    assert!(
        scene.settle_until(|| widget.get_mapped()),
        "the window maps"
    );
    (window, button, target)
}

/// Runs the k01 signal steps for the named signals.
fn sweep_signals(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for row in rows().into_iter().filter(|row| names.contains(&row.name)) {
            let (window, _button, target) = fresh(&scene);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = (row.connect)(&window, Rc::new(move |_| sink.set(sink.get() + 1)));
            (row.trigger)(&window, &target);
            sweep.check(
                row.name,
                "live",
                runs.get().to_string(),
                table.want(&format!("{}|live", row.name)).to_owned(),
            );
            (row.disconnect)(&window, id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot, disconnect) = (runs.clone(), own.clone(), row.disconnect);
            let id = (row.connect)(
                &window,
                Rc::new(move |w| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        disconnect(w, id);
                    }
                }),
            );
            own.set(Some(id));
            (row.trigger)(&window, &target);
            (row.trigger)(&window, &target);
            let want = table.want(&format!("{}|self-off", row.name));
            sweep.check(
                row.name,
                "self-off",
                runs.get().to_string(),
                want.to_owned(),
            );
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            (row.connect)(
                &window,
                Rc::new(move |w| {
                    sink.set(sink.get() + 1);
                    w.widget().destroy();
                }),
            );
            let sink = second.clone();
            (row.connect)(&window, Rc::new(move |_| sink.set(sink.get() + 1)));
            (row.trigger)(&window, &target);
            let got = format!("{},{}", runs.get(), second.get());
            let want = table.want(&format!("{}|destroy", row.name));
            sweep.check(row.name, "destroy", got, want.to_owned());
            runs.set(0);
            second.set(0);
            (row.trigger)(&window, &target);
            let got = format!("{},{}", runs.get(), second.get());
            let want = table.want(&format!("{}|after", row.name));
            sweep.check(row.name, "after", got, want.to_owned());
        }
        sweep.finish();
    });
}

#[test]
fn window_activation_signals_dispatch_self_disconnect_and_die_with_the_window_like_gtk() {
    sweep_signals(
        "window activation signals",
        &["activate-default", "activate-focus"],
    );
}

#[test]
fn window_keys_debugging_and_focus_signals_dispatch_and_die_with_the_window_like_gtk() {
    sweep_signals(
        "window keys, debugging and focus signals",
        &["keys-changed", "enable-debugging", "set-focus"],
    );
}

#[test]
fn window_activation_virtual_methods_pick_default_then_focus_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (window, button, target) = fresh(&scene);
        let clicks = Rc::new(Cell::new(0));
        let sink = clicks.clone();
        button
            .connect_action(ButtonAction::Activate, move |_| sink.set(sink.get() + 1))
            .unwrap();
        let rows: RefCell<Vec<(String, String)>> = RefCell::default();
        let record = |case: &str, result: bool| {
            let row = format!("{}|{}", i32::from(result), clicks.replace(0));
            rows.borrow_mut().push((case.to_owned(), row));
        };
        window.set_focus(None).unwrap();
        record("activate_default none", window.activate_default());
        record("activate_focus none", window.activate_focus());
        button.widget().set_can_default(true).unwrap();
        window.set_default_button(Some(&button)).unwrap();
        record("activate_default button", window.activate_default());
        window.emit_activate_action(WindowActivationKind::Default);
        record("emit activate-default button", false);
        window.set_default_button(None).unwrap();
        window.set_focus(Some(&target)).unwrap();
        record("activate_focus button", window.activate_focus());
        window.emit_activate_action(WindowActivationKind::Focus);
        record("emit activate-focus button", false);
        record("activate_default focus fallback", window.activate_default());
        button.widget().set_sensitive(false).unwrap();
        record("activate_focus insensitive", window.activate_focus());
        button.widget().set_sensitive(true).unwrap();
        let debugging = window.emit_enable_debugging(false);
        rows.borrow_mut().push((
            "enable-debugging false".to_owned(),
            format!("{}|0", i32::from(debugging)),
        ));
        let keys = Rc::new(Cell::new(0));
        let sink = keys.clone();
        window.connect_keys_changed(move |_| sink.set(sink.get() + 1));
        let state = button.widget().clone();
        window.add_mnemonic(KEY_M, &state).unwrap();
        let count = |case: &str| {
            rows.borrow_mut()
                .push((case.to_owned(), format!("{}|0", keys.get())));
        };
        count("keys-changed before idle");
        scene.settle_for(IDLE_PERIOD);
        count("keys-changed after idle");
        window.remove_mnemonic(KEY_M, &state);
        window.add_mnemonic(KEY_N, &state).unwrap();
        scene.settle_for(IDLE_PERIOD + PHASE_SETTLE);
        count("keys-changed coalesced");
        window.widget().destroy();
        let mut sweep = Sweep::new("window activation vfuncs");
        for (case, got) in rows.into_inner() {
            sweep.check(
                &case,
                "vfunc",
                got.as_str(),
                table.want(&format!("vfunc|{case}")),
            );
        }
        sweep.finish();
    });
}
