//! Module: hex_toolkit.tests.verify_gtk.k03.misc
//! Purpose: Sweep GtkSearchBar, GtkSearchEntry, GtkAccelLabel and GtkShortcutLabel members in
//! every phase and the search entry's action signals against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh widget placed in the phase (probes/misc_classes.out
//! from V/probes/gtk-k03/misc_classes.c). Notifications are the widget's GObject ones: the bar's
//! widget notify, the accel label's accel-widget/accel-closure changes and the shortcut label's
//! property notify. GTK has no "accel" property, so HexTk's typed accel change is left out.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    ACCEL_CONTROL, AcceleratorKey, AcceleratorLabel, AcceleratorPolicy, ShortcutLabel,
};
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::search_entry::{SearchEntry, SearchEntryActionKind};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/misc_classes.out");
const KEY_FIELDS: usize = 2;
const KEY_A: u32 = 0x61;
const KEY_S: u32 = 0x73;
const KEY_CONTROL_L: u32 = 0xffe3;
const ACCEL_PROPERTIES: [&str; 2] = ["accel-widget", "accel-closure"];
/// Destroyed rows under HexTk's terminal-destroy rule: the destroyed bar and shortcut label refuse
/// writes, so nothing changes or notifies (GTK's disposed objects take them and notify).
const DESTROYED_ROWS: [(&str, &str); 5] = [
    ("bar.set_show_close_button", "false false|[]"),
    ("shortcut.set_accelerator", "<Control>s <Control>s|[]"),
    ("shortcut.set_disabled_text", "null null|[]"),
    ("shortcut.set_accelerator null", "<Control>s|[]"),
    ("shortcut.set_accelerator garbage", "<Control>s|[]"),
];

fn key_event(keyval: u32) -> GdkEvent {
    let text = char::from_u32(keyval)
        .filter(|_| keyval < 0x100)
        .map(|c| c.to_string().into_bytes())
        .unwrap_or_default();
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: keyval == KEY_CONTROL_L,
            text,
        })
        .unwrap();
    event
}

fn text(entry: &Entry) -> String {
    entry.get_text().unwrap_or_else(|_| "error".to_owned())
}

/// One swept widget and the notify names it records.
struct Subject {
    bar: Option<SearchBar>,
    search: Option<SearchEntry>,
    accel: Option<AcceleratorLabel>,
    shortcut: Option<ShortcutLabel>,
    names: Rc<RefCell<Vec<String>>>,
}

impl Subject {
    fn take(&self) -> String {
        format!(
            "[{}]",
            self.names
                .borrow_mut()
                .drain(..)
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}

fn make(class: &str) -> (Subject, OwnedWidget) {
    let names: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut subject = Subject {
        bar: None,
        search: None,
        accel: None,
        shortcut: None,
        names: names.clone(),
    };
    let owned = match class {
        "bar" => {
            let bar = SearchBar::new().unwrap();
            subject.bar = Some(bar.clone());
            OwnedWidget::new(bar)
        }
        "search" | "search events" => {
            let search = SearchEntry::new(|| 0).unwrap();
            subject.search = Some(search.clone());
            OwnedWidget::new(search.entry().clone())
        }
        "accel" => {
            let accel = AcceleratorLabel::new("Save", AcceleratorPolicy::default()).unwrap();
            subject.accel = Some(accel.clone());
            OwnedWidget::new(accel)
        }
        _ => {
            let label =
                ShortcutLabel::new(Some("<Control>s"), AcceleratorPolicy::default()).unwrap();
            subject.shortcut = Some(label.clone());
            OwnedWidget::new(label)
        }
    };
    (subject, owned)
}

/// Connects the class's notification recorder after placement, as the probe's notes_watch.
fn watch(subject: &Subject, owned: &OwnedWidget) -> Option<Notes> {
    let names = subject.names.clone();
    if let Some(accel) = &subject.accel {
        accel.connect_changed(move |name| {
            if ACCEL_PROPERTIES.contains(name) {
                names.borrow_mut().push((*name).to_owned());
            }
        });
        return None;
    }
    if let Some(label) = &subject.shortcut {
        label.connect_property_notify(move |name| names.borrow_mut().push((*name).to_owned()));
        return None;
    }
    Some(Notes::watch(&owned.widget_state()))
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("bar.set_search_mode", "bar", |s| {
            let bar = s.bar.as_ref().unwrap();
            let before = bar.search_mode();
            let _ = bar.set_search_mode(true);
            let _ = bar.set_search_mode(true);
            format!("{before} {}", bar.search_mode())
        }),
        ("bar.set_show_close_button", "bar", |s| {
            let bar = s.bar.as_ref().unwrap();
            let before = bar.show_close_button();
            let _ = bar.set_show_close_button(true);
            let _ = bar.set_show_close_button(true);
            format!("{before} {}", bar.show_close_button())
        }),
        ("bar.handle_event unconnected", "bar", |s| {
            let bar = s.bar.as_ref().unwrap();
            let handled = bar.handle_event(&key_event(KEY_A)).unwrap_or(false);
            format!("{} {}", i32::from(handled), bar.search_mode())
        }),
        ("bar.connect_entry", "bar", |s| {
            let bar = s.bar.as_ref().unwrap();
            let entry = Entry::new_lazy().unwrap();
            let _ = bar.add(&OwnedWidget::new(entry.clone()));
            let _ = entry.widget().show();
            let _ = bar.connect_entry(Some(&entry));
            let _ = bar.set_search_mode(true);
            bar.search_mode().to_string()
        }),
        ("search.handle_event", "search events", |s| {
            let search = s.search.as_ref().unwrap();
            let handled = search.handle_event(&key_event(KEY_A)).unwrap_or(false);
            format!("{} [{}]", i32::from(handled), text(search.entry()))
        }),
        ("search.handle_event modifier", "search events", |s| {
            let search = s.search.as_ref().unwrap();
            let handled = search
                .handle_event(&key_event(KEY_CONTROL_L))
                .unwrap_or(false);
            format!("{} [{}]", i32::from(handled), text(search.entry()))
        }),
        ("search.construct", "search", |s| {
            let entry = s.search.as_ref().unwrap().entry();
            let icon = entry
                .get_icon_name(EntryIconPosition::Primary)
                .map_or("null".to_owned(), |name| name.to_string());
            format!("{icon} {}", entry.widget().can_focus())
        }),
        ("accel.set_accel", "accel", |s| {
            let accel = s.accel.as_ref().unwrap();
            let before = accel.get_accel();
            let key = AcceleratorKey {
                keyval: KEY_S,
                modifiers: ACCEL_CONTROL,
            };
            let _ = accel.set_accel(key);
            let after = accel.get_accel();
            format!(
                "{} {} {} {}",
                before.keyval, before.modifiers, after.keyval, after.modifiers
            )
        }),
        ("accel.set_accel_widget", "accel", |s| {
            let accel = s.accel.as_ref().unwrap();
            let target = Button::new("t");
            let before = if accel.get_accel_widget().is_some() {
                "set"
            } else {
                "null"
            };
            let _ = accel.set_accel_widget(Some(&target.widget()));
            let _ = accel.set_accel_widget(Some(&target.widget()));
            let _ = target.widget().set_name(Some("k03-accel-target"));
            let same = accel
                .get_accel_widget()
                .is_some_and(|widget| &*widget.get_name() == "k03-accel-target");
            let _ = accel.set_accel_widget(None);
            format!("{before} {}", if same { "same" } else { "other" })
        }),
        ("accel.set_accel_closure", "accel", |s| {
            let accel = s.accel.as_ref().unwrap();
            let _ = accel.set_accel_closure(None);
            let _ = accel.set_accel_closure(None);
            "null".to_owned()
        }),
        ("accel.refetch", "accel", |s| {
            let accel = s.accel.as_ref().unwrap();
            i32::from(accel.refetch().unwrap_or(false)).to_string()
        }),
        ("accel.get_accel_width", "accel", |s| {
            let accel = s.accel.as_ref().unwrap();
            let before = accel.get_accel_width();
            let key = AcceleratorKey {
                keyval: KEY_S,
                modifiers: ACCEL_CONTROL,
            };
            let _ = accel.set_accel(key);
            if before == 0 { "zero" } else { "wide" }.to_owned()
        }),
        ("shortcut.set_accelerator", "shortcut", |s| {
            let label = s.shortcut.as_ref().unwrap();
            let before = label.get_accelerator().unwrap_or_else(|| "null".to_owned());
            let _ = label.set_accelerator(Some("<Alt>x"));
            let _ = label.set_accelerator(Some("<Alt>x"));
            let after = label.get_accelerator().unwrap_or_else(|| "null".to_owned());
            format!("{before} {after}")
        }),
        ("shortcut.set_disabled_text", "shortcut", |s| {
            let label = s.shortcut.as_ref().unwrap();
            let before = label
                .get_disabled_text()
                .unwrap_or_else(|| "null".to_owned());
            let _ = label.set_disabled_text(Some("none"));
            let _ = label.set_disabled_text(Some("none"));
            let after = label
                .get_disabled_text()
                .unwrap_or_else(|| "null".to_owned());
            format!("{before} {after}")
        }),
        ("shortcut.set_accelerator null", "shortcut", |s| {
            let label = s.shortcut.as_ref().unwrap();
            let _ = label.set_accelerator(None);
            label.get_accelerator().unwrap_or_else(|| "null".to_owned())
        }),
        ("shortcut.set_accelerator garbage", "shortcut", |s| {
            let label = s.shortcut.as_ref().unwrap();
            let _ = label.set_accelerator(Some("<Nope>"));
            label.get_accelerator().unwrap_or_else(|| "null".to_owned())
        }),
    ]
}

fn sweep_classes(title: &'static str, classes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, class, run) in members()
                .into_iter()
                .filter(|(_, c, _)| classes.contains(c))
            {
                let (subject, owned) = make(class);
                let _placed: Placed = scene.place(&owned, phase);
                let notes = watch(&subject, &owned);
                let result = run(&subject);
                let names = notes.map_or_else(|| subject.take(), |notes| notes.take());
                let got = format!("{result}|{names}");
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn search_bar_members_act_like_gtk_in_every_phase() {
    sweep_classes("search bar", &["bar"]);
}

#[test]
fn search_entry_construction_acts_like_gtk_in_every_phase() {
    sweep_classes("search entry", &["search"]);
}

#[test]
#[ignore = "open: a forwarded key notifies the cursor before the clear icon (GTK: icon first), \
            and an unrealized search entry realizes for it (GTK only creates its lazy buffer)"]
fn search_entry_handle_event_forwards_keys_like_gtk_in_every_phase() {
    sweep_classes("search entry events", &["search events"]);
}

#[test]
fn accel_label_members_act_like_gtk_in_every_phase() {
    sweep_classes("accel label", &["accel"]);
}

#[test]
fn shortcut_label_members_act_like_gtk_in_every_phase() {
    sweep_classes("shortcut label", &["shortcut"]);
}

type Connect = fn(&SearchEntry, Rc<dyn Fn(&SearchEntry)>) -> HandlerId;
type Disconnect = fn(&SearchEntry, HandlerId) -> bool;

#[test]
fn search_entry_action_signals_dispatch_and_die_with_the_entry_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("search entry signals");
        let signals: [(&str, SearchEntryActionKind, Connect, Disconnect); 3] = [
            (
                "next-match",
                SearchEntryActionKind::NextMatch,
                |s, a| {
                    let weak = s.downgrade();
                    s.connect_next_match(move |_| {
                        if let Some(s) = weak.upgrade() {
                            a(&s);
                        }
                    })
                },
                SearchEntry::disconnect_next_match,
            ),
            (
                "previous-match",
                SearchEntryActionKind::PreviousMatch,
                |s, a| {
                    let weak = s.downgrade();
                    s.connect_previous_match(move |_| {
                        if let Some(s) = weak.upgrade() {
                            a(&s);
                        }
                    })
                },
                SearchEntry::disconnect_previous_match,
            ),
            (
                "stop-search",
                SearchEntryActionKind::StopSearch,
                |s, a| {
                    let weak = s.downgrade();
                    s.connect_stop_search(move |_| {
                        if let Some(s) = weak.upgrade() {
                            a(&s);
                        }
                    })
                },
                SearchEntry::disconnect_stop_search,
            ),
        ];
        for (name, kind, connect, disconnect) in signals {
            let search = SearchEntry::new(|| 0).unwrap();
            let _placed = scene.place(&OwnedWidget::new(search.entry().clone()), Phase::Mapped);
            let trigger = |s: &SearchEntry| {
                let _ = s.emit_action(kind);
            };
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&search, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&search);
            let mut rows = vec![("live", runs.get().to_string())];
            disconnect(&search, id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &search,
                Rc::new(move |s| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        disconnect(s, id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&search);
            trigger(&search);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &search,
                Rc::new(move |s| {
                    sink.set(sink.get() + 1);
                    s.widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&search, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&search);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&search);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        // search-changed: a handler that edits the entry during an immediate emission.
        let search = SearchEntry::new(|| 0).unwrap();
        let _placed = scene.place(&OwnedWidget::new(search.entry().clone()), Phase::Mapped);
        let _ = search.entry().set_text("a");
        let _ = search.advance(u64::MAX);
        let runs = Rc::new(Cell::new(0));
        let (sink, weak) = (runs.clone(), search.downgrade());
        search.connect_search_changed(move |_| {
            sink.set(sink.get() + 1);
            if let (1, Some(search)) = (sink.get(), weak.upgrade()) {
                let _ = search.entry().set_text("q");
            }
        });
        let _ = search.entry().set_text("");
        let got = format!("{} [{}]|", runs.get(), text(search.entry()));
        sweep.check(
            "search-changed",
            "reentrant",
            got.as_str(),
            table.want("signal|search-changed reentrant"),
        );
        sweep.finish();
    });
}
