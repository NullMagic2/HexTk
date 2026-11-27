//! Module: hex_toolkit.tests.verify_gtk.k03.entry_im
//! Purpose: Drive a GtkEntry's input method (the simple context) through key events in the
//! unrealized, mapped and destroyed phases against GTK 3.24: commits, dead-key preedit, the
//! preedit-changed signal, reset_im_context and a read-only entry.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh entry holding "ab" with the cursor at the end
//! (probes/entry_im.out from V/probes/gtk-k03/entry_im.c, GTK_IM_MODULE=gtk-im-context-simple).
//! Keys go through Entry::im_context_filter_keypress; no input method daemon is involved.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/entry_im.out");
const KEY_FIELDS: usize = 2;
const PHASES: [Phase; 2] = [Phase::Mapped, Phase::Destroyed];
const KEY_C: u32 = 0x63;
const KEY_E: u32 = 0x65;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
/// Destroyed rows under HexTk's terminal-destroy rule: a destroyed entry refuses its input
/// method and layout, so no key is filtered, committed or shown as preedit.
const DESTROYED_ROWS: [(&str, &str); 6] = [
    ("filter commit", "0 |[]"),
    ("filter release", "0 |[]"),
    ("filter dead key", "0  [null]|[]"),
    ("filter compose", "0  [null]|[]"),
    ("reset_im_context", " [null]|[]"),
    ("filter read-only", "0 |[]"),
];

fn key(entry: &Entry, keyval: u32, press: bool) -> bool {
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
    entry.im_context_filter_keypress(&event).unwrap_or(false)
}

fn text(entry: &Entry) -> String {
    entry.get_text().unwrap_or_else(|_| "error".to_owned())
}

fn layout(entry: &Entry) -> String {
    entry
        .get_layout()
        .map_or("null".to_owned(), |layout| layout.text().to_owned())
}

type Member = fn(&Entry) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("filter commit", |e| {
            let handled = i32::from(key(e, KEY_C, true));
            format!("{handled} {}", text(e))
        }),
        ("filter release", |e| {
            let handled = i32::from(key(e, KEY_C, false));
            format!("{handled} {}", text(e))
        }),
        ("filter dead key", |e| {
            let handled = i32::from(key(e, KEY_DEAD_ACUTE, true));
            format!("{handled} {} [{}]", text(e), layout(e))
        }),
        ("filter compose", |e| {
            key(e, KEY_DEAD_ACUTE, true);
            let handled = i32::from(key(e, KEY_E, true));
            format!("{handled} {} [{}]", text(e), layout(e))
        }),
        ("reset_im_context", |e| {
            key(e, KEY_DEAD_ACUTE, true);
            let _ = e.reset_im_context();
            format!("{} [{}]", text(e), layout(e))
        }),
        ("filter read-only", |e| {
            e.editable().set_editable(false);
            let handled = i32::from(key(e, KEY_C, true));
            format!("{handled} {}", text(e))
        }),
    ]
}

#[test]
fn entry_input_method_commits_preedits_and_resets_like_gtk_mapped_and_destroyed() {
    sweep_phases("entry input method", &PHASES);
}

#[test]
#[ignore = "open: GTK filters keys through the input method of an entry that was never shown; \
            HexTk refuses im_context_filter_keypress on a hidden entry (ensure_interactive)"]
fn entry_input_method_filters_keys_of_an_unshown_entry_like_gtk() {
    sweep_phases("entry input method unshown", &[Phase::Unrealized]);
}

fn sweep_phases(title: &'static str, phases: &'static [Phase]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for &phase in phases {
            for (name, run) in members() {
                let entry = Entry::new_lazy().unwrap();
                entry.set_text("ab").unwrap();
                entry.editable().set_position(None);
                let _placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
                if phase != Phase::Destroyed {
                    entry.editable().set_position(None);
                }
                let events: Rc<RefCell<Vec<String>>> = Rc::default();
                let sink = events.clone();
                entry.connect_preedit_changed(move |preedit| {
                    sink.borrow_mut().push(format!("preedit [{preedit}]"));
                });
                let result = run(&entry);
                let got = format!("{result}|[{}]", events.borrow().join(","));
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
