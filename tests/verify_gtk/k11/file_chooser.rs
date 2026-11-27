//! Module: hex_toolkit.tests.verify_gtk.k11.file_chooser
//! Purpose: Sweep the GtkFileChooser interface on GtkFileChooserWidget in every lifecycle phase:
//! property setters with their notifies (equal writes included), filters, selection, folder
//! changes, the save name, shortcuts and choices.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/fc.out (V/probes/gtk-k11/fc.c). Each row builds a fresh
//! OPEN (or SAVE) chooser with the fixture's explicit desktop places, loads ~/Documents, places it
//! in the phase, runs one member and prints values and notifies as the probe does. GTK's disposed
//! chooser acts or crashes; terminal destroy refuses every write, keeps its state and is silent.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k11_support::{Fixture, KEY_FIELDS, Stage, file_uri, system_mime};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::context::TaskId;
use hex_toolkit::file_chooser::{
    FileChooser, FileChooserAction, FileChooserPropertyValue, FileChooserWidget, FileLocation,
};
use hex_toolkit::file_filter::FileFilter;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/fc.out");
pub const MEMBERS: [&str; 38] = [
    "defaults",
    "current_folder",
    "set_action save",
    "set_action save multiple",
    "set_select_multiple",
    "set_select_multiple save",
    "set_show_hidden",
    "set_local_only",
    "set_create_folders",
    "set_do_overwrite_confirmation",
    "set_preview_widget_active",
    "set_use_preview_label",
    "set_preview_widget",
    "set_extra_widget",
    "filters",
    "select_filename",
    "select_uri",
    "select_file missing",
    "select_filename other folder",
    "unselect_filename",
    "unselect_uri",
    "select_all single",
    "select_all multiple",
    "set_filename",
    "set_uri",
    "current_name open",
    "current_name save",
    "shortcuts",
    "choices",
    "set_current_folder",
    "set_current_folder missing",
    "set_current_folder_uri",
    "set_current_folder_file",
    "preview",
    "get_files empty",
    "save name",
    "save select_filename",
    "save defaults",
];
/// set_select_multiple(TRUE) on a saving chooser: GTK warns, keeps FALSE and g_object_set still
/// notifies; HexTk refuses the misuse (WrongAction) and stays silent.
const MISUSE_ROWS: [(&str, &str); 1] = [("set_select_multiple save", "false []")];
/// GTK sets the save entry's folder only on a folder change (no file after OPEN to SAVE); HexTk
/// resolves the name in the shown folder. Only the name field is compared (a question).
const SWITCHED_SAVE_ROW: &str = "current_name save";
/// Terminal destroy: every write is refused, the state and the selection stay, nothing is
/// emitted. GTK's disposed chooser acts (or crashes) on these rows.
const DESTROYED_ROWS: [(&str, &str); 30] = [
    ("set_action save", "0 [] []"),
    ("set_action save multiple", "0 false []"),
    ("set_select_multiple", "false [] []"),
    ("set_select_multiple save", "false []"),
    ("set_show_hidden", "false [] []"),
    ("set_local_only", "true [] []"),
    ("set_create_folders", "true [] []"),
    ("set_do_overwrite_confirmation", "false [] []"),
    ("set_preview_widget_active", "true [] []"),
    ("set_use_preview_label", "true [] []"),
    ("set_preview_widget", "null [] [] null []"),
    ("set_extra_widget", "null [] [] null []"),
    (
        "filters",
        "add1:0:null:[] add2:0:null:[] add1again:0:null:[] set2:0:null:[] set2same:0:null:[] \
         setunlisted:0:null:[] remove2:0:null:[] remove2again:0:null:[] remove1:0:null:[] \
         setempty:0:null:[] propnull:0:null:[] ",
    ),
    ("select_filename", "0 null 0: null sel>0=0"),
    ("select_uri", "0 null null"),
    ("select_file missing", "0 none null"),
    ("select_filename other folder", "0 ~/Documents null"),
    ("unselect_filename", "null null"),
    ("unselect_uri", "null"),
    ("select_all multiple", "0: 0:"),
    ("set_filename", "0 null 0:"),
    ("set_uri", "0 null"),
    ("current_name save", "null null null 0:"),
    (
        "shortcuts",
        "add:0:refused again:0:refused list:0: uris:0: remove:0:refused removeagain:0:refused \
         adduri:0:refused addfile:0:refused list:0: removeuri:0:refused removeuriagain:0:refused",
    ),
    (
        "choices",
        "c1:null c1set:null c2:null c2b:null c2z:null zz:null c1removed:null c2kept:null",
    ),
    (
        "set_current_folder",
        "0 ~/Documents ~/Documents changed>0=0",
    ),
    ("set_current_folder missing", "0 ~/Documents"),
    ("set_current_folder_uri", "0 file://~/Documents"),
    ("set_current_folder_file", "0 refused ~/Documents"),
    ("preview", "null null null"),
];
/// SAVE-created rows on a destroyed chooser: the name entry refuses and keeps its empty text.
const DESTROYED_SAVE_ROWS: [(&str, &str); 2] = [
    ("save name", " null null 0: empty:null"),
    ("save select_filename", "0  null"),
];

/// Interface and widget notifies of one chooser, in emission order.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn watch(chooser: &FileChooser) -> Self {
        let log = Self::default();
        let sink = log.clone();
        chooser.connect_property_notify(move |event| {
            use hex_toolkit::file_chooser::FileChooserProperty as P;
            let name = match event.property {
                P::Action => "action",
                P::CreateFolders => "create-folders",
                P::DoOverwriteConfirmation => "do-overwrite-confirmation",
                P::ExtraWidget => "extra-widget",
                P::Filter => "filter",
                P::LocalOnly => "local-only",
                P::PreviewWidget => "preview-widget",
                P::PreviewWidgetActive => "preview-widget-active",
                P::SelectMultiple => "select-multiple",
                P::ShowHidden => "show-hidden",
                P::UsePreviewLabel => "use-preview-label",
            };
            sink.0.borrow_mut().push(name);
        });
        let sink = log.clone();
        chooser.connect_widget_property_notify(move |event| {
            use hex_toolkit::file_chooser::FileChooserWidgetProperty as W;
            if event.property == W::SearchMode {
                sink.0.borrow_mut().push("search-mode");
            }
        });
        log
    }

    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

/// One chooser row: the fixture, the scene that pumps it and the paths it prints.
pub struct Row<'a> {
    pub scene: &'a Scene,
    pub fixture: &'a Fixture,
    pub chooser: FileChooser,
    log: Log,
    selections: Rc<Cell<usize>>,
    folders: Rc<Cell<usize>>,
}

impl Row<'_> {
    fn path(&self, relative: &str) -> PathBuf {
        self.fixture.path(relative)
    }

    fn uri(&self, relative: &str) -> String {
        file_uri(&self.path(relative))
    }

    fn rel(&self, text: &str) -> String {
        text.replace(&self.fixture.home.display().to_string(), "~")
    }

    fn opt_path(&self, path: Option<PathBuf>) -> String {
        path.map_or("null".to_owned(), |path| {
            self.rel(&path.display().to_string())
        })
    }

    fn opt_text(&self, text: Option<String>) -> String {
        text.map_or("null".to_owned(), |text| self.rel(&text))
    }

    /// Waits for a launched folder listing to finish (the probe's spin); synchronous
    /// selections need no wait.
    fn finish<E>(&self, result: &Result<Option<TaskId>, E>) {
        if matches!(result, Ok(Some(_))) {
            self.wait_listing();
        }
    }

    fn wait_listing(&self) {
        let done = self
            .scene
            .settle_until(|| self.chooser.take_latest_result().is_some());
        assert!(done, "the folder listing finishes");
    }

    fn fname(&self) -> String {
        self.opt_path(self.chooser.get_filename().ok().flatten())
    }

    fn folder(&self) -> String {
        self.opt_path(self.chooser.get_current_folder())
    }

    fn names(&self) -> String {
        let files = self.chooser.get_filenames().unwrap_or_default();
        let list: Vec<String> = files
            .iter()
            .map(|path| self.rel(&path.display().to_string()))
            .collect();
        format!("{}:{}", list.len(), list.join(","))
    }

    fn flags(&self) -> String {
        let c = &self.chooser;
        let b = |value: bool| value.to_string();
        format!(
            "action={} multiple={} hidden={} local={} create={} overwrite={} pwa={} upl={}",
            action_number(c.get_action()),
            b(c.get_select_multiple()),
            b(c.get_show_hidden()),
            b(c.get_local_only()),
            b(c.get_create_folders()),
            b(c.get_do_overwrite_confirmation()),
            b(c.get_preview_widget_active()),
            b(c.get_use_preview_label())
        )
    }
}

pub fn action_number(action: FileChooserAction) -> u8 {
    match action {
        FileChooserAction::Open => 0,
        FileChooserAction::Save => 1,
        FileChooserAction::SelectFolder => 2,
        FileChooserAction::CreateFolder => 3,
    }
}

fn ok<T, E>(result: Result<T, E>) -> u8 {
    u8::from(result.is_ok())
}

fn named(name: &str) -> FileFilter {
    let filter = FileFilter::new();
    filter.set_name(Some(name));
    filter.add_pattern("*");
    filter
}

fn filter_name(filter: Option<FileFilter>) -> String {
    filter
        .and_then(|filter| filter.get_name())
        .unwrap_or_else(|| "null".to_owned())
}

/// A boolean setter set twice to the same value, as the probe's BOOL_STEP.
fn bool_step(
    row: &Row<'_>,
    set: impl Fn(&FileChooser) -> bool,
    get: impl Fn(&FileChooser) -> bool,
) -> String {
    let _ = set(&row.chooser);
    let value = get(&row.chooser);
    let first = row.log.take();
    let _ = set(&row.chooser);
    format!("{value} {first} {}", row.log.take())
}

fn widget_step(row: &Row<'_>, preview: bool) -> String {
    let c = &row.chooser;
    let set = |widget: Option<&OwnedWidget>| {
        let _ = if preview {
            c.set_preview_widget(widget)
        } else {
            c.set_extra_widget(widget)
        };
    };
    let get = || {
        if preview {
            c.get_preview_widget()
        } else {
            c.get_extra_widget()
        }
    };
    let label = OwnedWidget::new(Label::new("x"));
    set(Some(&label));
    let first = match get() {
        Some(widget) if same_widget(&widget.widget_state(), &label.widget_state()) => "same",
        Some(_) => "other",
        None => "null",
    };
    let n1 = row.log.take();
    set(Some(&label));
    let n2 = row.log.take();
    set(None);
    let after = if get().is_some() { "widget" } else { "null" };
    format!("{first} {n1} {n2} {after} {}", row.log.take())
}

fn filters_step(row: &Row<'_>) -> String {
    let c = &row.chooser;
    let (one, two, three) = (named("one"), named("two"), named("three"));
    let mut out = String::new();
    let mut step = |tag: &str| {
        let filters = c.list_filters().len();
        let current = filter_name(c.get_filter());
        out.push_str(&format!("{tag}:{filters}:{current}:{} ", row.log.take()));
    };
    let _ = c.add_filter(&one);
    step("add1");
    let _ = c.add_filter(&two);
    step("add2");
    let _ = c.add_filter(&one);
    step("add1again");
    let _ = c.set_filter(Some(&two));
    step("set2");
    let _ = c.set_filter(Some(&two));
    step("set2same");
    let _ = c.set_filter(Some(&three));
    step("setunlisted");
    let _ = c.remove_filter(&two);
    step("remove2");
    let _ = c.remove_filter(&two);
    step("remove2again");
    let _ = c.remove_filter(&one);
    step("remove1");
    let _ = c.set_filter(Some(&three));
    step("setempty");
    let _ = c.set_property(FileChooserPropertyValue::Filter(None));
    step("propnull");
    out
}

fn shortcuts_step(row: &Row<'_>) -> String {
    let c = &row.chooser;
    let music = row.path("Music");
    let result = |outcome: Result<(), _>| match outcome {
        Ok(()) => "1:none".to_owned(),
        Err(hex_toolkit::file_chooser::FileChooserError::Widget(_)) => "0:refused".to_owned(),
        Err(error) => format!("0:{error:?}"),
    };
    let list = |paths: Vec<String>| format!("{}:{}", paths.len(), paths.join(","));
    let folders = || {
        let paths = c.list_shortcut_folders();
        list(
            paths
                .iter()
                .map(|path| row.rel(&path.display().to_string()))
                .collect(),
        )
    };
    let mut out = format!("add:{} ", result(c.add_shortcut_folder(&music)));
    out.push_str(&format!("again:{} ", result(c.add_shortcut_folder(&music))));
    out.push_str(&format!("list:{} ", folders()));
    let uris = c.list_shortcut_folder_uris();
    out.push_str(&format!(
        "uris:{} ",
        list(uris.iter().map(|uri| row.rel(uri)).collect())
    ));
    out.push_str(&format!(
        "remove:{} ",
        result(c.remove_shortcut_folder(&music))
    ));
    out.push_str(&format!(
        "removeagain:{} ",
        result(c.remove_shortcut_folder(&music))
    ));
    out.push_str(&format!(
        "adduri:{} ",
        result(c.add_shortcut_folder_uri(&row.uri("Desktop")))
    ));
    out.push_str(&format!(
        "addfile:{} ",
        result(c.add_shortcut_folder(&row.path("Documents/a.txt")))
    ));
    out.push_str(&format!("list:{} ", folders()));
    out.push_str(&format!(
        "removeuri:{} ",
        result(c.remove_shortcut_folder_uri(&row.uri("Desktop")))
    ));
    out.push_str(&format!(
        "removeuriagain:{}",
        result(c.remove_shortcut_folder_uri(&row.uri("Desktop")))
    ));
    out
}

fn choices_step(row: &Row<'_>) -> String {
    let c = &row.chooser;
    let get = |id: &str| c.get_choice(id).unwrap_or_else(|| "null".to_owned());
    let _ = c.add_choice("c1", "Toggle", None);
    let mut out = format!("c1:{} ", get("c1"));
    let _ = c.set_choice("c1", "true");
    out.push_str(&format!("c1set:{} ", get("c1")));
    let options = [
        ("a".to_owned(), "A".to_owned()),
        ("b".to_owned(), "B".to_owned()),
    ];
    let _ = c.add_choice("c2", "Pick", Some(&options));
    out.push_str(&format!("c2:{} ", get("c2")));
    let _ = c.set_choice("c2", "b");
    out.push_str(&format!("c2b:{} ", get("c2")));
    let _ = c.set_choice("c2", "z");
    out.push_str(&format!("c2z:{} ", get("c2")));
    out.push_str(&format!("zz:{} ", get("zz")));
    let _ = c.remove_choice("c1");
    out.push_str(&format!("c1removed:{} ", get("c1")));
    let _ = c.remove_choice("zz");
    out.push_str(&format!("c2kept:{}", get("c2")));
    out
}

pub fn member(row: &Row<'_>, name: &str) -> String {
    let c = &row.chooser;
    match name {
        "defaults" | "save defaults" => {
            if name == "save defaults" {
                return format!("{} {}", row.flags(), row.folder());
            }
            format!(
                "{} filter={} filters={} preview={} extra={}",
                row.flags(),
                filter_name(c.get_filter()),
                c.list_filters().len(),
                if c.get_preview_widget().is_some() {
                    "widget"
                } else {
                    "null"
                },
                if c.get_extra_widget().is_some() {
                    "widget"
                } else {
                    "null"
                }
            )
        }
        "current_folder" => format!(
            "{} {}",
            row.folder(),
            row.opt_text(c.get_current_folder_uri())
        ),
        "set_action save" => {
            let _ = c.set_action(FileChooserAction::Save);
            let action = action_number(c.get_action());
            let first = row.log.take();
            let _ = c.set_action(FileChooserAction::Save);
            format!("{action} {first} {}", row.log.take())
        }
        "set_action save multiple" => {
            let _ = c.set_select_multiple(true);
            row.log.take();
            let _ = c.set_action(FileChooserAction::Save);
            format!(
                "{} {} {}",
                action_number(c.get_action()),
                c.get_select_multiple(),
                row.log.take()
            )
        }
        "set_select_multiple" => bool_step(
            row,
            |c| c.set_select_multiple(true).is_ok(),
            FileChooser::get_select_multiple,
        ),
        "set_select_multiple save" => {
            let _ = c.set_action(FileChooserAction::Save);
            row.log.take();
            let _ = c.set_select_multiple(true);
            format!("{} {}", c.get_select_multiple(), row.log.take())
        }
        "set_show_hidden" => bool_step(
            row,
            |c| c.set_show_hidden(true).is_ok(),
            FileChooser::get_show_hidden,
        ),
        "set_local_only" => bool_step(
            row,
            |c| c.set_local_only(false).is_ok(),
            FileChooser::get_local_only,
        ),
        "set_create_folders" => bool_step(
            row,
            |c| c.set_create_folders(false).is_ok(),
            FileChooser::get_create_folders,
        ),
        "set_do_overwrite_confirmation" => bool_step(
            row,
            |c| c.set_do_overwrite_confirmation(true).is_ok(),
            FileChooser::get_do_overwrite_confirmation,
        ),
        "set_preview_widget_active" => bool_step(
            row,
            |c| c.set_preview_widget_active(false).is_ok(),
            FileChooser::get_preview_widget_active,
        ),
        "set_use_preview_label" => bool_step(
            row,
            |c| c.set_use_preview_label(false).is_ok(),
            FileChooser::get_use_preview_label,
        ),
        "set_preview_widget" => widget_step(row, true),
        "set_extra_widget" => widget_step(row, false),
        "filters" => filters_step(row),
        "select_filename" => {
            row.selections.set(0);
            let outcome = c.select_filename(&row.path("Documents/a.txt"));
            row.finish(&outcome);
            let result = ok(outcome);
            let uri = row.opt_text(c.get_uri().ok().flatten());
            let selected = u8::from(row.selections.get() > 0);
            format!(
                "{result} {} {} {uri} sel>0={selected}",
                row.fname(),
                row.names()
            )
        }
        "select_uri" => {
            let outcome = c.select_uri(&row.uri("Documents/notes.c"));
            row.finish(&outcome);
            let result = ok(outcome);
            format!(
                "{result} {} {}",
                row.fname(),
                row.opt_text(c.get_uri().ok().flatten())
            )
        }
        "select_file missing" => {
            let file = FileLocation::from_path(&row.path("Documents/zz.txt")).unwrap();
            let outcome = c.select_file(&file);
            row.finish(&outcome);
            let result = ok(outcome);
            format!("{result} none {}", row.fname())
        }
        "select_filename other folder" => {
            let outcome = c.select_filename(&row.path("Desktop/d.txt"));
            row.finish(&outcome);
            let result = ok(outcome);
            format!("{result} {} {}", row.folder(), row.fname())
        }
        "unselect_filename" => {
            let a = row.path("Documents/a.txt");
            let outcome = c.select_filename(&a);
            row.finish(&outcome);
            let _ = c.unselect_filename(&a);
            let first = row.fname();
            let _ = c.unselect_filename(&row.path("Documents/zz.txt"));
            format!("{first} {}", row.fname())
        }
        "unselect_uri" => {
            let outcome = c.select_filename(&row.path("Documents/a.txt"));
            row.finish(&outcome);
            let _ = c.unselect_uri(&row.uri("Documents/a.txt"));
            row.fname()
        }
        "select_all single" => {
            let _ = c.select_all();
            row.names()
        }
        "select_all multiple" => {
            let _ = c.set_select_multiple(true);
            let _ = c.select_all();
            let all = row.names();
            let _ = c.unselect_all();
            format!("{all} {}", row.names())
        }
        "set_filename" => {
            let outcome = c.select_filename(&row.path("Documents/a.txt"));
            row.finish(&outcome);
            let outcome = c.set_filename(&row.path("Documents/b.png"));
            row.finish(&outcome);
            let result = ok(outcome);
            format!("{result} {} {}", row.fname(), row.names())
        }
        "set_uri" => {
            let outcome = c.set_uri(&row.uri("Documents/notes.c"));
            row.finish(&outcome);
            let result = ok(outcome);
            format!("{result} {}", row.fname())
        }
        "current_name open" => {
            let _ = c.set_current_name("new.txt");
            let name = c
                .get_current_name()
                .ok()
                .unwrap_or_else(|| "null".to_owned());
            format!("{name} {}", row.fname())
        }
        "current_name save" => {
            let _ = c.set_action(FileChooserAction::Save);
            let _ = c.set_current_name("new.txt");
            let name = c
                .get_current_name()
                .ok()
                .unwrap_or_else(|| "null".to_owned());
            let uri = row.opt_text(
                c.get_file()
                    .ok()
                    .flatten()
                    .map(|file| file.uri().to_owned()),
            );
            format!("{name} {} {uri} {}", row.fname(), row.names())
        }
        "save name" => {
            let _ = c.set_current_name("new.txt");
            let name = c
                .get_current_name()
                .ok()
                .unwrap_or_else(|| "null".to_owned());
            let uri = row.opt_text(
                c.get_file()
                    .ok()
                    .flatten()
                    .map(|file| file.uri().to_owned()),
            );
            let first = format!("{name} {} {uri} {}", row.fname(), row.names());
            let _ = c.set_current_name("");
            format!("{first} empty:{}", row.fname())
        }
        "save select_filename" => {
            let outcome = c.select_filename(&row.path("Documents/a.txt"));
            row.finish(&outcome);
            let result = ok(outcome);
            let name = c
                .get_current_name()
                .ok()
                .unwrap_or_else(|| "null".to_owned());
            format!("{result} {name} {}", row.fname())
        }
        "shortcuts" => shortcuts_step(row),
        "choices" => choices_step(row),
        "set_current_folder" => {
            row.folders.set(0);
            let outcome = c.set_current_folder(&row.path("Desktop"));
            let now = row.folder();
            if outcome.is_ok() {
                row.wait_listing();
            }
            let result = ok(outcome);
            let changed = u8::from(row.folders.get() > 0);
            format!("{result} {now} {} changed>0={changed}", row.folder())
        }
        "set_current_folder missing" => {
            let outcome = c.set_current_folder(&row.path("Nowhere"));
            if outcome.is_ok() {
                row.wait_listing();
            }
            let result = ok(outcome);
            format!("{result} {}", row.folder())
        }
        "set_current_folder_uri" => {
            let outcome = c.set_current_folder_uri(&row.uri("Music"));
            if outcome.is_ok() {
                row.wait_listing();
            }
            let result = ok(outcome);
            format!("{result} {}", row.opt_text(c.get_current_folder_uri()))
        }
        "set_current_folder_file" => {
            let file = FileLocation::from_path(&row.path("Documents/sub")).unwrap();
            let outcome = c.set_current_folder_file(&file);
            if outcome.is_ok() {
                row.wait_listing();
            }
            let error = if outcome.is_ok() { "none" } else { "refused" };
            let folder = c
                .get_current_folder_file()
                .map(|file| file.path().to_path_buf());
            format!("{} {error} {}", ok(outcome), row.opt_path(folder))
        }
        "preview" => {
            let outcome = c.select_filename(&row.path("Documents/a.txt"));
            row.finish(&outcome);
            let file = if c.get_preview_file().is_some() {
                "file"
            } else {
                "null"
            };
            format!(
                "{} {} {file}",
                row.opt_path(c.get_preview_filename()),
                row.opt_text(c.get_preview_uri())
            )
        }
        "get_files empty" => {
            let files = c.get_files().unwrap_or_default().len();
            format!(
                "{files} {} {}",
                row.fname(),
                row.opt_text(c.get_uri().ok().flatten())
            )
        }
        _ => unreachable!("unknown member {name}"),
    }
}

/// A fresh chooser with explicit fixture places, its folder loaded, placed in the phase.
pub fn with_row<T>(
    stage: &Stage<'_>,
    fixture: &Fixture,
    action: FileChooserAction,
    phase: Phase,
    body: impl FnOnce(&Row<'_>) -> T,
) -> T {
    let scene = stage.scene();
    let context = scene.runtime().context();
    let widget =
        FileChooserWidget::with_desktop(action, context, system_mime(), fixture.desktop()).unwrap();
    let chooser = widget.chooser();
    let selections = Rc::new(Cell::new(0));
    let sink = selections.clone();
    chooser.connect_selection_changed(move |_| sink.set(sink.get() + 1));
    let folders = Rc::new(Cell::new(0));
    let sink = folders.clone();
    chooser.connect_current_folder_changed(move |_| sink.set(sink.get() + 1));
    load(scene, &chooser, &fixture.path("Documents"));
    let placed = stage.place(&OwnedWidget::new(widget.clone()), phase);
    let log = Log::watch(&chooser);
    let row = Row {
        scene,
        fixture,
        chooser,
        log,
        selections,
        folders,
    };
    let result = body(&row);
    drop(placed);
    result
}

/// set_current_folder, then pump until the chooser reports it, as the probe's load().
pub fn load(scene: &Scene, chooser: &FileChooser, folder: &Path) {
    chooser.set_current_folder(folder).unwrap();
    assert!(
        scene.settle_until(|| chooser.get_current_folder().as_deref() == Some(folder)),
        "the chooser shows {folder:?}"
    );
    assert!(scene.settle_until(|| chooser.take_latest_result().is_some()));
}

/// GTK notifies the widget's "subtitle" once per internal appearance pass, value unchanged (a
/// folder change notifies it four times, OPEN to SAVE not at all); it is left out of the logs.
fn without_subtitle(row: &str) -> String {
    row.replace(",subtitle", "")
        .replace("[subtitle,", "[")
        .replace("[subtitle]", "[]")
}

fn expected<'a>(table: &'a ProbeTable, phase: Phase, name: &str) -> &'a str {
    let lookup = |rows: &[(&'a str, &'a str)]| {
        rows.iter()
            .find(|(member, _)| *member == name)
            .map(|(_, row)| *row)
    };
    if phase == Phase::Destroyed {
        if let Some(row) = lookup(&DESTROYED_ROWS).or_else(|| lookup(&DESTROYED_SAVE_ROWS)) {
            return row;
        }
    }
    if let Some(row) = lookup(&MISUSE_ROWS) {
        return row;
    }
    table.want(&format!("fc-{}|{name}", phase.label()))
}

/// Members on independent properties and lists run one after another on one chooser per phase
/// (each compared with its own fresh-chooser GTK row); a chooser costs tens of milliseconds.
const SHARED_MEMBERS: [&str; 13] = [
    "defaults",
    "current_folder",
    "set_show_hidden",
    "set_local_only",
    "set_create_folders",
    "set_do_overwrite_confirmation",
    "set_preview_widget_active",
    "set_use_preview_label",
    "set_preview_widget",
    "set_extra_widget",
    "filters",
    "shortcuts",
    "choices",
];

fn sweep_members(
    title: &'static str,
    phases: &'static [Phase],
    filter: impl Fn(&str) -> bool + Send + 'static,
) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let fixture = Fixture::build("fc");
        let mut sweep = Sweep::new(title);
        let selected: Vec<&str> = MEMBERS
            .iter()
            .copied()
            .filter(|name| filter(name))
            .collect();
        let shared: Vec<&str> = selected
            .iter()
            .copied()
            .filter(|name| SHARED_MEMBERS.contains(name))
            .collect();
        for &phase in phases {
            let mut rows: Vec<(&str, String)> = Vec::new();
            if !shared.is_empty() {
                let open = FileChooserAction::Open;
                rows.extend(with_row(&stage, &fixture, open, phase, |row| {
                    shared
                        .iter()
                        .map(|name| (*name, member(row, name)))
                        .collect::<Vec<_>>()
                }));
            }
            for name in selected
                .iter()
                .copied()
                .filter(|name| !shared.contains(name))
            {
                let action = if name.starts_with("save ") {
                    FileChooserAction::Save
                } else {
                    FileChooserAction::Open
                };
                let got = with_row(&stage, &fixture, action, phase, |row| member(row, name));
                rows.push((name, got));
            }
            for (name, got) in rows {
                let want = expected(&table, phase, name);
                let (got, want) = if name == SWITCHED_SAVE_ROW && phase != Phase::Destroyed {
                    let first = |text: &str| text.split(' ').next().unwrap_or_default().to_owned();
                    (first(&got), first(want))
                } else {
                    (got, without_subtitle(want))
                };
                sweep.check(&format!("FileChooser::{name}"), phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

/// The probe's unrealized, mapped and hidden rows agree for the async members; these sweeps visit
/// the mapped (live) and destroyed phases, the property sweep all four.
const LIVE_AND_DESTROYED: [Phase; 2] = [Phase::Mapped, Phase::Destroyed];
const SELECTION_MEMBERS: [&str; 14] = [
    "select_filename",
    "select_uri",
    "select_file missing",
    "select_filename other folder",
    "unselect_filename",
    "unselect_uri",
    "select_all single",
    "select_all multiple",
    "set_filename",
    "set_uri",
    "preview",
    "get_files empty",
    "save select_filename",
    "current_name open",
];

fn is_property(name: &str) -> bool {
    name == "defaults"
        || name == "filters"
        || (name.starts_with("set_")
            && !name.starts_with("set_current")
            && !SELECTION_MEMBERS.contains(&name))
}

#[test]
fn file_chooser_property_setters_notify_and_refuse_after_destroy_like_gtk() {
    sweep_members("FileChooser properties", &Phase::ALL, is_property);
}

#[test]
fn file_chooser_selection_members_select_and_unselect_like_gtk_in_every_phase() {
    sweep_members("FileChooser selection", &LIVE_AND_DESTROYED, |name| {
        SELECTION_MEMBERS.contains(&name)
    });
}

#[test]
fn file_chooser_folder_name_shortcut_and_choice_members_match_gtk_in_every_phase() {
    sweep_members(
        "FileChooser folders and choices",
        &LIVE_AND_DESTROYED,
        |name| !is_property(name) && !SELECTION_MEMBERS.contains(&name),
    );
}
