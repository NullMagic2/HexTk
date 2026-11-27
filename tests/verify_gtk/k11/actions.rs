//! Module: hex_toolkit.tests.verify_gtk.k11.actions
//! Purpose: Sweep GtkFileChooserWidget's keybinding signals (their effects on folder, hidden
//! files, search mode and subtitle, class-first order) and the k01 signal steps of every widget
//! action and GtkFileChooser signal: live, self-off, destroy-in-handler and after destroy.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/actions.out (V/probes/gtk-k11/actions.c). GTK emits each
//! signal by name; HexTk emits the actions through emit_widget_action and triggers the interface
//! signals through their public causes (select, folder change, activate, confirm-overwrite).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Hook;
use crate::gtk_k11_file_chooser::load;
use crate::gtk_k11_support::{Fixture, KEY_FIELDS, Stage, system_mime};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::file_chooser::{
    FileChooser, FileChooserAction, FileChooserConfirmation, FileChooserWidget,
    FileChooserWidgetAction, FileChooserWidgetActionKind, FileLocation,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/actions.out");
/// GTK's disposed chooser runs the up/down-folder class handlers on freed parts and crashes;
/// terminal destroy refuses the emission and runs no handler.
const DESTROYED_AFTER: &str = "0,0";
const ACTIONS: [(&str, FileChooserWidgetActionKind); 12] = [
    ("desktop-folder", FileChooserWidgetActionKind::DesktopFolder),
    ("down-folder", FileChooserWidgetActionKind::DownFolder),
    ("home-folder", FileChooserWidgetActionKind::HomeFolder),
    ("location-popup", FileChooserWidgetActionKind::LocationPopup),
    (
        "location-popup-on-paste",
        FileChooserWidgetActionKind::LocationPopupOnPaste,
    ),
    (
        "location-toggle-popup",
        FileChooserWidgetActionKind::LocationTogglePopup,
    ),
    (
        "places-shortcut",
        FileChooserWidgetActionKind::PlacesShortcut,
    ),
    ("quick-bookmark", FileChooserWidgetActionKind::QuickBookmark),
    (
        "recent-shortcut",
        FileChooserWidgetActionKind::RecentShortcut,
    ),
    (
        "search-shortcut",
        FileChooserWidgetActionKind::SearchShortcut,
    ),
    ("show-hidden", FileChooserWidgetActionKind::ShowHidden),
    ("up-folder", FileChooserWidgetActionKind::UpFolder),
];
const INTERFACE_SIGNALS: [&str; 5] = [
    "selection-changed",
    "current-folder-changed",
    "update-preview",
    "file-activated",
    "confirm-overwrite",
];

fn action(kind: FileChooserWidgetActionKind) -> FileChooserWidgetAction {
    use FileChooserWidgetAction as A;
    use FileChooserWidgetActionKind as K;
    match kind {
        K::DesktopFolder => A::DesktopFolder,
        K::DownFolder => A::DownFolder,
        K::HomeFolder => A::HomeFolder,
        K::LocationPopup => A::LocationPopup(Some("Doc".to_owned())),
        K::LocationPopupOnPaste => A::LocationPopupOnPaste,
        K::LocationTogglePopup => A::LocationTogglePopup,
        K::PlacesShortcut => A::PlacesShortcut,
        K::QuickBookmark => A::QuickBookmark(0),
        K::RecentShortcut => A::RecentShortcut,
        K::SearchShortcut => A::SearchShortcut,
        K::ShowHidden => A::ShowHidden,
        K::UpFolder => A::UpFolder,
    }
}

struct Bench<'a> {
    scene: &'a Scene,
    stage: Stage<'a>,
    fixture: Fixture,
}

impl Bench<'_> {
    /// A mapped OPEN chooser showing ~/Documents, kept in the stage while the guard lives.
    fn chooser(&self, body: impl FnOnce(&FileChooser)) {
        let context = self.scene.runtime().context();
        let desktop = self.fixture.desktop();
        let widget = FileChooserWidget::with_desktop(
            FileChooserAction::Open,
            context,
            system_mime(),
            desktop,
        )
        .unwrap();
        let chooser = widget.chooser();
        load(self.scene, &chooser, &self.fixture.path("Documents"));
        let placed = self.stage.place(&OwnedWidget::new(widget), Phase::Mapped);
        body(&chooser);
        drop(placed);
    }

    fn reload(&self, chooser: &FileChooser) {
        load(self.scene, chooser, &self.fixture.path("Documents"));
    }

    fn wait(&self, chooser: &FileChooser, launched: bool) {
        if launched {
            assert!(
                self.scene
                    .settle_until(|| chooser.take_latest_result().is_some())
            );
        }
    }

    fn emit(&self, chooser: &FileChooser, kind: FileChooserWidgetActionKind) {
        let launched = matches!(chooser.emit_widget_action(action(kind)), Ok(Some(_)));
        self.wait(chooser, launched);
    }

    fn state(&self, chooser: &FileChooser) -> String {
        let home = self.fixture.home.display().to_string();
        let folder = chooser
            .get_current_folder()
            .map_or("null".to_owned(), |path| {
                path.display().to_string().replace(&home, "~")
            });
        let subtitle = chooser.subtitle().unwrap_or_else(|| "null".to_owned());
        format!(
            "folder={folder} hidden={} search={} subtitle={subtitle}",
            chooser.get_show_hidden(),
            chooser.get_search_mode()
        )
    }

    /// Connects a counting hook to one signal by its GTK name.
    fn connect(&self, chooser: &FileChooser, name: &str, hook: Hook) -> HandlerId {
        if let Some((_, kind)) = ACTIONS.iter().find(|(signal, _)| *signal == name) {
            return chooser.connect_widget_action(*kind, move |_| hook());
        }
        match name {
            "selection-changed" => chooser.connect_selection_changed(move |_| hook()),
            "current-folder-changed" => chooser.connect_current_folder_changed(move |_| hook()),
            "update-preview" => chooser.connect_update_preview(move |_| hook()),
            "file-activated" => chooser.connect_file_activated(move |_| hook()),
            "confirm-overwrite" => chooser.connect_confirm_overwrite(move |_| {
                hook();
                FileChooserConfirmation::Confirm
            }),
            _ => unreachable!("unknown signal {name}"),
        }
    }

    fn disconnect(chooser: &FileChooser, id: HandlerId) {
        let _ = chooser.disconnect(id) || chooser.disconnect_widget_signal(id);
    }

    /// One emission of the signal through its public cause; the folder alternates so every
    /// current-folder-changed trigger changes it.
    fn trigger(&self, chooser: &FileChooser, name: &str, flip: &Cell<bool>) {
        if let Some((_, kind)) = ACTIONS.iter().find(|(signal, _)| *signal == name) {
            self.emit(chooser, *kind);
            return;
        }
        let a = FileLocation::from_path(&self.fixture.path("Documents/a.txt")).unwrap();
        match name {
            "selection-changed" | "update-preview" => {
                let _ = chooser.unselect_all();
                let _ = chooser.select_file(&a);
            }
            "current-folder-changed" => {
                flip.set(!flip.get());
                let folder = if flip.get() { "Desktop" } else { "Documents" };
                let launched = chooser
                    .set_current_folder(&self.fixture.path(folder))
                    .is_ok();
                self.wait(chooser, launched);
            }
            "file-activated" => drop(chooser.activate_file(&a)),
            "confirm-overwrite" => drop(chooser.emit_confirm_overwrite(&a)),
            _ => unreachable!("unknown signal {name}"),
        }
    }
}

fn bench(scene: &Scene) -> Bench<'_> {
    Bench {
        scene,
        stage: Stage::new(scene),
        fixture: Fixture::build("actions"),
    }
}

#[test]
fn file_chooser_widget_actions_change_folder_hidden_search_and_run_class_first_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let bench = bench(&scene);
        let mut sweep = Sweep::new("FileChooserWidget action effects");
        bench.chooser(|chooser| {
            sweep.check(
                "effect",
                "start",
                bench.state(chooser),
                table.want("effect|start").to_owned(),
            );
            for (name, kind) in ACTIONS {
                bench.emit(chooser, kind);
                sweep.check(
                    "effect",
                    name,
                    bench.state(chooser),
                    table.want(&format!("effect|{name}")).to_owned(),
                );
                if kind == FileChooserWidgetActionKind::SearchShortcut {
                    bench.emit(chooser, kind);
                    let want = table.want("effect|search-shortcut again").to_owned();
                    sweep.check(
                        "effect",
                        "search-shortcut again",
                        bench.state(chooser),
                        want,
                    );
                }
                if kind == FileChooserWidgetActionKind::UpFolder {
                    bench.emit(chooser, FileChooserWidgetActionKind::DownFolder);
                    let want = table.want("effect|down-folder after up").to_owned();
                    sweep.check("effect", "down-folder after up", bench.state(chooser), want);
                }
                if chooser.get_show_hidden() {
                    chooser.set_show_hidden(false).unwrap();
                }
                bench.reload(chooser);
            }
            let seen = Rc::new(Cell::new(false));
            let (sink, weak) = (seen.clone(), chooser.downgrade());
            chooser.connect_widget_action(FileChooserWidgetActionKind::ShowHidden, move |_| {
                sink.set(
                    weak.upgrade()
                        .is_some_and(|chooser| chooser.get_show_hidden()),
                );
            });
            bench.emit(chooser, FileChooserWidgetActionKind::ShowHidden);
            let got = format!("handler sees hidden={}", seen.get());
            sweep.check(
                "order",
                "show-hidden",
                got,
                table.want("order|show-hidden").to_owned(),
            );
        });
        sweep.finish();
    });
}

fn signal_names() -> impl Iterator<Item = &'static str> {
    ACTIONS
        .iter()
        .map(|(name, _)| *name)
        .chain(INTERFACE_SIGNALS)
}

#[test]
fn file_chooser_signals_live_and_self_disconnect_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let bench = bench(&scene);
        let mut sweep = Sweep::new("FileChooser signals live and self-off");
        bench.chooser(|chooser| {
            let flip = Cell::new(false);
            for name in signal_names() {
                let runs = Rc::new(Cell::new(0));
                let sink = runs.clone();
                let id = bench.connect(chooser, name, Rc::new(move || sink.set(sink.get() + 1)));
                bench.trigger(chooser, name, &flip);
                sweep.check(
                    name,
                    "live",
                    format!("{}", runs.get()),
                    table.want(&format!("signal|{name} live")).to_owned(),
                );
                Bench::disconnect(chooser, id);
                bench.reload(chooser);
                runs.set(0);
                let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
                let (sink, slot, weak) = (runs.clone(), own.clone(), chooser.downgrade());
                let id = bench.connect(
                    chooser,
                    name,
                    Rc::new(move || {
                        sink.set(sink.get() + 1);
                        if let (Some(id), Some(chooser)) = (slot.get(), weak.upgrade()) {
                            Bench::disconnect(&chooser, id);
                        }
                    }),
                );
                own.set(Some(id));
                bench.trigger(chooser, name, &flip);
                bench.trigger(chooser, name, &flip);
                let want = table.want(&format!("signal|{name} self-off")).to_owned();
                sweep.check(name, "self-off", format!("{}", runs.get()), want);
                if chooser.get_show_hidden() {
                    chooser.set_show_hidden(false).unwrap();
                }
                bench.reload(chooser);
            }
        });
        sweep.finish();
    });
}

#[test]
fn file_chooser_destroy_in_handler_retires_pending_handlers_and_silences_later_emissions() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let bench = bench(&scene);
        let mut sweep = Sweep::new("FileChooser signals destroy and after");
        for name in signal_names() {
            bench.chooser(|chooser| {
                let flip = Cell::new(false);
                let (runs, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
                let (sink, weak) = (runs.clone(), chooser.downgrade());
                bench.connect(
                    chooser,
                    name,
                    Rc::new(move || {
                        sink.set(sink.get() + 1);
                        if let Some(chooser) = weak.upgrade() {
                            chooser.widget().destroy();
                        }
                    }),
                );
                let sink = second.clone();
                bench.connect(chooser, name, Rc::new(move || sink.set(sink.get() + 1)));
                bench.trigger(chooser, name, &flip);
                let got = format!("{},{}", runs.get(), second.get());
                sweep.check(
                    name,
                    "destroy",
                    got,
                    table.want(&format!("signal|{name} destroy")).to_owned(),
                );
                runs.set(0);
                second.set(0);
                bench.trigger(chooser, name, &flip);
                let got = format!("{},{}", runs.get(), second.get());
                let key = format!("signal|{name} after");
                let want = table
                    .rows()
                    .find(|(row, _)| *row == key)
                    .map_or(DESTROYED_AFTER, |(_, value)| value);
                sweep.check(name, "after", got, want.to_owned());
            });
        }
        sweep.finish();
    });
}
