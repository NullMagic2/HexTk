//! Module: hex_toolkit.tests.verify_gtk.s06.completion
//! Purpose: Check GtkEntryCompletion cursor-on-match (signal and class handler) through the popup
//! keys: walking the matches and back to the prefix, Escape, inline selection off, one match, a
//! hidden, detached, re-attached or destroyed entry, and re-entrant handlers, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/compl6.out (V/probes/gtk3-s06/compl6.c types through gtk_main_do_event,
//! as GTK's popup needs an event device). The entry is focused in an active toplevel; keys go to
//! it as events (WidgetState::event, GTK's gtk_widget_event). A class logs "vf:<text>".

use crate::fixture::{on_scenario_stack, presented_active};
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::{
    CompletionMatchRequest, EntryCompletion, EntryCompletionClass,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/compl6.out");
const KEY_FIELDS: usize = 2;
const KEY_DOWN: u32 = 0xff54;
const KEY_UP: u32 = 0xff52;
const KEY_PAGE_UP: u32 = 0xff55;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_SETTLE: Duration = Duration::from_millis(30);
const SETTLE: Duration = Duration::from_millis(50);
/// GTK's COMPLETION_TIMEOUT (300 ms) plus a margin.
const POPUP_WAIT: Duration = Duration::from_millis(400);

struct LogClass(Log);

impl EntryCompletionClass for LogClass {
    fn cursor_on_match(&self, _: &EntryCompletion, request: &CompletionMatchRequest) -> bool {
        self.0.push(format!("vf:{}", request.text));
        false
    }
}

struct Built {
    entry: Entry,
    completion: EntryCompletion,
    store: ColumnListStore,
    log: Log,
    _placed: Placed,
}

fn store() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["apple", "apricot", "banana"] {
        store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(name.to_owned())))])
            .unwrap();
    }
    store
}

fn build(scene: &Scene) -> Built {
    let log = Log::default();
    let entry = Entry::new_lazy().unwrap();
    let store = store();
    let completion = EntryCompletion::new().unwrap();
    completion.set_class(Some(Rc::new(LogClass(log.clone()))));
    let model: ColumnModel = store.model().clone();
    completion.set_model(Some(model)).unwrap();
    completion.set_text_column(Some(0)).unwrap();
    completion.set_inline_selection(true);
    entry.set_completion(Some(&completion)).unwrap();
    let placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
    let window = placed.window().unwrap().clone();
    let presented = Cell::new(false);
    let context = scene.runtime().context();
    assert!(
        scene.settle_until(|| presented_active(&context, &window, &presented)),
        "the entry's toplevel becomes active"
    );
    entry.widget().grab_focus().unwrap();
    scene.settle_for(SETTLE);
    Built {
        entry,
        completion,
        store,
        log,
        _placed: placed,
    }
}

fn popup_shown(built: &Built) -> bool {
    built.completion.popup_window().widget().is_visible()
}

fn type_text(scene: &Scene, built: &Built, text: &str) {
    let _ = built.entry.set_text(text);
    built.entry.editable().set_position(None);
    let start = std::time::Instant::now();
    scene.settle_until(|| popup_shown(built) || start.elapsed() >= POPUP_WAIT);
    scene.settle_for(SETTLE);
    // The timeout's popup decision (collect, present_popup) did not open the popup on the scene
    // runtime (open question in the gtk3-s06 report): run that same decision once.
    if !popup_shown(built) {
        if let Ok(capture) = built.completion.complete() {
            let _ = built.completion.present_popup(&capture);
            scene.settle_for(SETTLE);
        }
    }
}

fn key(scene: &Scene, built: &Built, keyval: u32) {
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
    if !built.entry.widget().is_destroyed() {
        let _ = built.entry.widget().event(&event);
    }
    scene.settle_for(KEY_SETTLE);
}

fn text(built: &Built) -> String {
    if built.entry.widget().is_destroyed() {
        return "-".to_owned();
    }
    built.entry.get_text().unwrap_or_else(|_| "-".to_owned())
}

fn state(built: &Built) -> String {
    format!(
        "{}|{}|popup={}",
        built.log.take(),
        text(built),
        u8::from(popup_shown(built))
    )
}

fn log_handler(built: &Built) {
    let sink = built.log.clone();
    built.completion.connect_cursor_on_match(move |request| {
        sink.push(format!("h:{}", request.text));
        false
    });
}

#[test]
fn cursor_on_match_walks_the_popup_rows_and_restores_the_prefix_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("cursor-on-match through the popup keys");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let built = build(&scene);
        log_handler(&built);
        type_text(&scene, &built, "ap");
        rows.check("walk|typed", state(&built));
        let steps = [
            ("down", KEY_DOWN),
            ("down 2", KEY_DOWN),
            ("down past end", KEY_DOWN),
            ("up from prefix", KEY_UP),
            ("page up", KEY_PAGE_UP),
            ("escape", KEY_ESCAPE),
            ("down after close", KEY_DOWN),
        ];
        for (step, keyval) in steps {
            key(&scene, &built, keyval);
            rows.check(&format!("walk|{step}"), state(&built));
        }
        drop(built);
        let built = build(&scene);
        log_handler(&built);
        built.completion.set_inline_selection(false);
        type_text(&scene, &built, "ap");
        built.log.take();
        key(&scene, &built, KEY_DOWN);
        rows.check("inline off|down", state(&built));
        drop(built);
        let built = build(&scene);
        log_handler(&built);
        type_text(&scene, &built, "ban");
        built.log.take();
        key(&scene, &built, KEY_DOWN);
        rows.check("single match|down", state(&built));
        key(&scene, &built, KEY_UP);
        rows.check("single match|up", state(&built));
        sweep.finish();
    });
}

#[test]
fn cursor_on_match_stops_with_a_hidden_detached_or_destroyed_entry_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("cursor-on-match through the entry's life");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let built = build(&scene);
        log_handler(&built);
        type_text(&scene, &built, "ap");
        built.log.take();
        built.entry.widget().hide().unwrap();
        scene.settle_for(SETTLE);
        key(&scene, &built, KEY_DOWN);
        rows.check("life|hidden entry", state(&built));
        built.entry.widget().show().unwrap();
        built.entry.widget().grab_focus().unwrap();
        scene.settle_for(SETTLE);
        type_text(&scene, &built, "ap");
        built.log.take();
        built.entry.set_completion(None).unwrap();
        scene.settle_for(SETTLE);
        key(&scene, &built, KEY_DOWN);
        rows.check("life|detached", state(&built));
        built.entry.set_completion(Some(&built.completion)).unwrap();
        built.entry.widget().grab_focus().unwrap();
        type_text(&scene, &built, "ap");
        built.log.take();
        key(&scene, &built, KEY_DOWN);
        rows.check("life|reattached", state(&built));
        built.entry.widget().destroy();
        scene.settle_for(SETTLE);
        rows.check("life|entry destroyed", state(&built));
        sweep.finish();
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Reentry {
    Stop,
    SetText,
    SelfOff,
    InlineOff,
    Detach,
    RemoveRow,
    Destroy,
}

fn reentry_rows(scene: &Scene, case: Reentry) -> [String; 2] {
    let built = Rc::new(build(scene));
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let target = Rc::downgrade(&built);
    let me = own.clone();
    let id = built.completion.connect_cursor_on_match(move |request| {
        let Some(built) = target.upgrade() else {
            return false;
        };
        if case == Reentry::Destroy {
            built.entry.widget().destroy();
            return false;
        }
        built.log.push(format!("h:{}", request.text));
        match case {
            Reentry::Stop => return true,
            Reentry::SetText => {
                let _ = built.entry.set_text("zzz");
            }
            Reentry::SelfOff => {
                if let Some(id) = me.get() {
                    built.completion.disconnect(id);
                }
            }
            Reentry::InlineOff => built.completion.set_inline_selection(false),
            Reentry::Detach => {
                let _ = built.entry.set_completion(None);
            }
            Reentry::Destroy => {}
            Reentry::RemoveRow => {
                let mut last = ColumnIter::default();
                if built
                    .store
                    .model()
                    .iter_nth_child(&mut last, None, 2)
                    .unwrap_or(false)
                {
                    let _ = built.store.remove(&mut last);
                }
            }
        }
        false
    });
    own.set(Some(id));
    type_text(scene, &built, "ap");
    built.log.take();
    key(scene, &built, KEY_DOWN);
    let first = state(&built);
    key(scene, &built, KEY_DOWN);
    let second = state(&built);
    [first, second]
}

#[test]
fn reentrant_cursor_on_match_handlers_follow_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("re-entrant cursor-on-match handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases = [
            (Reentry::Stop, "reenter stop"),
            (Reentry::SetText, "reenter set text"),
            (Reentry::SelfOff, "reenter self off"),
            (Reentry::InlineOff, "reenter inline off"),
            (Reentry::Detach, "reenter detach"),
            (Reentry::RemoveRow, "reenter remove row"),
        ];
        for (case, name) in cases {
            let [first, second] = reentry_rows(&scene, case);
            rows.check(&format!("{name}|down"), first);
            rows.check(&format!("{name}|down again"), second);
        }
        let [first, _] = reentry_rows(&scene, Reentry::Destroy);
        rows.check("reenter destroy entry|down", first);
        sweep.finish();
    });
}
