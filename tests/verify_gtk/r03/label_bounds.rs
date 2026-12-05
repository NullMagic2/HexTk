//! Module: hex_toolkit.tests.verify_gtk.r03.label_bounds
//! Purpose: Sweep GtkLabel members at their edges against GTK 3.24 (every enum value, repeated
//! writes, empty labels, invalid markup), class handlers for edge emissions, the write-only
//! "pattern" property and the label and entry populate-popup class handlers.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/label_bounds.c (probes/label_bounds.out).
//! Members run on a fresh logging label (LabelClass that chains to the defaults; activate_link
//! only logs, so no URI is opened) unrealized and mapped, printing value|notify names.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_entry_vfuncs::movement_step;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{Entry, EntryClass, EntryMovementStep};
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::progress_bar::ProgressBarEllipsize;
use hex_toolkit::text_attributes::TextAttributeKey;
use hex_toolkit::widget::{
    Label, LabelAction, LabelClass, LabelClassError, LabelJustification, LabelLayout,
    LabelPropertyValue, LabelSelectionAction, LabelWrapMode,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/label_bounds.out");
const SETTLE: Duration = Duration::from_millis(20);
/// Terminal destroy: a destroyed label refuses the pattern write (no underline, empty text);
/// GTK's disposed label applies it. Action class handlers still run in both (gtk-k03).
const DESTROYED_ROWS: [(&str, &str); 1] = [("pattern", "none none none |[]")];
/// GTK warns here only because a never-shown label has no screen for its clipboard; the copy
/// class handler itself runs, as in HexTk.
const SCREENLESS_ROWS: [(&str, &str); 1] = [("unrealized", "vfunc copy selectable")];

type Log = Rc<RefCell<Vec<String>>>;

struct LabelLog(Log);

impl LabelClass for LabelLog {
    fn activate_link(&self, _label: &Label, uri: &str) -> Result<bool, LabelClassError> {
        self.0.borrow_mut().push(format!("activate_link [{uri}]"));
        Ok(true)
    }

    fn copy_clipboard(&self, label: &Label) -> Result<(), LabelClassError> {
        self.0.borrow_mut().push("copy_clipboard".to_owned());
        label.copy_clipboard_default()
    }

    fn move_cursor(
        &self,
        label: &Label,
        action: LabelSelectionAction,
    ) -> Result<(), LabelClassError> {
        if let LabelSelectionAction::Cursor {
            step,
            count,
            extend,
        } = action
        {
            let (step, extend) = (movement_step(step), i32::from(extend));
            self.0
                .borrow_mut()
                .push(format!("move_cursor {step} {count} {extend}"));
        }
        Ok(label.selection_action(action)?)
    }

    fn populate_popup(&self, _label: &Label, _menu: &Menu) -> Result<(), LabelClassError> {
        self.0.borrow_mut().push("populate_popup".to_owned());
        Ok(())
    }
}

fn sized(value: i32) -> &'static str {
    if value > 0 { "sized" } else { "empty" }
}

fn layout_text(layout: &LabelLayout) -> String {
    match layout {
        LabelLayout::Shaped(layout) => layout.text().to_owned(),
        LabelLayout::Itemized(layout) => layout.text().to_owned(),
    }
}

/// The underline runs of the label's effective attributes, as the probe reads the layout's.
fn underlines(label: &Label) -> String {
    let runs: Vec<String> = label
        .snapshot()
        .effective_attributes()
        .map(|list| {
            list.entries()
                .iter()
                .filter(|entry| entry.style.is_set(TextAttributeKey::Underline))
                .map(|entry| format!("{}-{}", entry.start_byte, entry.end_byte))
                .collect()
        })
        .unwrap_or_default();
    if runs.is_empty() {
        "none".to_owned()
    } else {
        runs.join(",")
    }
}

fn pattern(label: &Label, value: Option<&str>) {
    let _ = label.set_property(
        "pattern",
        LabelPropertyValue::Pattern(value.map(str::to_owned)),
    );
}

fn digits<T: Copy>(values: &[T], set: impl Fn(T), get: impl Fn() -> i32) -> String {
    values
        .iter()
        .map(|value| {
            set(*value);
            get().to_string()
        })
        .collect()
}

type Member = fn(&Label, &Log, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    use LabelJustification as J;
    use LabelWrapMode as W;
    use ProgressBarEllipsize as E;
    vec![
        ("ellipsize", |l, _, _| {
            let modes = [E::None, E::Start, E::Middle, E::End];
            let out = digits(
                &modes,
                |m| {
                    let _ = l.set_ellipsize(m);
                },
                || l.ellipsize() as i32,
            );
            let _ = l.set_ellipsize(E::End);
            out
        }),
        ("justify", |l, _, _| {
            let values = [J::Left, J::Right, J::Center, J::Fill];
            let out = digits(
                &values,
                |v| {
                    let _ = l.set_justify(v);
                },
                || l.justify() as i32,
            );
            let _ = l.set_justify(J::Fill);
            out
        }),
        ("set_label", |l, _, _| {
            let _ = l.set_label("");
            let a = format!("[{}]", l.label());
            let _ = l.set_label("");
            let b = format!("[{}]", l.label());
            let _ = l.set_label("x");
            let _ = l.set_label("x");
            format!("{a} {b} {}", l.text())
        }),
        ("line_wrap", |l, _, _| {
            let _ = l.set_line_wrap(true);
            let _ = l.set_line_wrap(true);
            u8::from(l.line_wrap()).to_string()
        }),
        ("line_wrap_mode", |l, _, _| {
            let modes = [W::Word, W::Character, W::WordCharacter];
            let out = digits(
                &modes,
                |m| {
                    let _ = l.set_line_wrap_mode(m);
                },
                || l.line_wrap_mode() as i32,
            );
            let _ = l.set_line_wrap_mode(W::WordCharacter);
            out
        }),
        ("single_line_mode", |l, _, _| {
            let _ = l.set_single_line_mode(true);
            let _ = l.set_single_line_mode(true);
            u8::from(l.single_line_mode()).to_string()
        }),
        ("track_visited_links", |l, _, _| {
            let _ = l.set_track_visited_links(false);
            let _ = l.set_track_visited_links(false);
            u8::from(l.track_visited_links()).to_string()
        }),
        ("use_markup", |l, _, notes| {
            let _ = l.set_label("<b>x");
            notes.take();
            let refused = l.set_use_markup(true).is_err() | l.set_use_markup(true).is_err();
            let refused = refused || l.take_markup_error().is_some();
            let prefix = if refused { "refused " } else { "" };
            format!(
                "{prefix}{} [{}] [{}]",
                u8::from(l.use_markup()),
                l.text(),
                l.label()
            )
        }),
        ("use_underline", |l, _, notes| {
            let _ = l.set_text_with_mnemonic("_ab");
            notes.take();
            let _ = l.set_use_underline(false);
            let _ = l.set_use_underline(false);
            format!("{} {} {}", u8::from(l.use_underline()), l.text(), l.label())
        }),
        ("attributes", |l, _, _| {
            let before = if l.attributes().is_some() {
                "set"
            } else {
                "null"
            };
            let _ = l.set_markup("<b>x</b>");
            let after = if l.attributes().is_some() {
                "set"
            } else {
                "null"
            };
            format!("{before} {after}")
        }),
        ("selectable", |l, _, _| {
            let _ = l.set_selectable(true);
            let _ = l.set_selectable(true);
            u8::from(l.selectable()).to_string()
        }),
        ("layout", |l, _, notes| {
            let _ = l.set_label("");
            notes.take();
            let text = l
                .get_layout()
                .map_or("error".to_owned(), |l| layout_text(&l));
            let (x, y) = l.get_layout_offsets().unwrap_or((-7, -7));
            format!("[{text}] {} {}", sized(x), sized(y))
        }),
        ("pattern", |l, _, notes| {
            let _ = l.set_label("abcd");
            notes.take();
            pattern(l, Some("_ _"));
            let a = underlines(l);
            pattern(l, Some("_ _"));
            pattern(l, Some("_____"));
            let b = underlines(l);
            pattern(l, None);
            format!("{a} {b} {} {}", underlines(l), l.label())
        }),
    ]
}

fn vfunc_row(label: &Label, log: &Log, notes: &Notes, name: &str) -> String {
    let _ = label.set_label("ab cd");
    if name.contains("selectable") {
        let _ = label.set_selectable(true);
    }
    notes.take();
    log.borrow_mut().clear();
    let cursor = |step, count, extend| {
        let action = LabelSelectionAction::Cursor {
            step,
            count,
            extend,
        };
        drop(label.emit_label_action(LabelAction::MoveCursor(action)));
    };
    if name.contains("empty uri") {
        let _ = label.activate_link("");
    } else if name.contains("copy") {
        let _ = label.emit_label_action(LabelAction::CopyClipboard);
    } else if name.contains("move zero") {
        cursor(EntryMovementStep::Words, 0, false);
    } else if name.contains("move far") {
        cursor(EntryMovementStep::LogicalPositions, 100, true);
    } else if name.contains("popup") {
        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        let _ = label.emit_label_action(LabelAction::PopulatePopup(menu));
    }
    let (selected, start, end) = label
        .selection_bounds()
        .map_or((0, 0, 0), |range| (1, range.start, range.end));
    format!("[{}] {selected} {start} {end}", log.borrow().join(","))
}

const VFUNC_ROWS: [&str; 8] = [
    "vfunc empty uri",
    "vfunc copy plain",
    "vfunc copy selectable",
    "vfunc move zero plain",
    "vfunc move zero selectable",
    "vfunc move far selectable",
    "vfunc popup plain",
    "vfunc popup selectable",
];

fn sweep(title: &'static str, names: &'static [&'static str], phases: &'static [Phase]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        let members = members();
        for &phase in phases {
            for name in names {
                let log: Log = Rc::default();
                let label = Label::with_class("", Rc::new(LabelLog(log.clone())), None);
                let _placed = scene.place(&OwnedWidget::new(label.clone()), phase);
                scene.settle_for(SETTLE);
                let notes = Notes::watch(&label.widget());
                let value = match members.iter().find(|(m, _)| m == name) {
                    Some((_, run)) => run(&label, &log, &notes),
                    None => vfunc_row(&label, &log, &notes, name),
                };
                let got = format!("{value}|{}", notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| m == name) {
                        want = (*row).to_owned();
                    }
                }
                if SCREENLESS_ROWS.contains(&(phase.label(), *name)) {
                    want = want.trim_start_matches("refused ").to_owned();
                }
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

const LIVE: [Phase; 2] = [Phase::Unrealized, Phase::Mapped];

#[test]
fn label_enum_and_flag_setters_take_every_value_and_repeated_writes_like_gtk() {
    sweep(
        "label enum and flag edges",
        &[
            "ellipsize",
            "justify",
            "line_wrap",
            "line_wrap_mode",
            "single_line_mode",
            "track_visited_links",
            "selectable",
        ],
        &LIVE,
    );
}

#[test]
fn label_text_markup_underline_and_layout_reads_take_empty_and_invalid_text_like_gtk() {
    sweep(
        "label text edges",
        &[
            "set_label",
            "use_markup",
            "use_underline",
            "attributes",
            "layout",
        ],
        &LIVE,
    );
}

#[test]
fn label_write_only_pattern_underlines_without_notify_and_ends_with_destroy() {
    sweep(
        "label pattern",
        &["pattern"],
        &[Phase::Unrealized, Phase::Mapped, Phase::Destroyed],
    );
}

#[test]
fn label_class_handlers_take_empty_uris_unselectable_text_and_extreme_counts_like_gtk() {
    sweep("label class handler edges", &VFUNC_ROWS, &LIVE);
}

#[test]
fn label_populate_popup_class_handler_runs_for_direct_emissions_until_destroy() {
    sweep(
        "label populate_popup",
        &["vfunc popup selectable"],
        &[Phase::Destroyed],
    );
}

struct EntryPopupLog(Log);

impl EntryClass for EntryPopupLog {
    fn populate_popup(&self, _entry: &Entry, _popup: &OwnedWidget) {
        self.0.borrow_mut().push("populate_popup".to_owned());
    }
}

/// Terminal destroy: a destroyed entry refuses the emission (the menu is live); GTK's disposed
/// entry still runs its class handler.
const ENTRY_DESTROYED_ROW: &str = "[]|-";

#[test]
fn entry_populate_popup_class_handler_runs_for_direct_emissions_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry populate_popup");
        let rows = [
            (Phase::Unrealized, "popup"),
            (Phase::Unrealized, "popup read-only"),
            (Phase::Mapped, "popup"),
            (Phase::Mapped, "popup read-only"),
            (Phase::Destroyed, "popup"),
        ];
        for (phase, name) in rows {
            let entry = Entry::new_lazy().unwrap();
            let log: Log = Rc::default();
            entry.set_class(Some(Rc::new(EntryPopupLog(log.clone()))));
            if name.contains("read-only") {
                entry.editable().set_editable(false);
            }
            let _placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
            scene.settle_for(SETTLE);
            let menu = Menu::new(&MenuEnvironment::default()).unwrap();
            let _ = entry.emit_populate_popup(&OwnedWidget::new(menu));
            let got = format!("[{}]|-", log.borrow().join(","));
            let want = if phase == Phase::Destroyed {
                ENTRY_DESTROYED_ROW
            } else {
                table.want(&format!("{}|entry {name}", phase.label()))
            };
            sweep.check(name, phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}
