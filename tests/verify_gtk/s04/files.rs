//! Module: hex_toolkit.tests.verify_gtk.s04.files
//! Purpose: Check GtkFileChooserButton's file-set (class method and handlers, every phase,
//! reentrant handlers) and its construct-only dialog, and GtkFileChooserWidget's search-mode
//! and subtitle in every phase, against GTK 3.24 with fixture folders only.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/files4.out (V/probes/gtk3-s04/files4.c):
//! group|state|step|value. The test builds the probe fixture's Documents (a.txt, b.png,
//! notes.c) under CARGO_TARGET_TMPDIR and hands every chooser explicit places for it. The
//! button's open() is the probe's click; the dialog answers through its response. Notify lists
//! of search-mode are compared as name sets (GTK repeats and reorders subtitle per pass).

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::file_chooser::{
    FileChooserAction, FileChooserButton, FileChooserButtonClass, FileChooserButtonSelection,
    FileChooserDesktopSettings, FileChooserDialog, FileChooserWidget, FileChooserWidgetProperty,
    FileChooserWidgetPropertyValue, FileLocation,
};
use hex_toolkit::file_filter::{FilterMimeDatabase, FilterMimeSearchPath};
use hex_toolkit::places_sidebar::DesktopPlaces;
use hex_toolkit::widget_object::OwnedWidget;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/files4.out");
const FILES: [(&str, &str); 3] = [
    ("a.txt", "alpha\n"),
    ("b.png", "png-ish\n"),
    ("notes.c", "int main;\n"),
];
/// GTK's disposed widget takes the search-mode writes (its search bar still toggles); HexTk's
/// destroyed chooser refuses them (terminal destroy) and stays in browse mode, silent.
const DESTROYED_SEARCH: [(&str, &str); 3] = [
    ("search|destroyed|search-mode true", "0 null []"),
    ("search|destroyed|search-mode true again", "0 null []"),
    ("search|destroyed|search-mode false", "0 null []"),
];

fn home() -> PathBuf {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gtk3-s04/files-home");
    let documents = home.join("Documents");
    std::fs::create_dir_all(&documents).unwrap();
    for (name, text) in FILES {
        std::fs::write(documents.join(name), text).unwrap();
    }
    home
}

fn desktop(home: &Path) -> FileChooserDesktopSettings {
    FileChooserDesktopSettings::with_places(DesktopPlaces {
        home: Some(home.to_owned()),
        ..DesktopPlaces::default()
    })
}

fn mime() -> FilterMimeDatabase {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/s04/data/mime");
    FilterMimeSearchPath::from_mime_directories(&[data])
        .unwrap()
        .load()
        .unwrap()
        .database
}

struct ButtonLog(Log);

fn base(file: Option<FileLocation>) -> String {
    file.and_then(|file| {
        file.path()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    })
    .unwrap_or_else(|| "null".to_owned())
}

impl FileChooserButtonClass for ButtonLog {
    fn file_set(&self, button: &FileChooserButton, _event: &FileChooserButtonSelection) {
        self.0
            .push(format!("class-file-set:{}", base(button.get_file())));
    }
}

struct Fixture {
    scene: Scene,
    home: PathBuf,
}

impl Fixture {
    fn button(&self, log: &Log) -> FileChooserButton {
        let dialog = FileChooserDialog::with_desktop(
            Some("Pick"),
            None,
            FileChooserAction::Open,
            self.scene.runtime().context(),
            mime(),
            &[
                ("_Cancel", ResponseId::CANCEL),
                ("_Open", ResponseId::ACCEPT),
            ],
            desktop(&self.home),
        )
        .unwrap();
        let button = FileChooserButton::new_with_dialog(dialog).unwrap();
        button.set_class(Rc::new(ButtonLog(log.clone())));
        let (sink, target) = (log.clone(), button.downgrade());
        button.connect_file_set(move |_| {
            let file = target.upgrade().and_then(|button| button.get_file());
            sink.push(format!("plain-file-set:{}", base(file)));
        });
        button
    }

    /// The probe's pick(): open the button's dialog, choose the file there, answer.
    fn pick(&self, button: &FileChooserButton, name: &str, response: ResponseId) {
        let _ = button.open();
        let dialog = button.dialog();
        let chooser = dialog.chooser();
        let file = FileLocation::from_path(&self.home.join("Documents").join(name)).unwrap();
        if chooser.set_file(&file).is_ok() {
            let chosen = || chooser.get_file().ok().flatten().as_ref() == Some(&file);
            let _ = self.scene.settle_until(chosen);
        }
        let _ = dialog.dialog().response(response);
        self.scene.settle_for(std::time::Duration::from_millis(50));
    }
}

#[test]
fn file_chooser_button_file_set_runs_class_and_handlers_on_every_accept_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let fixture = Fixture {
            scene: Scene::open(),
            home: home(),
        };
        let _closer = Closer::new(&fixture.scene);
        let mut sweep = Sweep::new("file chooser button file-set");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let log = Log::default();
            let b = fixture.button(&log);
            let _placed = fixture.scene.place(&OwnedWidget::new(b.clone()), phase);
            log.clear();
            fixture.pick(&b, "a.txt", ResponseId::ACCEPT);
            let got = format!("{} file:{}", log.take(), base(b.get_file()));
            rows.check("fileset", state, "accept a.txt", got);
            fixture.pick(&b, "a.txt", ResponseId::ACCEPT);
            rows.check("fileset", state, "accept a.txt again", log.take());
            fixture.pick(&b, "notes.c", ResponseId::CANCEL);
            let got = format!("{} file:{}", log.take(), base(b.get_file()));
            rows.check("fileset", state, "cancel notes.c", got);
            fixture.pick(&b, "notes.c", ResponseId::DELETE_EVENT);
            let got = format!("{} file:{}", log.take(), base(b.get_file()));
            rows.check("fileset", state, "close notes.c", got);
            fixture.pick(&b, "b.png", ResponseId::ACCEPT);
            let got = format!("{} file:{}", log.take(), base(b.get_file()));
            rows.check("fileset", state, "accept b.png", got);
        }
        sweep.finish();
    });
}

#[test]
fn file_chooser_button_file_set_handlers_reselect_disconnect_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let fixture = Fixture {
            scene: Scene::open(),
            home: home(),
        };
        let _closer = Closer::new(&fixture.scene);
        let mut sweep = Sweep::new("file chooser button reentrant file-set");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let late = |log: &Log, b: &FileChooserButton| {
            let (sink, target) = (log.clone(), b.downgrade());
            move |_: &FileChooserButtonSelection| {
                let file = target.upgrade().and_then(|button| button.get_file());
                sink.push(format!("late-file-set:{}", base(file)));
            }
        };
        let log = Log::default();
        let b = fixture.button(&log);
        let _placed = fixture
            .scene
            .place(&OwnedWidget::new(b.clone()), Phase::Mapped);
        let notes = FileLocation::from_path(&fixture.home.join("Documents/notes.c")).unwrap();
        let calls = Rc::new(std::cell::Cell::new(0));
        let (sink, target) = (log.clone(), b.downgrade());
        b.connect_file_set(move |_| {
            let Some(button) = target.upgrade() else {
                return;
            };
            sink.push(format!("reselect:{}", base(button.get_file())));
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                let _ = button.set_file(&notes);
            }
        });
        b.connect_file_set(late(&log, &b));
        log.clear();
        fixture.pick(&b, "a.txt", ResponseId::ACCEPT);
        let chose_notes = || base(b.get_file()) == "notes.c";
        let _ = fixture.scene.settle_until(chose_notes);
        let got = format!("{} file:{}", log.take(), base(b.get_file()));
        rows.check("filesetre", "mapped", "handler sets another file", got);

        let b = fixture.button(&log);
        let _placed = fixture
            .scene
            .place(&OwnedWidget::new(b.clone()), Phase::Mapped);
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, id, target) = (log.clone(), slot.clone(), b.downgrade());
        let handler = b.connect_file_set(move |_| {
            let Some(button) = target.upgrade() else {
                return;
            };
            sink.push(format!("once:{}", base(button.get_file())));
            if let Some(handler) = id.take() {
                button.disconnect(handler);
            }
        });
        slot.set(Some(handler));
        b.connect_file_set(late(&log, &b));
        log.clear();
        fixture.pick(&b, "a.txt", ResponseId::ACCEPT);
        rows.check(
            "filesetre",
            "mapped",
            "handler disconnects itself",
            log.take(),
        );
        fixture.pick(&b, "b.png", ResponseId::ACCEPT);
        rows.check("filesetre", "mapped", "after self disconnect", log.take());

        let b = fixture.button(&log);
        let _placed = fixture
            .scene
            .place(&OwnedWidget::new(b.clone()), Phase::Mapped);
        let dialog = b.dialog();
        let (sink, target) = (log.clone(), b.downgrade());
        b.connect_file_set(move |_| {
            let Some(button) = target.upgrade() else {
                return;
            };
            sink.push(format!("destroy:{}", base(button.get_file())));
            button.widget().destroy();
        });
        b.connect_file_set(late(&log, &b));
        log.clear();
        fixture.pick(&b, "a.txt", ResponseId::ACCEPT);
        let destroyed = u8::from(dialog.window().widget().is_destroyed());
        let got = format!("{} dialog-destroyed:{destroyed}", log.take());
        rows.check("filesetre", "mapped", "handler destroys", got);
        sweep.finish();
    });
}

#[test]
fn file_chooser_button_shows_its_construct_only_dialog_and_destroys_it_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let fixture = Fixture {
            scene: Scene::open(),
            home: home(),
        };
        let _closer = Closer::new(&fixture.scene);
        let mut sweep = Sweep::new("file chooser button dialog");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let log = Log::default();
            let b = fixture.button(&log);
            let dialog = b.dialog();
            let notified = Rc::new(std::cell::Cell::new(false));
            let flag = notified.clone();
            b.connect_property_notify(move |event| {
                if event.property == hex_toolkit::file_chooser::FileChooserButtonProperty::Dialog {
                    flag.set(true);
                }
            });
            let placed = fixture.scene.place(&OwnedWidget::new(b.clone()), phase);
            let _ = b.open();
            let shown = dialog.window().widget().is_visible();
            let got = format!(
                "shown:{} dialog-notified:{}",
                u8::from(shown),
                u8::from(notified.get())
            );
            rows.check("dialogprop", state, "click shows the given dialog", got);
            if shown {
                let _ = dialog.dialog().response(ResponseId::CANCEL);
            }
            drop(placed);
            if phase == Phase::Unrealized {
                b.widget().destroy();
            }
            let destroyed = u8::from(dialog.window().widget().is_destroyed());
            let got = format!("dialog-destroyed:{destroyed}");
            rows.check("dialogprop", state, "after the button's destroy", got);
        }
        sweep.finish();
    });
}

fn name_set(names: &[&'static str]) -> String {
    let mut names = names.to_vec();
    names.sort_unstable();
    names.dedup();
    format!("[{}]", names.join(","))
}

fn want_set(want: &str) -> String {
    let (head, list) = want.rsplit_once(" [").unwrap_or((want, ""));
    let list = list.trim_end_matches(']');
    let mut names: Vec<&str> = list.split(',').filter(|name| !name.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    if want.contains(" [") {
        format!("{head} [{}]", names.join(","))
    } else {
        want.to_owned()
    }
}

#[test]
fn file_chooser_widget_search_mode_and_subtitle_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let fixture = Fixture {
            scene: Scene::open(),
            home: home(),
        };
        let _closer = Closer::new(&fixture.scene);
        let mut sweep = Sweep::new("file chooser widget search-mode");
        let context = fixture.scene.runtime().context();
        for phase in Phase::ALL {
            let state = phase.label();
            let w = FileChooserWidget::with_desktop(
                FileChooserAction::Open,
                context.clone(),
                mime(),
                desktop(&fixture.home),
            )
            .unwrap();
            let chooser = w.chooser();
            let _ = chooser.set_current_folder(&fixture.home.join("Documents"));
            fixture
                .scene
                .settle_for(std::time::Duration::from_millis(100));
            let _placed = fixture.scene.place(&OwnedWidget::new(w.clone()), phase);
            let names: Rc<std::cell::RefCell<Vec<&'static str>>> = Rc::default();
            let sink = names.clone();
            chooser.connect_widget_property_notify(move |event| {
                sink.borrow_mut().push(match event.property {
                    FileChooserWidgetProperty::SearchMode => "search-mode",
                    FileChooserWidgetProperty::Subtitle => "subtitle",
                })
            });
            let value = || {
                let subtitle = chooser
                    .subtitle()
                    .map_or("null".to_owned(), |s| format!("'{s}'"));
                format!("{} {subtitle}", u8::from(chooser.get_search_mode()))
            };
            let key = format!("search|{state}|initial");
            sweep.check(&key, "probe", value(), table.want(&key).to_owned());
            for (step, enabled) in [
                ("search-mode true", true),
                ("search-mode true again", true),
                ("search-mode false", false),
            ] {
                let _ = chooser
                    .set_widget_property(FileChooserWidgetPropertyValue::SearchMode(enabled));
                fixture
                    .scene
                    .settle_for(std::time::Duration::from_millis(50));
                let got = format!("{} {}", value(), name_set(&names.borrow_mut().split_off(0)));
                let key = format!("search|{state}|{step}");
                match DESTROYED_SEARCH.iter().find(|(named, _)| *named == key) {
                    Some((_, kept)) => sweep.check(&key, "named", got, (*kept).to_owned()),
                    None => sweep.check(&key, "set", got, want_set(table.want(&key))),
                }
            }
        }
        sweep.finish();
    });
}
