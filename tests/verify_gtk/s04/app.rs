//! Module: hex_toolkit.tests.verify_gtk.s04.app
//! Purpose: Check the app choosers against GTK 3.24 with fixture data only: AppChooserDialog
//! built from a text file, an empty file, a folder and a missing file; the button's
//! show-default-item / show-dialog-item in every phase; refresh without applications; the
//! populate_popup / application_activated class methods and reentrant handlers.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/app4.out (V/probes/gtk3-s04/app4.c). File types come
//! from the project fixture data/ (GTK: the probe fixture, system MIME data); apps are an
//! explicit AppCatalog (GTK: injected in-memory GAppInfos). populate_popup / activate_application
//! stand for the secondary press and double click; a hidden chooser takes no input (no rows).

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::app_chooser::{
    AppAssociations, AppCatalog, AppChooser, AppChooserButton, AppChooserCustomEntry,
    AppChooserDialog, AppChooserDialogFlags, AppChooserWidget, AppChooserWidgetClass, AppInfo,
};
use hex_toolkit::file_chooser::FileLocation;
use hex_toolkit::file_filter::{FilterMimeSearchPath, FilterMimeService};
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::uri_launcher::DesktopDirectories;
use hex_toolkit::widget_object::OwnedWidget;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/app4.out");
const TEXT: &str = "text/plain";
const UNKNOWN: &str = "application/x-hextk-unknown";
const ALPHA: &str = "Fixture alpha";
const BETA: &str = "Fixture beta";
const ALPHA_ID: &str = "hextk-fixture-alpha.desktop";
const BETA_ID: &str = "hextk-fixture-beta.desktop";
/// GTK's disposed button takes the flag writes and notifies; HexTk's destroyed button refuses
/// them (terminal destroy), keeping false and silent.
const DESTROYED_FLAG: &str = "0[]";
/// GTK crashes reading an invalid sort iter for a row past the end; HexTk refuses the unknown
/// application.
const MISSING_ROW: &str = "crash";

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/s04/data")
}

fn fixture_catalog() -> AppCatalog {
    let catalog = AppCatalog::empty();
    let apps = vec![
        AppInfo::new(ALPHA_ID, ALPHA, Some("/nonexistent/hextk-fixture-alpha")).unwrap(),
        AppInfo::new(BETA_ID, BETA, Some("/nonexistent/hextk-fixture-beta")).unwrap(),
    ];
    let mut links = BTreeMap::new();
    links.insert(
        TEXT.to_owned(),
        AppAssociations {
            description: None,
            default: None,
            recommended: apps.iter().map(|app| app.id.clone()).collect(),
            fallback: Vec::new(),
        },
    );
    catalog.replace(apps, links).unwrap();
    catalog
}

#[test]
fn app_chooser_dialog_new_types_files_folders_and_missing_files_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("app chooser dialog constructor");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let data = data_dir();
        let catalog = AppCatalog::from_desktop_files(DesktopDirectories {
            config: Vec::new(),
            data: vec![data.clone()],
            desktops: Vec::new(),
        });
        let search = FilterMimeSearchPath::from_mime_directories(&[data.join("mime")]).unwrap();
        let mime = FilterMimeService::new(search).get_snapshot().unwrap();
        let mut parent = scene.window();
        let files = data.join("files");
        let cases = [
            ("text file", "a.txt", true, AppChooserDialogFlags::NONE),
            (
                "empty file",
                "empty.txt",
                false,
                AppChooserDialogFlags::MODAL,
            ),
            (
                "folder",
                "sub",
                true,
                AppChooserDialogFlags::DESTROY_WITH_PARENT,
            ),
            (
                "missing file",
                "missing.txt",
                false,
                AppChooserDialogFlags::NONE,
            ),
        ];
        for (name, file, with_parent, flags) in cases {
            let location = FileLocation::from_path(&files.join(file)).unwrap();
            let owner = with_parent.then_some(&parent);
            let d = AppChooserDialog::new(owner, flags, &location, &catalog, &mime).unwrap();
            let gfile = d.get_gfile().map_or("null", |f| {
                if f.path() == location.path() {
                    "same"
                } else {
                    "other"
                }
            });
            let chooser = d.get_widget();
            let got = format!(
                "gfile:{gfile} type:{} widget:{} widget-type:{} modal:{} transient:{}",
                d.get_content_type().unwrap_or_else(|| "null".to_owned()),
                if chooser.is_some() { "widget" } else { "null" },
                chooser
                    .and_then(|c| c.get_content_type())
                    .unwrap_or_else(|| "null".to_owned()),
                u8::from(d.window().get_modal()),
                if d.window().transient_for().is_some() {
                    "parent"
                } else {
                    "none"
                }
            );
            rows.check("dialog", "new", name, got);
            let (state, step) = if flags == AppChooserDialogFlags::DESTROY_WITH_PARENT {
                parent.widget().destroy();
                ("destroyed", "with parent")
            } else {
                d.window().widget().destroy();
                ("destroyed", name)
            };
            let widget = if d.get_widget().is_some() {
                "widget"
            } else {
                "null"
            };
            rows.check("dialog", state, step, format!("widget:{widget}"));
            if step == "with parent" {
                parent = scene.window();
            }
        }
        parent.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn app_chooser_button_item_flags_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("app chooser button flags");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let b = AppChooserButton::new(Some(TEXT), &AppCatalog::empty()).unwrap();
            let _placed = scene.place(&OwnedWidget::new(b.clone()), phase);
            let notes = Notes::watch(&b.widget());
            // The property write is GObject's route to the same setter: one row each.
            let steps: [(&str, fn(&AppChooserButton) -> bool, bool, bool); 4] = [
                (
                    "set_show_default_item true",
                    AppChooserButton::get_show_default_item,
                    true,
                    true,
                ),
                (
                    "show-default-item write false",
                    AppChooserButton::get_show_default_item,
                    true,
                    false,
                ),
                (
                    "set_show_dialog_item true",
                    AppChooserButton::get_show_dialog_item,
                    false,
                    true,
                ),
                (
                    "show-dialog-item write false",
                    AppChooserButton::get_show_dialog_item,
                    false,
                    false,
                ),
            ];
            for (step, get, default_item, value) in steps {
                let _ = if default_item {
                    b.set_show_default_item(value)
                } else {
                    b.set_show_dialog_item(value)
                };
                let got = format!("{}{}", u8::from(get(&b)), notes.take());
                if phase == Phase::Destroyed && value {
                    rows.check_named("flags", state, step, &got, DESTROYED_FLAG);
                } else if phase == Phase::Destroyed {
                    // After the refused true write, GTK's false write notifies; HexTk's stays.
                    rows.check_named("flags", state, step, &got, DESTROYED_FLAG);
                } else {
                    rows.check("flags", state, step, got);
                }
            }
        }
        sweep.finish();
    });
}

fn apps(widget: &AppChooserWidget) -> String {
    let names: Vec<String> = widget
        .rows()
        .into_iter()
        .map(|row| row.app.display_name)
        .collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(",")
    }
}

fn app_name(app: Option<AppInfo>) -> String {
    app.map_or("null".to_owned(), |app| app.display_name)
}

#[test]
fn app_chooser_refresh_without_applications_keeps_choosers_empty_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("app chooser refresh");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let empty = AppCatalog::empty();
        let u = AppChooserWidget::new(Some(UNKNOWN), &empty).unwrap();
        let placed = scene.place(&OwnedWidget::new(u.clone()), Phase::Mapped);
        let shown =
            |w: &AppChooserWidget| format!("apps:{} app:{}", apps(w), app_name(w.get_app_info()));
        let _ = u.refresh();
        rows.check("refresh", "widget", "unknown type", shown(&u));
        let _ = u.refresh();
        rows.check("refresh", "widget", "unknown type twice", shown(&u));
        let _ = u.set_show_all(true);
        let _ = u.refresh();
        rows.check("refresh", "widget", "unknown type show-all", shown(&u));
        drop(placed);
        let n = AppChooserWidget::new(None, &empty).unwrap();
        let _ = n.refresh();
        rows.check("refresh", "widget", "null type", shown(&n));
        let b = AppChooserButton::new(Some(UNKNOWN), &empty).unwrap();
        let _placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
        let _ = b.refresh();
        let got = format!("app:{}", app_name(b.get_app_info()));
        rows.check("refresh", "button", "unknown type", got);
        b.append_custom_item(AppChooserCustomEntry {
            name: "x".to_owned(),
            label: Some("Ex".to_owned()),
            icon: None,
        })
        .unwrap();
        let log = Log::default();
        let sink = log.clone();
        b.connect_custom_item_activated(None, move |name| sink.push(format!("custom:{name}")));
        let _ = b.refresh();
        let _ = b.set_active_custom_item("x");
        let activated = u8::from(log.take() != "[]");
        let got = format!("activated:{activated} app:{}", app_name(b.get_app_info()));
        rows.check("refresh", "button", "custom item after refresh", got);
        sweep.finish();
    });
}

/// app4.c LogWidget: the populate_popup (with the menu's item count) and
/// application_activated class methods log.
struct WidgetLog(Log);

impl AppChooserWidgetClass for WidgetLog {
    fn application_activated(&self, _w: &AppChooserWidget, app: &AppInfo) {
        self.0.push(format!("class-activated:{}", app.display_name));
    }

    fn populate_popup(&self, _w: &AppChooserWidget, app: &AppInfo, menu: &Menu) {
        let items = menu.shell().items().len();
        self.0
            .push(format!("class-popup:{}:{items}", app.display_name));
    }
}

fn log_widget(scene: &Scene, phase: Phase, log: &Log) -> (AppChooserWidget, crate::sweep::Placed) {
    let w = AppChooserWidget::with_class(
        Some(TEXT),
        &fixture_catalog(),
        Rc::new(WidgetLog(log.clone())),
    )
    .unwrap();
    let placed = scene.place(&OwnedWidget::new(w.clone()), phase);
    (w, placed)
}

fn plain_popup(log: &Log, tag: &'static str) -> impl Fn(&(AppInfo, Menu)) + 'static {
    let sink = log.clone();
    move |(app, menu)| {
        let items = menu.shell().items().len();
        sink.push(format!("{tag}-popup:{}:{items}", app.display_name));
    }
}

/// The probe's secondary press: populate-popup on a fresh menu, then the row is selected.
fn secondary_press(w: &AppChooserWidget, id: &str) {
    let menu = Menu::new(&MenuEnvironment::default()).unwrap();
    let _ = w.populate_popup(id, &menu);
    let _ = w.select_application(id);
}

fn id_of(name: &str) -> &'static str {
    if name == ALPHA { ALPHA_ID } else { BETA_ID }
}

#[test]
fn app_chooser_popup_and_activation_class_methods_follow_mapped_and_destroyed_choosers() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("app chooser popup and activation");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in [Phase::Mapped, Phase::Destroyed] {
            let state = phase.label();
            let log = Log::default();
            let (w, _placed) = log_widget(&scene, phase, &log);
            w.connect_populate_popup(plain_popup(&log, "plain"));
            let sink = log.clone();
            w.connect_application_activated(move |app| {
                sink.push(format!("plain-activated:{}", app.display_name))
            });
            log.clear();
            if phase != Phase::Destroyed {
                secondary_press(&w, BETA_ID);
            }
            rows.check("popup", state, "secondary press beta", log.take());
            let _ = w.activate_application(ALPHA_ID);
            rows.check("activated", state, "activate alpha", log.take());
        }
        let log = Log::default();
        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let refused = w
            .activate_application("hextk-fixture-missing.desktop")
            .is_err();
        let got = if refused { MISSING_ROW } else { "accepted" };
        rows.check("activated", "mapped", "activate missing row", got);
        sweep.finish();
    });
}

#[test]
fn app_chooser_popup_and_activation_handlers_reenter_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("app chooser reentrant handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let sink = log.clone();
        w.connect_populate_popup(move |(app, menu)| {
            sink.push(format!("add-popup:{}", app.display_name));
            let _ = menu
                .shell()
                .append(&MenuItem::new_with_label("Extra").unwrap());
        });
        w.connect_populate_popup(plain_popup(&log, "late"));
        log.clear();
        secondary_press(&w, BETA_ID);
        rows.check("popre", "mapped", "handler adds an item", log.take());

        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, id, target) = (log.clone(), slot.clone(), w.clone());
        let handler = w.connect_populate_popup(move |(app, _)| {
            sink.push(format!("once-popup:{}", app.display_name));
            if let Some(handler) = id.take() {
                target.disconnect(handler);
            }
        });
        slot.set(Some(handler));
        w.connect_populate_popup(plain_popup(&log, "late"));
        log.clear();
        secondary_press(&w, BETA_ID);
        rows.check("popre", "mapped", "handler disconnects itself", log.take());
        secondary_press(&w, ALPHA_ID);
        rows.check("popre", "mapped", "after self disconnect", log.take());

        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let sink = log.clone();
        w.connect_populate_popup(move |(app, _)| {
            sink.push(format!("destroy-popup:{}", app.display_name));
        });
        let target = w.clone();
        w.connect_populate_popup(move |_| target.widget().destroy());
        w.connect_populate_popup(plain_popup(&log, "late"));
        log.clear();
        secondary_press(&w, BETA_ID);
        rows.check("popre", "mapped", "handler destroys", log.take());

        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let (sink, target) = (log.clone(), w.clone());
        w.connect_application_activated(move |app| {
            sink.push(format!("nest-activated:{}", app.display_name));
            if app.display_name == ALPHA {
                let _ = target.activate_application(id_of(BETA));
            }
        });
        let sink = log.clone();
        w.connect_application_activated(move |app| {
            sink.push(format!("late-activated:{}", app.display_name))
        });
        log.clear();
        let _ = w.activate_application(ALPHA_ID);
        rows.check("actre", "mapped", "handler activates another", log.take());

        let (w, _placed) = log_widget(&scene, Phase::Mapped, &log);
        let (sink, target) = (log.clone(), w.clone());
        w.connect_application_activated(move |app| {
            sink.push(format!("destroy-activated:{}", app.display_name));
            target.widget().destroy();
        });
        let sink = log.clone();
        w.connect_application_activated(move |app| {
            sink.push(format!("late-activated:{}", app.display_name))
        });
        log.clear();
        let _ = w.activate_application(ALPHA_ID);
        rows.check("actre", "mapped", "handler destroys", log.take());
        sweep.finish();
    });
}
