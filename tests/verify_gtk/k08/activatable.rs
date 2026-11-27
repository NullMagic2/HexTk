//! Module: hex_toolkit.tests.verify_gtk.k08.activatable
//! Purpose: Sweep GtkActivatable on a button proxy (related action, action appearance, sync and
//! activation) in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/activatable.out (V/probes/gtk-k08/activatable.c): a fresh
//! button proxy per row and a fresh action "act" (label "Label", tooltip "Tip"); the log lists
//! the proxy's related-action, use-action-appearance and label notifies and the action's
//! activate emissions, recorded from after placing.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, destroyed_or};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action::{Action, ActionEnvironment, ActionProxy, ActionProxyKind};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/activatable.out");
const LOGGED: [&str; 3] = ["related-action", "use-action-appearance", "label"];
/// Destroyed rows under terminal destroy: the destroyed proxy refuses the binding and its
/// appearance, so nothing changes or notifies (GTK's disposed button takes them).
const DESTROYED_ROWS: [(&str, &str); 7] = [
    ("set_related_action", "null 1 null|[]"),
    ("set_use_action_appearance", "null 1 null|[]"),
    ("use_action_appearance bound", "null 1 null|[]"),
    ("label follows action", "null 1 null|[]"),
    ("clear related action", "null 1 null|[]"),
    ("clicked activates", "null 1 null|[]"),
    ("sync null", "null 1 null|[]"),
];

fn state(proxy: &ActionProxy, action: &Action) -> String {
    let related = proxy
        .get_related_action()
        .is_some_and(|related| related.get_name() == action.get_name());
    let label = proxy.button().label_option();
    format!(
        "{} {} {}",
        if related { "action" } else { "null" },
        if proxy.get_use_action_appearance() {
            "1"
        } else {
            "0"
        },
        label.as_deref().unwrap_or("null")
    )
}

type Member = fn(&ActionProxy, &Action, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_related_action", |p, a, _| {
            let _ = p.set_related_action(Some(a));
            let _ = p.set_related_action(Some(a));
            state(p, a)
        }),
        ("set_use_action_appearance", |p, a, _| {
            let _ = p.set_use_action_appearance(false);
            let _ = p.set_use_action_appearance(false);
            state(p, a)
        }),
        ("use_action_appearance bound", |p, a, log| {
            let _ = p.set_related_action(Some(a));
            log.take();
            let _ = p.set_use_action_appearance(false);
            state(p, a)
        }),
        ("label follows action", |p, a, log| {
            let _ = p.set_related_action(Some(a));
            log.take();
            let _ = a.set_label(Some("Other"));
            state(p, a)
        }),
        ("clear related action", |p, a, log| {
            let _ = p.set_related_action(Some(a));
            log.take();
            let _ = p.set_related_action(None);
            state(p, a)
        }),
        ("clicked activates", |p, a, log| {
            let _ = p.set_related_action(Some(a));
            log.take();
            let _ = p.button().clicked();
            state(p, a)
        }),
        ("sync null", |p, a, log| {
            let _ = p.set_related_action(Some(a));
            log.take();
            let _ = p.sync_action_properties(None);
            state(p, a)
        }),
        ("getters", |p, a, _| state(p, a)),
    ]
}

#[test]
fn activatable_button_proxies_bind_actions_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("activatable members");
        for phase in Phase::ALL {
            for (name, run) in members() {
                let action =
                    Action::new(&environment, "act", Some("Label"), Some("Tip"), None).unwrap();
                let log = Log::default();
                let sink = log.clone();
                action.connect_activate(move |_| sink.push("action activate"));
                let proxy = ActionProxy::new_unbound(ActionProxyKind::Button, false).unwrap();
                let _placed = scene.place(&OwnedWidget::new(proxy.button()), phase);
                let sink = log.clone();
                proxy.widget().connect_notify(None, move |event| {
                    if LOGGED.contains(&event.name) {
                        sink.push(&format!("n:{}", event.name));
                    }
                });
                let result = run(&proxy, &action, &log);
                let got = format!("{result}|{}", log.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    want = destroyed_or(&DESTROYED_ROWS, name, want);
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
