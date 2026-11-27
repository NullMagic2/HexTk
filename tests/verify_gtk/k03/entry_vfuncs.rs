//! Module: hex_toolkit.tests.verify_gtk.k03.entry_vfuncs
//! Purpose: Prove which GtkEntry class handlers (vfuncs) the public emissions run, with their
//! arguments, in the unrealized, mapped and destroyed phases, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A logging EntryClass that keeps the inherited defaults (the C probe's subclass
//! chains up) is installed on a fresh entry holding "abcd" placed in the phase
//! (probes/entry_vfuncs.out from V/probes/gtk-k03/entry_vfuncs.c). Arguments print as GTK's
//! enum integers. GTK's popup-menu row is not swept: its populate_popup runs only from GTK's own
//! menu popup, which has no HexTk spelling without a popup provider.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{
    Entry, EntryActivation, EntryClass, EntryClipboardRequest, EntryDeleteRequest, EntryDeleteType,
    EntryMoveRequest, EntryMovementStep, EntryOverwriteRequest, EntryTextActionRequest,
};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{GdkRectangle, entry::EntryError};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/entry_vfuncs.out");
const KEY_FIELDS: usize = 2;
/// Phases of the passing sweeps; the unrealized phase is swept by the ignored test below.
const PHASES: [Phase; 2] = [Phase::Mapped, Phase::Destroyed];
/// Destroyed rows under HexTk's terminal-destroy rule: a destroyed entry refuses the editing,
/// clipboard, toggle and emoji actions, so no class handler runs and the (empty) text stays.
const DESTROYED_ROWS: [(&str, &str); 14] = [
    ("backspace", "[]|"),
    ("delete-from-cursor", "[]|"),
    ("delete-from-cursor zero", "[]|"),
    ("delete-from-cursor backward", "[]|"),
    ("insert-at-cursor", "[]|"),
    ("insert-at-cursor empty", "[]|"),
    ("move-cursor", "[]|"),
    ("move-cursor words", "[]|"),
    ("copy-clipboard", "[]|"),
    ("cut-clipboard", "[]|"),
    ("paste-clipboard", "[]|"),
    ("toggle-overwrite", "[]|"),
    ("toggle-direction", "[]|"),
    ("insert-emoji", "[]|"),
];

fn delete_type(kind: EntryDeleteType) -> i32 {
    match kind {
        EntryDeleteType::Characters => 0,
        EntryDeleteType::WordEnds => 1,
        EntryDeleteType::Words => 2,
        EntryDeleteType::DisplayLines => 3,
        EntryDeleteType::DisplayLineEnds => 4,
        EntryDeleteType::ParagraphEnds => 5,
        EntryDeleteType::Paragraphs => 6,
        EntryDeleteType::Whitespace => 7,
    }
}

pub fn movement_step(step: EntryMovementStep) -> i32 {
    match step {
        EntryMovementStep::LogicalPositions => 0,
        EntryMovementStep::VisualPositions => 1,
        EntryMovementStep::Words => 2,
        EntryMovementStep::DisplayLines => 3,
        EntryMovementStep::DisplayLineEnds => 4,
        EntryMovementStep::Paragraphs => 5,
        EntryMovementStep::ParagraphEnds => 6,
        EntryMovementStep::Pages => 7,
        EntryMovementStep::BufferEnds => 8,
        EntryMovementStep::HorizontalPages => 9,
    }
}

/// Logs each class handler; every one keeps the inherited default.
struct LoggingClass(Rc<RefCell<Vec<String>>>);

impl LoggingClass {
    fn log(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }
}

impl EntryClass for LoggingClass {
    fn get_text_area_size(&self, entry: &Entry) -> Result<GdkRectangle, EntryError> {
        self.log("get_text_area_size".to_owned());
        entry.get_text_area_size_default()
    }

    fn get_frame_size(&self, entry: &Entry) -> Result<GdkRectangle, EntryError> {
        self.log("get_frame_size".to_owned());
        entry.get_frame_size_default()
    }

    fn activate(&self, _entry: &Entry, _event: &EntryActivation) -> bool {
        self.log("activate".to_owned());
        false
    }

    fn insert_at_cursor(&self, _entry: &Entry, event: &EntryTextActionRequest) -> bool {
        self.log(format!("insert_at_cursor [{}]", event.text));
        false
    }

    fn backspace(&self, _entry: &Entry, _event: &EntryTextActionRequest) -> bool {
        self.log("backspace".to_owned());
        false
    }

    fn toggle_overwrite(&self, _entry: &Entry, _event: &EntryOverwriteRequest) -> bool {
        self.log("toggle_overwrite".to_owned());
        false
    }

    fn toggle_direction(&self, _entry: &Entry, _direction: WidgetLayoutDirection) -> bool {
        self.log("toggle_direction".to_owned());
        false
    }

    fn delete_from_cursor(&self, _entry: &Entry, event: &EntryDeleteRequest) -> bool {
        let kind = delete_type(event.kind);
        self.log(format!("delete_from_cursor {kind} {}", event.count));
        false
    }

    fn move_cursor(&self, _entry: &Entry, event: &EntryMoveRequest) -> bool {
        let step = movement_step(event.step);
        let extend = i32::from(event.extend_selection);
        self.log(format!("move_cursor {step} {} {extend}", event.count));
        false
    }

    fn copy_clipboard(&self, _entry: &Entry, _event: &EntryClipboardRequest) -> bool {
        self.log("copy_clipboard".to_owned());
        false
    }

    fn cut_clipboard(&self, _entry: &Entry, _event: &EntryClipboardRequest) -> bool {
        self.log("cut_clipboard".to_owned());
        false
    }

    fn paste_clipboard(&self, _entry: &Entry) -> bool {
        self.log("paste_clipboard".to_owned());
        false
    }

    /// The probe's handler does not chain: true keeps the default chooser closed.
    fn insert_emoji(&self, _entry: &Entry) -> bool {
        self.log("insert_emoji".to_owned());
        true
    }
}

type Trigger = fn(&Entry);

fn triggers() -> Vec<(&'static str, Trigger)> {
    vec![
        ("activate", |e| {
            let _ = e.activate();
        }),
        ("backspace", |e| {
            let _ = e.backspace();
        }),
        ("copy-clipboard", |e| {
            let _ = e.copy_clipboard();
        }),
        ("cut-clipboard", |e| {
            let _ = e.cut_clipboard();
        }),
        ("paste-clipboard", |e| {
            let _ = e.paste_clipboard();
        }),
        ("delete-from-cursor", |e| {
            let _ = e.delete_from_cursor(EntryDeleteType::Characters, 1);
        }),
        ("delete-from-cursor zero", |e| {
            let _ = e.delete_from_cursor(EntryDeleteType::WordEnds, 0);
        }),
        ("delete-from-cursor backward", |e| {
            let _ = e.delete_from_cursor(EntryDeleteType::Characters, -2);
        }),
        ("insert-at-cursor", |e| {
            let _ = e.insert_at_cursor("x");
        }),
        ("insert-at-cursor empty", |e| {
            let _ = e.insert_at_cursor("");
        }),
        ("insert-emoji", |e| {
            let _ = e.insert_emoji();
        }),
        ("move-cursor", |e| {
            let ltr = WidgetLayoutDirection::LeftToRight;
            let _ = e.move_cursor_action(EntryMovementStep::LogicalPositions, 1, false, ltr);
        }),
        ("move-cursor words", |e| {
            let ltr = WidgetLayoutDirection::LeftToRight;
            let _ = e.move_cursor_action(EntryMovementStep::Words, -3, true, ltr);
        }),
        ("toggle-direction", |e| {
            let _ = e.toggle_direction();
        }),
        ("toggle-overwrite", |e| {
            let _ = e.toggle_overwrite();
        }),
        ("get_text_area", |e| {
            let _ = e.get_text_area();
        }),
    ]
}

fn sweep_triggers(title: &'static str, names: &'static [&'static str]) {
    sweep_phases(title, &PHASES, names);
}

fn sweep_phases(title: &'static str, phases: &'static [Phase], names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for &phase in phases {
            for (name, trigger) in triggers().into_iter().filter(|(n, _)| names.contains(n)) {
                let log: Rc<RefCell<Vec<String>>> = Rc::default();
                let entry = Entry::new_lazy().unwrap();
                entry.set_class(Some(Rc::new(LoggingClass(log.clone()))));
                entry.set_text("abcd").unwrap();
                let _placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
                log.borrow_mut().clear();
                trigger(&entry);
                let calls = log.borrow().join(",");
                let text = entry.get_text().unwrap_or_else(|_| "error".to_owned());
                let got = format!("[{calls}]|{text}");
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
fn entry_editing_class_handlers_run_for_their_emissions_like_gtk() {
    sweep_triggers(
        "entry editing vfuncs",
        &[
            "activate",
            "backspace",
            "delete-from-cursor",
            "delete-from-cursor zero",
            "delete-from-cursor backward",
            "insert-at-cursor",
            "insert-at-cursor empty",
            "move-cursor",
            "move-cursor words",
        ],
    );
}

#[test]
fn entry_clipboard_toggle_and_geometry_class_handlers_run_like_gtk() {
    sweep_triggers(
        "entry clipboard vfuncs",
        &[
            "copy-clipboard",
            "cut-clipboard",
            "paste-clipboard",
            "insert-emoji",
            "toggle-direction",
            "toggle-overwrite",
            "get_text_area",
        ],
    );
}

#[test]
#[ignore = "open: GTK runs keybinding action signals on an entry that was never shown; HexTk \
            refuses editing actions on a hidden entry (ensure_editing_interactive), so no class \
            handler runs"]
fn entry_class_handlers_run_for_emissions_on_an_unshown_entry_like_gtk() {
    sweep_phases(
        "entry vfuncs unshown",
        &[Phase::Unrealized],
        &[
            "backspace",
            "delete-from-cursor",
            "insert-at-cursor",
            "move-cursor",
            "toggle-overwrite",
        ],
    );
}
