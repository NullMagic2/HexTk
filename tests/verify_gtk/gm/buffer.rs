//! Module: hex_toolkit.tests.verify_gtk.gm.buffer
//! Purpose: Check EditableBuffer::emit_inserted_text / emit_deleted_text (GtkEntryBuffer's emit
//! functions) and the EditableClass changed slot against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/bufemit.out (V/probes/gtk-missing/bufemit.c). Emits run on a
//! buffer alone, attached to a mapped entry with selection 1..4, and after that entry's destroy;
//! the log interleaves buffer events (b:) and entry events (e:) in emission order. The changed slot
//! is a replacement EditableClass that logs and chains every method to the entry's own class.

use crate::fixture::on_scenario_stack;
use crate::gtk_gm_support::{Closer, Log};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::editable::{
    EditableBuffer, EditableBufferProperty, EditableClass, EditableError, EditableModel,
};
use hex_toolkit::entry::Entry;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/bufemit.out");
const EMIT_KEYS: usize = 3;
const CHANGED_KEYS: usize = 2;
const TEXT: &str = "hello";
/// The entry notifications the probe keeps.
const ENTRY_NOTES: [&str; 4] = ["text", "text-length", "cursor-position", "selection-bound"];

/// The probe's emit steps: (row, inserted (position, text, count) or deleted (position, count)).
enum Emit {
    Inserted(usize, &'static str, usize),
    Deleted(usize, usize),
}

const STEPS: [(&str, Emit); 8] = [
    ("insert 2 XY 2", Emit::Inserted(2, "XY", 2)),
    ("insert 0 empty 0", Emit::Inserted(0, "", 0)),
    ("insert 99 Z 1", Emit::Inserted(99, "Z", 1)),
    ("insert 1 abc 1", Emit::Inserted(1, "abc", 1)),
    ("delete 1 2", Emit::Deleted(1, 2)),
    ("delete 0 0", Emit::Deleted(0, 0)),
    ("delete 99 5", Emit::Deleted(99, 5)),
    ("delete 2 1000", Emit::Deleted(2, 1000)),
];

fn watch_buffer(buffer: &EditableBuffer, log: &Log) {
    let sink = log.clone();
    buffer.connect_property_notify(move |property| {
        sink.push(match property {
            EditableBufferProperty::Text => "b:n:text",
            EditableBufferProperty::Length => "b:n:length",
            EditableBufferProperty::MaxLength => "b:n:max-length",
        })
    });
    let sink = log.clone();
    buffer.connect_inserted_text(move |event| {
        sink.push(format!(
            "b:ins:{}:{}:{}",
            event.position, event.text, event.characters
        ))
    });
    let sink = log.clone();
    buffer.connect_deleted_text(move |event| {
        sink.push(format!("b:del:{}:{}", event.position, event.characters))
    });
}

fn watch_entry(entry: &Entry, log: &Log) {
    let sink = log.clone();
    entry
        .editable()
        .connect_text_changed(move |_| sink.push("e:changed"));
    let sink = log.clone();
    entry.widget().connect_notify(None, move |event| {
        if ENTRY_NOTES.contains(&event.name) {
            sink.push(format!("e:n:{}", event.name));
        }
    });
}

fn ends(entry: Option<&Entry>) -> String {
    entry.map_or_else(
        || "- -".to_owned(),
        |entry| {
            let bounds = entry.editable().get_selection_bounds();
            format!("{} {}", bounds.cursor, bounds.anchor)
        },
    )
}

/// The buffer alone, attached to a mapped entry (selection 1..4) or orphaned by its destroy.
fn state(scene: &Scene, name: &str, log: &Log) -> (EditableBuffer, Option<Entry>, Option<Placed>) {
    let buffer = EditableBuffer::new(TEXT).unwrap();
    let mut held = (None, None);
    if name != "alone" {
        let entry = Entry::new_with_buffer(&buffer).unwrap();
        let placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
        entry.editable().select_region(1, Some(4));
        watch_entry(&entry, log);
        if name == "destroyed" {
            entry.widget().destroy();
        }
        held = (Some(entry), Some(placed));
    }
    watch_buffer(&buffer, log);
    log.take();
    (buffer, held.0, held.1)
}

#[test]
fn entry_buffer_emits_run_their_signals_without_editing_alone_attached_and_orphaned_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, EMIT_KEYS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("entry buffer emits");
        for name in ["alone", "entry", "destroyed"] {
            let log = Log::default();
            let (buffer, entry, _placed) = state(&scene, name, &log);
            let row = |log: &Log| {
                format!(
                    "{} {}|{}|{}",
                    buffer.text(),
                    buffer.length(),
                    ends(entry.as_ref()),
                    log.take()
                )
            };
            let want = table.want(&format!("emit|{name}|start"));
            sweep.check("start", name, row(&log).as_str(), want);
            for (step, emit) in STEPS {
                match emit {
                    Emit::Inserted(position, text, count) => {
                        buffer.emit_inserted_text(position, text, count).unwrap();
                    }
                    Emit::Deleted(position, count) => buffer.emit_deleted_text(position, count),
                }
                let want = table.want(&format!("emit|{name}|{step}"));
                sweep.check(step, name, row(&log).as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_buffer_emits_refuse_an_embedded_nul_and_take_huge_counts_without_overflow() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let log = Log::default();
        let (buffer, entry, _placed) = state(&scene, "entry", &log);
        // GTK's C string cannot hold a NUL: HexTk refuses it before any emission.
        assert_eq!(
            buffer.emit_inserted_text(0, "a\0b", 3),
            Err(EditableError::EmbeddedNul)
        );
        assert_eq!(log.take(), "[]", "a refused emit emits nothing");
        // A count past every index removes everything after the start from the endpoints,
        // as GTK's MIN(endpoint, end) - position does, with no arithmetic overflow.
        buffer.emit_deleted_text(1, usize::MAX);
        assert_eq!(ends(entry.as_ref()), "1 1");
        assert_eq!(buffer.text(), TEXT, "the stored text is unchanged");
        buffer.emit_deleted_text(usize::MAX, usize::MAX);
        assert_eq!(ends(entry.as_ref()), "1 1");
    });
}

/// Logs its changed slot and chains every method to the class it replaced.
struct LogClass {
    parent: Rc<dyn EditableClass>,
    log: Log,
}

impl EditableClass for LogClass {
    fn insert_text(
        &self,
        model: &EditableModel,
        position: usize,
        text: &str,
    ) -> Result<usize, EditableError> {
        self.parent.insert_text(model, position, text)
    }

    fn delete_text(
        &self,
        model: &EditableModel,
        start: usize,
        end: Option<usize>,
    ) -> Result<(), EditableError> {
        self.parent.delete_text(model, start, end)
    }

    fn set_position(&self, model: &EditableModel, position: Option<usize>) {
        self.parent.set_position(model, position);
    }

    fn set_selection_bounds(&self, model: &EditableModel, start: usize, end: Option<usize>) {
        self.parent.set_selection_bounds(model, start, end);
    }

    fn set_selection_bounds_signed(&self, model: &EditableModel, start: i32, end: i32) {
        self.parent.set_selection_bounds_signed(model, start, end);
    }

    fn set_editable(&self, model: &EditableModel, editable: bool) {
        self.parent.set_editable(model, editable);
    }

    fn changed(&self, model: &EditableModel) {
        self.log.push("class");
        self.parent.changed(model);
    }
}

#[test]
fn editable_changed_slot_runs_between_handlers_and_only_for_real_changes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, CHANGED_KEYS);
        let mut sweep = Sweep::new("editable changed slot");
        let log = Log::default();
        let entry = Entry::new_lazy().unwrap();
        let editable = entry.editable();
        editable.set_class(Some(Rc::new(LogClass {
            parent: editable.class(),
            log: log.clone(),
        })));
        let buffer = entry.get_buffer().unwrap();
        let sink = log.clone();
        let handler = editable.connect_text_changed(move |_| sink.push("handler"));
        let sink = log.clone();
        let after = editable.connect_text_changed_after(move |_| sink.push("after"));
        let check = |step: &str, sweep: &mut Sweep| {
            let got = format!("{}|{}", entry.get_text().unwrap(), log.take());
            sweep.check(
                step,
                "live",
                got.as_str(),
                table.want(&format!("changed|{step}")),
            );
        };
        entry.set_text("abc").unwrap();
        check("set_text abc", &mut sweep);
        entry.set_text("abc").unwrap();
        check("set_text abc again", &mut sweep);
        editable.insert_text(0, "").unwrap();
        check("insert empty at 0", &mut sweep);
        editable.insert_text(99, "d").unwrap();
        check("insert d at 99", &mut sweep);
        editable.delete_text(1, Some(1)).unwrap();
        check("delete 1 1", &mut sweep);
        editable.delete_text(9, Some(12)).unwrap();
        check("delete 9 12", &mut sweep);
        editable.delete_text(3, None).unwrap();
        check("delete 3 to end", &mut sweep);
        entry.set_max_length(1).unwrap();
        check("max_length 1", &mut sweep);
        editable.insert_text(1, "x").unwrap();
        check("insert x when full", &mut sweep);
        entry.set_max_length(0).unwrap();
        check("max_length 0", &mut sweep);
        entry.set_text("").unwrap();
        check("set_text empty", &mut sweep);
        entry.set_text("").unwrap();
        check("set_text empty again", &mut sweep);
        assert!(editable.set_text_changed_blocked(handler, true));
        entry.set_text("q").unwrap();
        check("set_text q handler blocked", &mut sweep);
        assert!(editable.set_text_changed_blocked(handler, false));
        buffer.emit_inserted_text(0, "Z", 1).unwrap();
        check("buffer emit_inserted_text", &mut sweep);
        buffer.emit_deleted_text(0, 1);
        check("buffer emit_deleted_text", &mut sweep);
        assert!(editable.disconnect_text_changed(handler));
        assert!(editable.disconnect_text_changed(after));
        entry.set_text("r").unwrap();
        check("set_text r no handlers", &mut sweep);
        let sink = log.clone();
        editable.connect_text_changed(move |_| sink.push("handler"));
        entry.widget().destroy();
        log.take();
        buffer.set_text("zz").unwrap();
        let got = format!("{}|{}", buffer.text(), log.take());
        let want = table.want("changed|destroyed buffer set_text zz");
        sweep.check(
            "destroyed buffer set_text zz",
            "destroyed",
            got.as_str(),
            want,
        );
        sweep.finish();
    });
}
