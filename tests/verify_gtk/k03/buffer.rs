//! Module: hex_toolkit.tests.verify_gtk.k03.buffer
//! Purpose: Sweep the GtkEntryBuffer members, properties, guarded inputs and inserted/deleted
//! signals against GTK 3.24, alone, attached to a mapped entry and after that entry is
//! destroyed.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh buffer "abcdef" (probes/buffer_sweep.out from
//! V/probes/gtk-k03/buffer_sweep.c); events list the buffer's notify names and inserted/deleted
//! emissions in order. GTK's (position, n_chars) arguments map to HexTk's position and range:
//! a count runs from the position, a negative count to the end. GTK's vfuncs run through these
//! public calls (insert_text, delete_text, the readers).

use crate::fixture::{NameLog, on_scenario_stack};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::editable::{EditableBuffer, EditableBufferProperty};
use hex_toolkit::entry::Entry;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/buffer_sweep.out");
const KEY_FIELDS: usize = 2;
const TEXT: &str = "abcdef";

fn record(buffer: &EditableBuffer) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    buffer.connect_property_notify(move |property| {
        sink.push(match property {
            EditableBufferProperty::Text => "text",
            EditableBufferProperty::Length => "length",
            EditableBufferProperty::MaxLength => "max-length",
        })
    });
    let sink = log.clone();
    buffer.connect_inserted_text(move |event| {
        sink.push(&format!(
            "inserted {} {} {}",
            event.position, event.text, event.characters
        ))
    });
    let sink = log.clone();
    buffer.connect_deleted_text(move |event| {
        sink.push(&format!("deleted {} {}", event.position, event.characters))
    });
    log
}

fn take(log: &NameLog) -> String {
    let names = log.names();
    log.clear();
    format!("[{}]", names.join(","))
}

/// gtk_entry_buffer_delete_text(position, n_chars): a negative count deletes to the end.
fn delete(buffer: &EditableBuffer, position: usize, count: i32) -> usize {
    let end = usize::try_from(count).ok().map(|count| position + count);
    buffer.delete_text(position, end).unwrap_or(0)
}

type Member = fn(&EditableBuffer, &NameLog) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_text", |b, _| b.text()),
        ("get_length", |b, _| b.length().to_string()),
        ("get_bytes", |b, log| {
            let _ = b.set_text("aé€");
            take(log);
            format!("{} {}", b.byte_length(), b.length())
        }),
        ("get_max_length", |b, _| b.get_max_length().to_string()),
        ("set_text", |b, _| {
            let _ = b.set_text("xyz");
            b.text()
        }),
        ("set_text same", |b, _| {
            let _ = b.set_text(TEXT);
            b.text()
        }),
        ("insert_text", |b, _| {
            let count = b.insert_text(1, "QR").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("delete_text", |b, _| {
            let count = delete(b, 1, 2);
            format!("{count} {}", b.text())
        }),
        ("set_max_length", |b, _| {
            b.set_max_length_clamped(3);
            b.set_max_length_clamped(3);
            format!("{} {}", b.get_max_length(), b.text())
        }),
        ("properties", |b, log| {
            b.set_max_length_clamped(9);
            take(log);
            format!("{}|{}|{}", b.text(), b.length(), b.get_max_length())
        }),
    ]
}

fn boundaries() -> Vec<(&'static str, Member)> {
    vec![
        ("insert_text far", |b, _| {
            let count = b.insert_text(100, "Z").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("insert_text count", |b, _| {
            let count = b.insert_text(0, "XY").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("insert_text empty", |b, _| {
            let count = b.insert_text(0, "").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("delete_text to end", |b, _| {
            let count = delete(b, 4, -1);
            format!("{count} {}", b.text())
        }),
        ("delete_text far", |b, _| {
            let count = delete(b, 100, 2);
            format!("{count} {}", b.text())
        }),
        ("delete_text over", |b, _| {
            let count = delete(b, 4, 100);
            format!("{count} {}", b.text())
        }),
        ("set_max_length negative", |b, _| {
            b.set_max_length_clamped(-5);
            b.get_max_length().to_string()
        }),
        ("set_max_length huge", |b, _| {
            b.set_max_length_clamped(70000);
            b.get_max_length().to_string()
        }),
        ("set_text capped", |b, log| {
            b.set_max_length_clamped(8);
            take(log);
            let _ = b.set_text("0123456789");
            b.text()
        }),
        ("insert_text capped", |b, log| {
            b.set_max_length_clamped(7);
            take(log);
            let count = b.insert_text(0, "XYZ").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("insert_text full", |b, log| {
            b.set_max_length_clamped(6);
            take(log);
            let count = b.insert_text(0, "XYZ").unwrap_or(0);
            format!("{count} {}", b.text())
        }),
        ("set_text empty", |b, _| {
            let _ = b.set_text("");
            format!("[{}] {}", b.text(), b.length())
        }),
    ]
}

/// A buffer in a state: alone, attached to a mapped entry, or orphaned by the entry's destroy.
fn fresh(scene: &Scene, state: &str) -> (EditableBuffer, Option<Entry>, Option<Placed>) {
    let buffer = EditableBuffer::new(TEXT).unwrap();
    if state == "alone" {
        return (buffer, None, None);
    }
    let entry = Entry::new_with_buffer(&buffer).unwrap();
    let placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
    if state == "orphaned" {
        entry.widget().destroy();
    }
    (buffer, Some(entry), Some(placed))
}

fn sweep_state(title: &'static str, state: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        {
            for (name, run) in members() {
                let (buffer, _entry, _placed) = fresh(&scene, state);
                let log = record(&buffer);
                let result = run(&buffer, &log);
                let got = format!("{result}|{}", take(&log));
                sweep.check(
                    name,
                    state,
                    got.as_str(),
                    table.want(&format!("{state}|{name}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_buffer_members_act_like_gtk_on_a_lone_buffer() {
    sweep_state("lone entry buffer", "alone");
}

#[test]
fn entry_buffer_members_act_like_gtk_attached_to_a_mapped_entry() {
    sweep_state("attached entry buffer", "attached");
}

#[test]
fn entry_buffer_members_act_like_gtk_after_the_entry_is_destroyed() {
    sweep_state("orphaned entry buffer", "orphaned");
}

#[test]
fn entry_buffer_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("entry buffer boundaries");
        for (name, run) in boundaries() {
            let buffer = EditableBuffer::new(TEXT).unwrap();
            let log = record(&buffer);
            let result = run(&buffer, &log);
            let got = format!("{result}|{}", take(&log));
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        }
        sweep.finish();
    });
}

type Connect = fn(&EditableBuffer, Rc<dyn Fn(&EditableBuffer)>) -> HandlerId;
type Disconnect = fn(&EditableBuffer, HandlerId) -> bool;

#[test]
fn entry_buffer_signals_dispatch_reenter_and_outlive_the_entry_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry buffer signals");
        let signals: [(
            &str,
            Connect,
            Disconnect,
            fn(&EditableBuffer),
            fn(&EditableBuffer),
        ); 2] = [
            (
                "inserted-text",
                |b, action| {
                    let weak = b.downgrade();
                    b.connect_inserted_text(move |_| {
                        if let Some(b) = weak.upgrade() {
                            action(&b);
                        }
                    })
                },
                EditableBuffer::disconnect_inserted_text,
                |b| {
                    let _ = b.insert_text(2, "Q");
                },
                |b| {
                    let _ = b.insert_text(0, "R");
                },
            ),
            (
                "deleted-text",
                |b, action| {
                    let weak = b.downgrade();
                    b.connect_deleted_text(move |_| {
                        if let Some(b) = weak.upgrade() {
                            action(&b);
                        }
                    })
                },
                EditableBuffer::disconnect_deleted_text,
                |b| {
                    delete(b, 2, 1);
                },
                |b| {
                    delete(b, 0, 1);
                },
            ),
        ];
        for (name, connect, disconnect, trigger, reenter) in signals {
            let (buffer, entry, _placed) = fresh(&scene, "attached");
            let log = record(&buffer);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&buffer, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&buffer);
            let mut rows = vec![("live", runs.get().to_string())];
            disconnect(&buffer, id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &buffer,
                Rc::new(move |b| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        disconnect(b, id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&buffer);
            trigger(&buffer);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let sink = runs.clone();
            let id = connect(
                &buffer,
                Rc::new(move |b| {
                    sink.set(sink.get() + 1);
                    if sink.get() == 1 {
                        reenter(b);
                    }
                }),
            );
            take(&log);
            trigger(&buffer);
            let reentrant = format!("{} {}|{}", runs.get(), buffer.text(), take(&log));
            rows.push(("reentrant", reentrant));
            disconnect(&buffer, id);
            entry.expect("attached").widget().destroy();
            runs.set(0);
            let sink = runs.clone();
            connect(&buffer, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&buffer);
            rows.push(("orphaned", format!("{} {}|", runs.get(), buffer.text())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                let got = if got.contains('|') {
                    got
                } else {
                    format!("{got}|")
                };
                sweep.check(name, step, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
