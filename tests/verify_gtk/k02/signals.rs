//! Module: hex_toolkit.tests.verify_gtk.k02.signals
//! Purpose: Sweep the signals of GtkAssistant, GtkStatusIcon and GtkApplication through the
//! k01 signal steps against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: probes/signals2.out (V/probes/gtk-k02/signals2.c). Assistant signals run live,
//! self-off, destroy and after on a mapped two-page assistant (prepare: live and self-off, as
//! destroying it in prepare crashes GTK). Status icon signals run live, self-off and stop (a
//! TRUE-returning first handler; GTK's boolean signals stop, its void ones do not). Application
//! window-added/removed run live and self-off on a registered application. Not compared:
//! GTK's assistant "escape" (no user handler runs; HexTk has none) and activate-link (launches).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::place_window;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::application::{Application, ApplicationFlags};
use hex_toolkit::assistant::{
    Assistant, AssistantAction, AssistantClass, AssistantEventKind, AssistantOptions,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::status_icon::{StatusIcon, StatusIconEvent, StatusIconEventKind};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/signals2.out");
const KEY_FIELDS: usize = 2;
const APPLICATION_ID: &str = "org.hextk.VerifyK02s";
const POPUP_BUTTON: u32 = 3;
const ICON_SIZE: i32 = 24;

struct Plain;

impl AssistantClass for Plain {}

fn assistant(scene: &Scene) -> Assistant {
    let environment = scene.runtime().window_environment();
    let assistant = Assistant::with_environment(
        AssistantOptions::default(),
        Rc::new(Plain),
        Some(&environment),
        None,
    )
    .expect("the assistant builds");
    for name in ["p0", "p1"] {
        let page = WidgetState::new();
        page.set_name(Some(name)).unwrap();
        page.show().unwrap();
        assistant.append_page(&OwnedWidget::new(page)).unwrap();
    }
    place_window(scene, &assistant.window(), Phase::Mapped);
    assistant
}

type Trigger = fn(&Assistant);

fn assistant_signals() -> [(&'static str, AssistantEventKind, Trigger, bool); 4] {
    [
        (
            "apply",
            AssistantEventKind::Apply,
            |a| {
                let _ = a.activate_action(AssistantAction::Apply);
            },
            true,
        ),
        (
            "cancel",
            AssistantEventKind::Cancel,
            |a| {
                let _ = a.activate_action(AssistantAction::Cancel);
            },
            true,
        ),
        (
            "close",
            AssistantEventKind::Close,
            |a| {
                let _ = a.activate_action(AssistantAction::Close);
            },
            true,
        ),
        (
            "prepare",
            AssistantEventKind::Prepare,
            |a| {
                let next = if a.current_page() == 0 { 1 } else { 0 };
                let _ = a.set_current_page(next);
            },
            false,
        ),
    ]
}

/// Connects an assistant handler for one event kind.
fn on_kind(
    assistant: &Assistant,
    kind: AssistantEventKind,
    action: Rc<dyn Fn(&Assistant)>,
) -> HandlerId {
    let owner = assistant.downgrade();
    assistant.connect_event(move |event| {
        if event.kind == kind {
            if let Some(owner) = owner.upgrade() {
                action(&owner);
            }
        }
    })
}

#[test]
fn assistant_signals_dispatch_self_disconnect_and_die_with_the_assistant_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("assistant signals");
        for (name, kind, trigger, destroy) in assistant_signals() {
            let a = assistant(&scene);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = on_kind(&a, kind, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&a);
            let mut rows = vec![("live", runs.get().to_string())];
            a.disconnect_event(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = on_kind(
                &a,
                kind,
                Rc::new(move |owner| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        owner.disconnect_event(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&a);
            trigger(&a);
            rows.push(("self-off", runs.get().to_string()));
            if destroy {
                runs.set(0);
                let second = Rc::new(Cell::new(0));
                let sink = runs.clone();
                on_kind(
                    &a,
                    kind,
                    Rc::new(move |owner| {
                        sink.set(sink.get() + 1);
                        owner.window().widget().destroy();
                    }),
                );
                let sink = second.clone();
                on_kind(&a, kind, Rc::new(move |_| sink.set(sink.get() + 1)));
                trigger(&a);
                rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
                runs.set(0);
                second.set(0);
                trigger(&a);
                rows.push(("after", format!("{},{}", runs.get(), second.get())));
            }
            for (step, got) in rows {
                let want = table.want(&format!("assistant {name}|{step}"));
                sweep.check(name, step, got.as_str(), want);
            }
            a.window().widget().destroy();
        }
        sweep.finish();
    });
}

fn icon_event(kind: StatusIconEventKind) -> StatusIconEvent {
    match kind {
        StatusIconEventKind::Activate => StatusIconEvent::Activate,
        StatusIconEventKind::PopupMenu => StatusIconEvent::PopupMenu {
            button: Some(POPUP_BUTTON),
            timestamp: Some(0),
            x: 0,
            y: 0,
        },
        StatusIconEventKind::SizeChanged => StatusIconEvent::SizeChanged(ICON_SIZE),
        StatusIconEventKind::ButtonPress => {
            StatusIconEvent::ButtonPress(GdkEvent::new(GdkEventType::ButtonPress))
        }
        StatusIconEventKind::ButtonRelease => {
            StatusIconEvent::ButtonRelease(GdkEvent::new(GdkEventType::ButtonRelease))
        }
        StatusIconEventKind::Scroll => StatusIconEvent::Scroll(GdkEvent::new(GdkEventType::Scroll)),
        StatusIconEventKind::QueryTooltip => StatusIconEvent::QueryTooltip {
            x: 1,
            y: 1,
            keyboard: false,
            tooltip: Tooltip::new(),
        },
    }
}

const ICON_SIGNALS: [(&str, StatusIconEventKind); 7] = [
    ("activate", StatusIconEventKind::Activate),
    ("popup-menu", StatusIconEventKind::PopupMenu),
    ("size-changed", StatusIconEventKind::SizeChanged),
    ("button-press-event", StatusIconEventKind::ButtonPress),
    ("button-release-event", StatusIconEventKind::ButtonRelease),
    ("scroll-event", StatusIconEventKind::Scroll),
    ("query-tooltip", StatusIconEventKind::QueryTooltip),
];

fn on_icon(
    icon: &StatusIcon,
    kind: StatusIconEventKind,
    action: Rc<dyn Fn(&StatusIcon) -> bool>,
) -> HandlerId {
    let owner = icon.downgrade();
    icon.connect_event(move |event| match owner.upgrade() {
        Some(owner) if event.kind() == kind => action(&owner),
        _ => false,
    })
}

/// Runs live, self-off and stop for the named status icon signals.
fn sweep_icon_signals(title: &str, names: &[&str]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    for (name, kind) in ICON_SIGNALS.into_iter().filter(|(n, _)| names.contains(n)) {
        let icon = StatusIcon::new("verify-gtk-k02").expect("the icon builds");
        let runs = Rc::new(Cell::new(0));
        let sink = runs.clone();
        let id = on_icon(
            &icon,
            kind,
            Rc::new(move |_| {
                sink.set(sink.get() + 1);
                false
            }),
        );
        let _ = icon.emit(icon_event(kind));
        let mut rows = vec![("live", runs.get().to_string())];
        icon.disconnect(id);
        runs.set(0);
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (sink, slot) = (runs.clone(), own.clone());
        let id = on_icon(
            &icon,
            kind,
            Rc::new(move |owner| {
                sink.set(sink.get() + 1);
                if let Some(id) = slot.get() {
                    owner.disconnect(id);
                }
                false
            }),
        );
        own.set(Some(id));
        let _ = icon.emit(icon_event(kind));
        let _ = icon.emit(icon_event(kind));
        rows.push(("self-off", runs.get().to_string()));
        runs.set(0);
        let second = Rc::new(Cell::new(0));
        let sink = runs.clone();
        on_icon(
            &icon,
            kind,
            Rc::new(move |_| {
                sink.set(sink.get() + 1);
                true
            }),
        );
        let sink = second.clone();
        on_icon(
            &icon,
            kind,
            Rc::new(move |_| {
                sink.set(sink.get() + 1);
                false
            }),
        );
        let _ = icon.emit(icon_event(kind));
        rows.push(("stop", format!("{},{}", runs.get(), second.get())));
        for (step, got) in rows {
            let want = table.want(&format!("icon {name}|{step}"));
            sweep.check(name, step, got.as_str(), want);
        }
    }
    sweep.finish();
}

#[test]
fn status_icon_action_signals_dispatch_and_ignore_handler_results_like_gtk() {
    sweep_icon_signals("status icon action signals", &["activate", "popup-menu"]);
}

#[test]
fn status_icon_event_signals_dispatch_and_stop_on_true_like_gtk() {
    sweep_icon_signals(
        "status icon event signals",
        &[
            "size-changed",
            "button-press-event",
            "button-release-event",
            "scroll-event",
            "query-tooltip",
        ],
    );
}

#[test]
fn application_window_signals_dispatch_and_self_disconnect_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let app = Application::with_flags(
            Some(APPLICATION_ID),
            ApplicationFlags::NON_UNIQUE,
            scene.runtime(),
        )
        .expect("the application builds");
        app.register().expect("the application registers");
        let mut sweep = Sweep::new("application signals");
        for name in ["window-added", "window-removed"] {
            let window = scene.window();
            let cycle = |app: &Application| {
                let _ = app.add_window(&window);
                let _ = app.remove_window(&window);
            };
            let connect = |app: &Application, action: Rc<dyn Fn(&Application)>| {
                let owner = app.downgrade();
                let run = move || {
                    if let Some(owner) = owner.upgrade() {
                        action(&owner);
                    }
                };
                if name == "window-added" {
                    app.connect_window_added(move |_| run())
                } else {
                    app.connect_window_removed(move |_| run())
                }
            };
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&app, Rc::new(move |_| sink.set(sink.get() + 1)));
            cycle(&app);
            let mut rows = vec![("live", runs.get().to_string())];
            app.disconnect(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &app,
                Rc::new(move |owner| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        owner.disconnect(id);
                    }
                }),
            );
            own.set(Some(id));
            cycle(&app);
            cycle(&app);
            rows.push(("self-off", runs.get().to_string()));
            for (step, got) in rows {
                let want = table.want(&format!("application {name}|{step}"));
                sweep.check(name, step, got.as_str(), want);
            }
            window.widget().destroy();
        }
        sweep.finish();
    });
}
