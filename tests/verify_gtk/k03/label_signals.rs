//! Module: hex_toolkit.tests.verify_gtk.k03.label_signals
//! Purpose: Run the GtkLabel action and link signals through the k01 signal steps (live,
//! self-disconnect, destroy in a handler, after destroy) against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each signal runs on a mapped selectable label with a link and text
//! (probes/label_signals.out from V/probes/gtk-k03/label_signals.c, whose environment has no URI
//! handler). Triggers are the public emitters: emit_label_action for the keybinding signals
//! and the popup, activate_link for activate-link. The labels have no services, so a default
//! link activation opens nothing.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::EntryMovementStep;
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{Label, LabelAction, LabelSelectionAction};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/label_signals.out");
const KEY_FIELDS: usize = 2;
const LINK: &str = "http://x";

type Action = Rc<dyn Fn(&Label)>;
type Connect = fn(&Label, Action) -> HandlerId;
type Trigger = fn(&Label);

fn kind_of(action: &LabelAction) -> &'static str {
    match action {
        LabelAction::ActivateCurrentLink => "activate-current-link",
        LabelAction::CopyClipboard => "copy-clipboard",
        LabelAction::MoveCursor(_) => "move-cursor",
        LabelAction::PopulatePopup(_) => "populate-popup",
    }
}

/// A handler for the one action signal of that kind.
fn on_action(label: &Label, kind: &'static str, action: Action) -> HandlerId {
    let weak = label.downgrade();
    label.connect_label_action(move |request| {
        if let (true, Some(label)) = (kind_of(request) == kind, weak.upgrade()) {
            action(&label);
        }
    })
}

fn signals() -> Vec<(&'static str, Connect, Trigger)> {
    vec![
        (
            "activate-current-link",
            |l, a| on_action(l, "activate-current-link", a),
            |l| {
                let _ = l.emit_label_action(LabelAction::ActivateCurrentLink);
            },
        ),
        (
            "activate-link",
            |l, a| {
                let weak = l.downgrade();
                l.connect_activate_link(move |_| {
                    if let Some(label) = weak.upgrade() {
                        a(&label);
                    }
                    false
                })
            },
            |l| {
                let _ = l.activate_link(LINK);
            },
        ),
        (
            "copy-clipboard",
            |l, a| on_action(l, "copy-clipboard", a),
            |l| {
                let _ = l.emit_label_action(LabelAction::CopyClipboard);
            },
        ),
        (
            "move-cursor",
            |l, a| on_action(l, "move-cursor", a),
            |l| {
                let step = LabelSelectionAction::Cursor {
                    step: EntryMovementStep::LogicalPositions,
                    count: 1,
                    extend: false,
                };
                let _ = l.emit_label_action(LabelAction::MoveCursor(step));
            },
        ),
        (
            "populate-popup",
            |l, a| on_action(l, "populate-popup", a),
            |l| {
                if let Ok(menu) = Menu::new(&MenuEnvironment::default()) {
                    let _ = l.emit_label_action(LabelAction::PopulatePopup(menu));
                }
            },
        ),
    ]
}

#[test]
fn label_action_and_link_signals_dispatch_and_die_with_the_label_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("label signals");
        for (name, connect, trigger) in signals() {
            let label = Label::new("");
            let _ = label.set_markup(format!("<a href=\"{LINK}\">x</a> text"));
            let _ = label.set_selectable(true);
            let _placed = scene.place(&OwnedWidget::new(label.clone()), Phase::Mapped);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&label, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&label);
            let mut rows = vec![("live", runs.get().to_string())];
            label.disconnect_label_handler(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &label,
                Rc::new(move |l| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        l.disconnect_label_handler(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&label);
            trigger(&label);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &label,
                Rc::new(move |l| {
                    sink.set(sink.get() + 1);
                    l.widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&label, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&label);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&label);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}
