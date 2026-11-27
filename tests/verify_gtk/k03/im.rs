//! Module: hex_toolkit.tests.verify_gtk.k03.im
//! Purpose: Sweep the GtkIMContextSimple and GtkIMMulticontext members, properties and signals
//! against GTK 3.24 with the simple input method only.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh context (probes/im_sweep.out from
//! V/probes/gtk-k03/im_sweep.c, GTK_IM_MODULE=gtk-im-context-simple, no ibus); events list the
//! commit, preedit, surrounding and property signals in order. Compose tables are process
//! global in GTK and HexTk alike, so the table and compose-file rows use a private
//! ImComposeRegistry: the shared default must not change under other tests. No input method
//! daemon is started or contacted.

use crate::fixture::{NameLog, on_scenario_stack};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::GdkRectangle;
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::im_context::{
    ImComposeKeyPolicy, ImComposeRegistry, ImContext, ImContextSimple, ImMulticontext, ImProperty,
};
use hex_toolkit::signal::HandlerId;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/im_sweep.out");
const KEY_FIELDS: usize = 2;
const COMPOSE_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/k03/probes/compose.txt"
);
const KEY_A: u32 = 0x61;
const KEY_B: u32 = 0x62;
const KEY_C: u32 = 0x63;
const KEY_E: u32 = 0x65;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
const SURROUNDING_CURSOR: i32 = 2;

thread_local! {
    /// Whether the recording retrieve/delete-surrounding handlers answer (the probe's SURROUND).
    static SURROUND: Cell<bool> = const { Cell::new(false) };
}

fn key(context: &ImContext, keyval: u32, press: bool) -> bool {
    let kind = if press {
        GdkEventType::KeyPress
    } else {
        GdkEventType::KeyRelease
    };
    let text = char::from_u32(keyval)
        .filter(|_| keyval < 0x100)
        .map(|c| c.to_string().into_bytes())
        .unwrap_or_default();
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text,
        })
        .unwrap();
    context.filter_keypress(&event).unwrap_or(false)
}

fn preedit(context: &ImContext) -> String {
    context
        .get_preedit_string()
        .map_or("error".to_owned(), |p| {
            format!("[{}] {}", p.text, p.cursor_characters)
        })
}

fn record(context: &ImContext) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    context.connect_commit(move |text| sink.push(&format!("commit:{text}")));
    let sink = log.clone();
    context.connect_preedit_start(move |()| sink.push("preedit-start"));
    let sink = log.clone();
    context.connect_preedit_changed(move |()| sink.push("preedit-changed"));
    let sink = log.clone();
    context.connect_preedit_end(move |()| sink.push("preedit-end"));
    let (sink, weak) = (log.clone(), context.downgrade());
    context.connect_retrieve_surrounding(move |()| {
        sink.push("retrieve-surrounding");
        let answer = SURROUND.with(Cell::get);
        if let (true, Some(context)) = (answer, weak.upgrade()) {
            let _ = context.set_surrounding("hello", -1, SURROUNDING_CURSOR);
        }
        answer
    });
    let sink = log.clone();
    context.connect_delete_surrounding(move |request| {
        sink.push(&format!(
            "delete-surrounding {} {}",
            request.offset_characters, request.count_characters
        ));
        SURROUND.with(Cell::get)
    });
    let sink = log.clone();
    context.connect_property_changed(move |property| {
        sink.push(match property {
            ImProperty::InputPurpose(_) => "notify:input-purpose",
            ImProperty::InputHints(_) => "notify:input-hints",
        })
    });
    log
}

fn take(log: &NameLog) -> String {
    let names = log.names();
    log.clear();
    format!("[{}]", names.join(","))
}

fn surrounding(context: &ImContext, answer: bool) -> String {
    SURROUND.with(|flag| flag.set(answer));
    let result = match context.get_surrounding() {
        Ok(Some(value)) => format!("1 {} {}", value.text, value.cursor_bytes),
        _ => "0 null 0".to_owned(),
    };
    SURROUND.with(|flag| flag.set(false));
    result
}

fn delete(context: &ImContext, answer: bool) -> String {
    SURROUND.with(|flag| flag.set(answer));
    let handled = context.delete_surrounding(-1, 1).unwrap_or(false);
    SURROUND.with(|flag| flag.set(false));
    i32::from(handled).to_string()
}

/// A context under test: the simple one (with its handle for the table rows) or a multicontext.
struct Subject {
    context: ImContext,
    simple: Option<ImContextSimple>,
    multi: Option<ImMulticontext>,
}

fn fresh(kind: &str, private: bool) -> Subject {
    if kind == "multi" {
        let multi = ImMulticontext::default();
        return Subject {
            context: multi.context(),
            simple: None,
            multi: Some(multi),
        };
    }
    let simple = if private {
        ImContextSimple::with_registry(ImComposeRegistry::new(), ImComposeKeyPolicy::default())
    } else {
        ImContextSimple::new()
    };
    Subject {
        context: simple.context(),
        simple: Some(simple),
        multi: None,
    }
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, bool, Member)> {
    vec![
        ("get_preedit_string", false, |s| preedit(&s.context)),
        ("filter_keypress commit", false, |s| {
            i32::from(key(&s.context, KEY_A, true)).to_string()
        }),
        ("filter_keypress release", false, |s| {
            i32::from(key(&s.context, KEY_A, false)).to_string()
        }),
        ("filter_keypress dead key", false, |s| {
            let first = i32::from(key(&s.context, KEY_DEAD_ACUTE, true));
            let shown = preedit(&s.context);
            let second = i32::from(key(&s.context, KEY_E, true));
            format!("{first} {shown} {second}")
        }),
        ("reset", false, |s| {
            key(&s.context, KEY_DEAD_ACUTE, true);
            let _ = s.context.reset();
            preedit(&s.context)
        }),
        ("focus_out", false, |s| {
            let _ = s.context.focus_in();
            key(&s.context, KEY_DEAD_ACUTE, true);
            let _ = s.context.focus_out();
            preedit(&s.context)
        }),
        ("set_use_preedit", false, |s| {
            let _ = s.context.set_use_preedit(false);
            key(&s.context, KEY_DEAD_ACUTE, true);
            preedit(&s.context)
        }),
        ("focus_in", false, |s| {
            let _ = s.context.focus_in();
            let _ = s.context.focus_out();
            "done".to_owned()
        }),
        ("set_cursor_location", false, |s| {
            let area = GdkRectangle {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            };
            let _ = s.context.set_cursor_location(area);
            "done".to_owned()
        }),
        ("get_surrounding none", false, |s| {
            surrounding(&s.context, false)
        }),
        ("get_surrounding", false, |s| surrounding(&s.context, true)),
        ("delete_surrounding none", false, |s| {
            delete(&s.context, false)
        }),
        ("delete_surrounding", false, |s| delete(&s.context, true)),
        ("input-purpose", false, |s| {
            let nick = |context: &ImContext| match context.property("input-purpose") {
                Ok(ImProperty::InputPurpose(purpose)) => {
                    crate::gtk_k03_support::purpose_nick(purpose).to_owned()
                }
                _ => "error".to_owned(),
            };
            let before = nick(&s.context);
            let digits = ImProperty::InputPurpose(EntryInputPurpose::Digits);
            s.context.set_property(digits);
            s.context.set_property(digits);
            format!("{before} {}", nick(&s.context))
        }),
        ("input-hints", false, |s| {
            let bits = |context: &ImContext| match context.property("input-hints") {
                Ok(ImProperty::InputHints(hints)) => format!("0x{:x}", hints.bits()),
                _ => "error".to_owned(),
            };
            let before = bits(&s.context);
            let lowercase = ImProperty::InputHints(EntryInputHints::LOWERCASE);
            s.context.set_property(lowercase);
            s.context.set_property(lowercase);
            format!("{before} {}", bits(&s.context))
        }),
        ("add_table", true, |s| {
            let Some(simple) = &s.simple else {
                return "n/a".to_owned();
            };
            let table = [KEY_A as u16, KEY_B as u16, 0, u16::from(b'X')];
            let _ = simple.add_table(&table, 2, 1);
            let first = i32::from(key(&s.context, KEY_A, true));
            let second = i32::from(key(&s.context, KEY_B, true));
            format!("{first} {second}")
        }),
        ("add_compose_file", true, |s| {
            let Some(simple) = &s.simple else {
                return "n/a".to_owned();
            };
            let _ = simple.add_compose_file(std::path::Path::new(COMPOSE_FILE));
            let first = i32::from(key(&s.context, KEY_A, true));
            let second = i32::from(key(&s.context, KEY_C, true));
            format!("{first} {second}")
        }),
        ("set_context_id", false, |s| {
            let Some(multi) = &s.multi else {
                return "n/a".to_owned();
            };
            let before = multi.get_context_id().unwrap_or_else(|| "null".to_owned());
            let _ = multi.set_context_id(Some("gtk-im-context-simple"));
            let after = multi.get_context_id().unwrap_or_else(|| "null".to_owned());
            format!("{before} {after}")
        }),
        ("get_context_id after key", false, |s| {
            let Some(multi) = &s.multi else {
                return "n/a".to_owned();
            };
            key(&s.context, KEY_A, true);
            multi.get_context_id().unwrap_or_else(|| "null".to_owned())
        }),
    ]
}

/// Rows of the key and preedit group; the others are surrounding, property and module rows.
const KEY_ROWS: [&str; 9] = [
    "get_preedit_string",
    "filter_keypress commit",
    "filter_keypress release",
    "filter_keypress dead key",
    "reset",
    "focus_out",
    "set_use_preedit",
    "focus_in",
    "set_cursor_location",
];

fn sweep_kind(kind: &'static str, keys: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new(kind);
        let rows = members()
            .into_iter()
            .filter(|(name, ..)| KEY_ROWS.contains(name) == keys);
        for (name, private, run) in rows {
            let subject = fresh(kind, private);
            let log = record(&subject.context);
            let got = format!("{}|{}", run(&subject), take(&log));
            sweep.check(
                name,
                kind,
                got.as_str(),
                table.want(&format!("{kind}|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn simple_input_method_keys_and_preedit_act_like_gtk() {
    sweep_kind("simple", true);
}

#[test]
fn simple_input_method_surrounding_properties_and_tables_act_like_gtk() {
    sweep_kind("simple", false);
}

#[test]
fn multicontext_keys_and_preedit_delegate_to_the_simple_method_like_gtk() {
    sweep_kind("multi", true);
}

#[test]
fn multicontext_surrounding_properties_and_ids_act_like_gtk() {
    sweep_kind("multi", false);
}

type Connect = fn(&ImContext, Rc<dyn Fn(&ImContext)>) -> HandlerId;

fn connect_with(context: &ImContext, action: Rc<dyn Fn(&ImContext)>, kind: &str) -> HandlerId {
    let weak = context.downgrade();
    let run = move || {
        if let Some(context) = weak.upgrade() {
            action(&context);
        }
    };
    match kind {
        "commit" => context.connect_commit(move |_| run()),
        "preedit-start" => context.connect_preedit_start(move |()| run()),
        "preedit-changed" => context.connect_preedit_changed(move |()| run()),
        "preedit-end" => context.connect_preedit_end(move |()| run()),
        "retrieve-surrounding" => context.connect_retrieve_surrounding(move |()| {
            run();
            false
        }),
        _ => context.connect_delete_surrounding(move |_| {
            run();
            false
        }),
    }
}

#[test]
fn input_method_signals_dispatch_self_disconnect_and_reenter_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("input method signals");
        let triggers: [(&str, fn(&ImContext)); 6] = [
            ("commit", |c| {
                key(c, KEY_A, true);
            }),
            ("preedit-start", |c| {
                key(c, KEY_DEAD_ACUTE, true);
                key(c, KEY_E, true);
            }),
            ("preedit-changed", |c| {
                key(c, KEY_DEAD_ACUTE, true);
                key(c, KEY_E, true);
            }),
            ("preedit-end", |c| {
                key(c, KEY_DEAD_ACUTE, true);
                key(c, KEY_E, true);
            }),
            ("retrieve-surrounding", |c| {
                let _ = c.get_surrounding();
            }),
            ("delete-surrounding", |c| {
                let _ = c.delete_surrounding(0, 1);
            }),
        ];
        for (name, trigger) in triggers {
            let context = ImContextSimple::new().context();
            let connect: Connect = match name {
                "commit" => |c, a| connect_with(c, a, "commit"),
                "preedit-start" => |c, a| connect_with(c, a, "preedit-start"),
                "preedit-changed" => |c, a| connect_with(c, a, "preedit-changed"),
                "preedit-end" => |c, a| connect_with(c, a, "preedit-end"),
                "retrieve-surrounding" => |c, a| connect_with(c, a, "retrieve-surrounding"),
                _ => |c, a| connect_with(c, a, "delete-surrounding"),
            };
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&context, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&context);
            let mut rows = vec![("live", runs.get().to_string())];
            context.disconnect(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &context,
                Rc::new(move |c| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        c.disconnect(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&context);
            trigger(&context);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let sink = runs.clone();
            connect(
                &context,
                Rc::new(move |c| {
                    sink.set(sink.get() + 1);
                    if sink.get() == 1 {
                        let _ = c.reset();
                    }
                }),
            );
            trigger(&context);
            rows.push(("reentrant", format!("{} {}", runs.get(), preedit(&context))));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}
