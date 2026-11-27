//! Module: hex_toolkit.tests.verify_gtk.k03.entry_signals
//! Purpose: Run the GtkEntry action and preedit signals through the k01 signal steps (live,
//! self-disconnect, destroy in a handler, after destroy) against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each signal runs on a mapped, focused entry holding "abcd"
//! (probes/entry_signals.out from V/probes/gtk-k03/entry_signals.c). Triggers are the public
//! HexTk calls that emit the signal: the action calls, emit_populate_popup for the popup GTK
//! builds on popup-menu, and a dead-acute key then Escape through im_context_filter_keypress for
//! preedit-changed. GObject dispose disconnects every handler, so a handler that destroys the
//! entry ends the emission.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{Entry, EntryDeleteType, EntryDirectionControl, EntryMovementStep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/entry_signals.out");
const KEY_FIELDS: usize = 2;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
const KEY_ESCAPE: u32 = 0xff1b;

type Action = Rc<dyn Fn(&Entry)>;
type Connect = fn(&Entry, Action) -> HandlerId;
type Disconnect = fn(&Entry, HandlerId) -> bool;
type Trigger = fn(&Entry);

fn key(entry: &Entry, keyval: u32) {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    let _ = entry.im_context_filter_keypress(&event);
}

fn owner(entry: &Entry, action: Action) -> impl Fn() + 'static {
    let weak = entry.downgrade();
    move || {
        if let Some(entry) = weak.upgrade() {
            action(&entry);
        }
    }
}

fn signals() -> Vec<(&'static str, Connect, Disconnect, Trigger)> {
    vec![
        (
            "activate",
            |e, a| {
                let run = owner(e, a);
                e.connect_activate(move |_| run())
            },
            Entry::disconnect_activate,
            |e| {
                let _ = e.activate();
            },
        ),
        (
            "backspace",
            |e, a| {
                let run = owner(e, a);
                e.connect_backspace(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_backspace,
            |e| {
                let _ = e.backspace();
            },
        ),
        (
            "copy-clipboard",
            |e, a| {
                let run = owner(e, a);
                e.connect_copy_clipboard(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_copy_clipboard,
            |e| {
                let _ = e.copy_clipboard();
            },
        ),
        (
            "cut-clipboard",
            |e, a| {
                let run = owner(e, a);
                e.connect_cut_clipboard(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_cut_clipboard,
            |e| {
                let _ = e.cut_clipboard();
            },
        ),
        (
            "delete-from-cursor",
            |e, a| {
                let run = owner(e, a);
                e.connect_delete_from_cursor(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_delete_from_cursor,
            |e| {
                let _ = e.delete_from_cursor(EntryDeleteType::Characters, 1);
            },
        ),
        (
            "insert-at-cursor",
            |e, a| {
                let run = owner(e, a);
                e.connect_insert_at_cursor(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_insert_at_cursor,
            |e| {
                let _ = e.insert_at_cursor("x");
            },
        ),
        (
            "insert-emoji",
            |e, a| {
                let run = owner(e, a);
                e.connect_insert_emoji(move || {
                    run();
                    false
                })
            },
            Entry::disconnect_insert_emoji,
            |e| {
                let _ = e.insert_emoji();
            },
        ),
        (
            "move-cursor",
            |e, a| {
                let run = owner(e, a);
                e.connect_move_cursor(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_move_cursor,
            |e| {
                let _ = e.move_cursor_action(
                    EntryMovementStep::LogicalPositions,
                    1,
                    false,
                    WidgetLayoutDirection::LeftToRight,
                );
            },
        ),
        (
            "paste-clipboard",
            |e, a| {
                let run = owner(e, a);
                e.connect_paste_clipboard(move || {
                    run();
                    false
                })
            },
            Entry::disconnect_paste_clipboard,
            |e| {
                let _ = e.paste_clipboard();
            },
        ),
        (
            "toggle-direction",
            |e, a| {
                let run = owner(e, a);
                e.connect_toggle_direction(move |_| {
                    run();
                    EntryDirectionControl::Continue
                })
            },
            Entry::disconnect_toggle_direction,
            |e| {
                let _ = e.toggle_direction();
            },
        ),
        (
            "toggle-overwrite",
            |e, a| {
                let run = owner(e, a);
                e.connect_toggle_overwrite(move |_| {
                    run();
                    false
                })
            },
            Entry::disconnect_toggle_overwrite,
            |e| {
                let _ = e.toggle_overwrite();
            },
        ),
        (
            "populate-popup",
            |e, a| {
                let run = owner(e, a);
                e.connect_populate_popup(false, move |_| run())
            },
            Entry::disconnect_populate_popup,
            |e| {
                let _ = e.emit_populate_popup(&OwnedWidget::new(Label::new("menu")));
            },
        ),
        (
            "preedit-changed",
            |e, a| {
                let run = owner(e, a);
                e.connect_preedit_changed(move |_| run())
            },
            Entry::disconnect_preedit_changed,
            |e| {
                key(e, KEY_DEAD_ACUTE);
                key(e, KEY_ESCAPE);
            },
        ),
    ]
}

fn sweep_signals(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, connect, disconnect, trigger) in
            signals().into_iter().filter(|(n, ..)| names.contains(n))
        {
            let entry = Entry::new_lazy().expect("the entry builds");
            entry.set_text("abcd").unwrap();
            let _placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
            let _ = entry.widget().grab_focus();
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&entry, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&entry);
            let mut rows = vec![("live", runs.get().to_string())];
            disconnect(&entry, id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &entry,
                Rc::new(move |e| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        disconnect(e, id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&entry);
            trigger(&entry);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &entry,
                Rc::new(move |e| {
                    sink.set(sink.get() + 1);
                    e.widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&entry, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&entry);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&entry);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_editing_action_signals_dispatch_and_die_with_the_entry_like_gtk() {
    sweep_signals(
        "entry editing signals",
        &[
            "backspace",
            "delete-from-cursor",
            "insert-at-cursor",
            "move-cursor",
        ],
    );
}

#[test]
fn entry_activation_and_toggle_signals_dispatch_and_die_with_the_entry_like_gtk() {
    sweep_signals(
        "entry toggle signals",
        &["activate", "toggle-overwrite", "toggle-direction"],
    );
}

#[test]
fn entry_clipboard_popup_emoji_and_preedit_signals_dispatch_and_die_with_the_entry_like_gtk() {
    sweep_signals(
        "entry clipboard signals",
        &[
            "copy-clipboard",
            "cut-clipboard",
            "paste-clipboard",
            "insert-emoji",
            "populate-popup",
            "preedit-changed",
        ],
    );
}
