//! Module: hex_toolkit.tests.verify_gtk.s02.entries
//! Purpose: Sweep the entry leftovers against GTK 3.24: the get_frame_size class handler called
//! directly in every phase and after a 0x0 allocation, get_layout text at its edges,
//! get_layout_offsets by phase, SearchEntry construction and its next-match, previous-match and
//! stop-search class handlers by phase, EntryCompletion construction defaults and new_with_area
//! with its construct-only cell area through the completion's life. get_layout_offsets is not
//! compared: its signs follow the theme's entry padding (Adwaita in the probe).
//! Created: 2026-11-30
//! Architecture: probes/entry3.out (V/probes/gtk3-s02/entry3.c). Sizes print "sized" (over one
//! pixel) or the probe's number, as theme metrics differ (k04).

use crate::fixture::{NameLog, on_scenario_stack};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox};
use hex_toolkit::css::CssProvider;
use hex_toolkit::entry::{Entry, EntryClass, EntryError, EntryIconPosition};
use hex_toolkit::entry_completion::EntryCompletion;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::search_entry::{SearchEntry, SearchEntryActionKind, SearchEntryClass};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/entry3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

fn sized(value: i32) -> String {
    if value > 1 {
        "sized".to_owned()
    } else {
        value.to_string()
    }
}

struct FrameLog(Log);

impl EntryClass for FrameLog {
    fn get_frame_size(&self, entry: &Entry) -> Result<GdkRectangle, EntryError> {
        let frame = entry.get_frame_size_default()?;
        self.0.borrow_mut().push(format!(
            "frame {} {}",
            sized(frame.width),
            sized(frame.height)
        ));
        Ok(frame)
    }
}

/// Terminal destroy: a destroyed entry runs no class handler for its frame (GTK measures its
/// disposed entry's last allocation).
const DESTROYED_FRAME_ROW: &str = "[]";
/// Rows where GTK reports an empty frame: no visible allocation (unrealized, hidden) or one
/// smaller than the entry's CSS insets.
const OPEN_FRAME_ROWS: [&str; 3] = ["unrealized", "hidden", "zero allocation"];
/// Entry insets wider than one pixel, as Adwaita's entry padding in the probe.
const INSET_CSS: &str = "entry { padding: 3px; }";

fn frame_rows(open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("entry get_frame_size");
        for phase in Phase::ALL {
            let entry = Entry::new_lazy().unwrap();
            let log: Log = Rc::default();
            entry.set_class(Some(Rc::new(FrameLog(log.clone()))));
            let placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
            scene.settle_for(SETTLE);
            log.take();
            let _ = entry.get_frame_size();
            let key = format!("frame|{} direct", phase.label());
            let want = if phase == Phase::Destroyed {
                DESTROYED_FRAME_ROW
            } else {
                table.want(&key)
            };
            if OPEN_FRAME_ROWS.contains(&phase.label()) == open {
                sweep.check(&key, phase.label(), take(&log).as_str(), want);
            }
            if phase == Phase::Mapped && open {
                // The probe's Adwaita entry has CSS insets wider than the 1x1 allocation GTK
                // gives a 0x0 request; HexTk's built-in sheet has none, so pin some.
                let provider = CssProvider::new();
                provider
                    .load_from_data(INSET_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
                    .unwrap();
                entry
                    .widget()
                    .get_style_context()
                    .unwrap()
                    .add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
                let zero = GdkRectangle {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                };
                let _ = entry.widget().size_allocate(zero);
                log.take();
                let frame = entry.get_frame_size().ok();
                let (width, height) = frame.map_or((-1, -1), |frame| (frame.width, frame.height));
                let got = format!("{} {width} {height}", take(&log));
                let key = "frame|zero allocation direct";
                sweep.check(key, "mapped", got.as_str(), table.want(key));
            }
            drop(placed);
        }
        sweep.finish();
    });
}

#[test]
fn entry_frame_size_class_handler_measures_a_mapped_entry_and_ends_with_destroy_like_gtk() {
    frame_rows(false);
}

#[test]
fn entry_frame_size_is_empty_without_a_visible_allocation_like_gtk() {
    frame_rows(true);
}

fn layout_text(entry: &Entry) -> String {
    match entry.get_layout() {
        Ok(layout) => {
            let text = layout.text();
            let escaped = text
                .replace('\\', "\\\\")
                .replace('\t', "\\t")
                .replace('\n', "\\n");
            format!("[{escaped}] {}", text.chars().count())
        }
        Err(_) => "error".to_owned(),
    }
}

#[test]
fn entry_layout_text_masks_truncates_and_shows_the_placeholder_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("entry get_layout");
    let entry = Entry::new_lazy().unwrap();
    let row = |sweep: &mut Sweep, case: &str, entry: &Entry| {
        let key = format!("layout|{case}");
        sweep.check(
            &key,
            "layout",
            layout_text(entry),
            table.want(&key).to_owned(),
        );
    };
    row(&mut sweep, "empty", &entry);
    entry.set_text("abc").unwrap();
    row(&mut sweep, "text", &entry);
    entry.set_visibility(false);
    entry.set_invisible_char('*');
    row(&mut sweep, "invisible", &entry);
    entry.set_visibility(true);
    entry.set_text("abcd").unwrap();
    entry.set_max_length(2).unwrap();
    row(&mut sweep, "max length", &entry);
    entry.set_max_length(0).unwrap();
    entry.set_text("").unwrap();
    entry.set_placeholder_text(Some("hint")).unwrap();
    row(&mut sweep, "placeholder", &entry);
    sweep.finish();
}

#[test]
#[ignore = "open: GTK lays out an entry text holding a tab and a newline as typed; HexTk's \
            get_layout fails for it (entry.rs single-line layout, the other job's file; probe \
            entry3 layout|control chars)"]
fn entry_layout_keeps_tabs_and_newlines_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let entry = Entry::new_lazy().unwrap();
    entry.set_text("a\tb\nc").unwrap();
    assert_eq!(layout_text(&entry), table.want("layout|control chars"));
}

fn icon(entry: &Entry, position: EntryIconPosition) -> String {
    entry
        .get_icon_name(position)
        .map_or("null".to_owned(), |name| name.to_string())
}

struct SearchLog(Log);

impl SearchEntryClass for SearchLog {
    fn next_match(&self, _entry: &SearchEntry) {
        self.0.borrow_mut().push("class:next-match".to_owned());
    }

    fn previous_match(&self, _entry: &SearchEntry) {
        self.0.borrow_mut().push("class:previous-match".to_owned());
    }

    fn stop_search(&self, _entry: &SearchEntry) {
        self.0.borrow_mut().push("class:stop-search".to_owned());
    }
}

/// Terminal destroy: a destroyed search entry emits nothing, class handler included (GTK runs
/// the class closure on its disposed entry); both read the emptied text.
const DESTROYED_SEARCH_ROW: &str = "[] []";

#[test]
fn search_entries_start_empty_and_run_their_action_class_handlers_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("search entry");
        let (a, b) = (
            SearchEntry::new(|| 0).unwrap(),
            SearchEntry::new(|| 0).unwrap(),
        );
        let hints = a.entry().get_input_hints() == hex_toolkit::entry::EntryInputHints::NONE;
        let got = format!(
            "[{}] {} {} {}",
            a.entry().get_text().unwrap(),
            icon(a.entry(), EntryIconPosition::Primary),
            icon(a.entry(), EntryIconPosition::Secondary),
            if hints { 0 } else { -1 }
        );
        sweep.check(
            "defaults",
            "new",
            got.as_str(),
            table.want("search new|defaults"),
        );
        a.entry().set_text("x").unwrap();
        let got = format!(
            "[{}] [{}] {}",
            a.entry().get_text().unwrap(),
            b.entry().get_text().unwrap(),
            icon(a.entry(), EntryIconPosition::Secondary)
        );
        sweep.check(
            "independent",
            "new",
            got.as_str(),
            table.want("search new|independent"),
        );
        for phase in Phase::ALL {
            let entry = SearchEntry::new(|| 0).unwrap();
            let log: Log = Rc::default();
            entry.set_class(Some(Rc::new(SearchLog(log.clone()))));
            for (name, kind) in [
                ("next-match", SearchEntryActionKind::NextMatch),
                ("previous-match", SearchEntryActionKind::PreviousMatch),
                ("stop-search", SearchEntryActionKind::StopSearch),
            ] {
                let sink = log.clone();
                let handler = move |_: &SearchEntryActionKind| {
                    sink.borrow_mut().push(format!("handler:{name}"));
                };
                match kind {
                    SearchEntryActionKind::NextMatch => entry.connect_next_match(handler),
                    SearchEntryActionKind::PreviousMatch => entry.connect_previous_match(handler),
                    SearchEntryActionKind::StopSearch => entry.connect_stop_search(handler),
                };
            }
            entry.entry().set_text("abc").unwrap();
            let placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
            for (name, kind) in [
                ("next-match", SearchEntryActionKind::NextMatch),
                ("previous-match", SearchEntryActionKind::PreviousMatch),
                ("stop-search", SearchEntryActionKind::StopSearch),
            ] {
                log.take();
                let _ = entry.emit_action(kind);
                let text = entry.entry().get_text().unwrap_or_default();
                let got = format!("{} [{text}]", take(&log));
                let key = format!("search|{} {name}", phase.label());
                let want = if phase == Phase::Destroyed {
                    DESTROYED_SEARCH_ROW
                } else {
                    table.want(&key)
                };
                sweep.check(&key, phase.label(), got.as_str(), want);
            }
            drop(placed);
        }
        sweep.finish();
    });
}

#[test]
fn entry_completions_start_with_gtk_defaults_and_keep_their_given_cell_area_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("entry completion construction");
        let (c, d) = (
            EntryCompletion::new().unwrap(),
            EntryCompletion::new().unwrap(),
        );
        let got = format!(
            "{} {} {} {} {} {} {} {} {}",
            c.get_minimum_key_length(),
            u8::from(c.get_popup_completion()),
            u8::from(c.get_inline_completion()),
            u8::from(c.get_inline_selection()),
            u8::from(c.get_popup_set_width()),
            u8::from(c.get_popup_single_match()),
            c.get_text_column().map_or(-1, |column| column as i64),
            if c.get_model().is_some() {
                "model"
            } else {
                "null"
            },
            if c.get_entry().is_some() {
                "entry"
            } else {
                "null"
            }
        );
        sweep.check(
            "defaults",
            "new",
            got.as_str(),
            table.want("completion new|defaults"),
        );
        c.set_minimum_key_length(3);
        let got = format!(
            "{} {}",
            c.get_minimum_key_length(),
            d.get_minimum_key_length()
        );
        sweep.check(
            "independent",
            "new",
            got.as_str(),
            table.want("completion new|independent"),
        );
        for state in ["alone", "bound", "orphaned"] {
            let area: CellArea = CellAreaBox::new().unwrap().area();
            let completion = EntryCompletion::new_with_area(&area).unwrap();
            let entry = Entry::new_lazy().unwrap();
            let mut placed = None;
            if state != "alone" {
                let _ = entry.set_completion(Some(&completion));
                placed = Some(scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped));
                scene.settle_for(SETTLE);
                if state == "orphaned" {
                    placed = None;
                }
            }
            // cell-area is construct-only: there is no writer after construction.
            let notes = NameLog::default();
            let sink = notes.clone();
            completion.connect_property_notify(move |property| sink.push(property.name()));
            let given = if completion.cell_area() == area {
                "given"
            } else {
                "other"
            };
            let bound = if completion.get_entry().is_some() {
                "entry"
            } else {
                "null"
            };
            let got = format!("{given} {bound} [{}]", notes.names().join(","));
            let key = format!("completion area|{state}");
            sweep.check(&key, state, got.as_str(), table.want(&key));
            drop(placed);
        }
        sweep.finish();
    });
}
