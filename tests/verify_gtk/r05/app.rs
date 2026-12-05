//! Module: hex_toolkit.tests.verify_gtk.r05.app
//! Purpose: Check GtkAppChooserButton, Widget and Dialog against GTK 3.24 with fixture apps only:
//! custom-item-activated and application-selected/activated/populate-popup dispatch, reentrancy
//! and destroy; repeated accessor writes; null and unknown types; construct-only properties.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/app.out (V/probes/gtk2-r05/app.c): group|step|value. GTK's
//! apps are in-memory GAppInfos with a missing program injected into the chooser's store (GIO
//! hides desktop files whose program is missing); HexTk's twin is an explicit AppCatalog. Nothing
//! is launched. After handlers are connected last (HexTk's chooser signals have no after phase).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::app_chooser::{
    AppAssociations, AppCatalog, AppChooser, AppChooserButton, AppChooserButtonClass,
    AppChooserCustomEntry, AppChooserDialog, AppChooserDialogFlags, AppChooserWidget,
    AppChooserWidgetClass, AppInfo,
};
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/app.out");
const KEY_FIELDS: usize = 2;
const TEXT: &str = "text/plain";
const PARENT_TITLE: &str = "r05 chooser parent";
const ALPHA: &str = "Fixture alpha";
const BETA: &str = "Fixture beta";
/// GTK's refresh drops the injected rows (not in GIO); HexTk's catalog keeps its fixture apps
/// and selects the first again: the row is not compared.
const REFRESH: &str = "widget|refresh";
/// gtk_app_chooser_button_new refuses a NULL type, but g_object_new (GtkBuilder) builds a button
/// without one; HexTk's one constructor serves both and takes None.
const NULL_TYPE: (&str, &str) = ("button|new null type", "object");
/// GTK has no model after the destroy (-1); HexTk refuses the appends.
const APPEND_AFTER_DESTROY: (&str, &str) = ("button|append after destroy", "refused");

type Log = Rc<RefCell<Vec<String>>>;

fn note(log: &Log, entry: String) {
    log.borrow_mut().push(entry);
}

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn fixture_catalog() -> AppCatalog {
    let catalog = AppCatalog::empty();
    let apps = vec![
        AppInfo::new(
            "hextk-fixture-alpha.desktop",
            ALPHA,
            Some("/nonexistent/hextk-fixture-alpha"),
        )
        .unwrap(),
        AppInfo::new(
            "hextk-fixture-beta.desktop",
            BETA,
            Some("/nonexistent/hextk-fixture-beta"),
        )
        .unwrap(),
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

fn id_of(name: &str) -> &'static str {
    if name == ALPHA {
        "hextk-fixture-alpha.desktop"
    } else {
        "hextk-fixture-beta.desktop"
    }
}

fn app_name(app: Option<AppInfo>) -> String {
    app.map_or("null".to_owned(), |app| app.display_name)
}

struct ButtonLog(Log);

impl AppChooserButtonClass for ButtonLog {
    fn custom_item_activated(&self, _button: &AppChooserButton, name: &str) {
        note(&self.0, format!("class:{name}"));
    }
}

fn item(name: &str, label: &str) -> AppChooserCustomEntry {
    AppChooserCustomEntry {
        name: name.to_owned(),
        label: Some(label.to_owned()),
        icon: None,
    }
}

fn button_rows(scene: &Scene) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("button|{step}"), value));
    let log: Log = Rc::default();
    let b = AppChooserButton::with_class(
        Some(TEXT),
        &AppCatalog::empty(),
        Rc::new(ButtonLog(log.clone())),
    )
    .unwrap();
    let placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
    row("rows", format!("0 app:{}", app_name(b.get_app_info())));
    let appended = [
        b.append_separator().is_ok(),
        b.append_separator().is_ok(),
        b.append_custom_item(item("x", "Ex")).is_ok(),
        b.append_custom_item(item("y", "Why")).is_ok(),
        b.append_custom_item(item("x", "Again")).is_err(),
    ];
    assert_eq!(
        appended, [true; 5],
        "separators, two items, the duplicate refused"
    );
    for (tag, detail) in [("plain", None), ("detailed", Some("y")), ("after", None)] {
        let sink = log.clone();
        b.connect_custom_item_activated(detail, move |name| note(&sink, format!("{tag}:{name}")));
    }
    for (step, name) in [
        ("activate x", "x"),
        ("activate y", "y"),
        ("activate y again", "y"),
        ("activate missing", "missing"),
    ] {
        let _ = b.set_active_custom_item(name);
        row(step, take(&log));
    }
    row("app-info after custom", app_name(b.get_app_info()));
    b.widget().destroy();
    let _ = b.set_active_custom_item("x");
    row("activate after destroy", take(&log));
    drop(placed);
    let b = AppChooserButton::new(Some(TEXT), &AppCatalog::empty()).unwrap();
    let placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
    b.append_custom_item(item("x", "Ex")).unwrap();
    b.append_custom_item(item("y", "Why")).unwrap();
    let weak = Rc::new(RefCell::new(None::<AppChooserButton>));
    let target = weak.clone();
    let sink = log.clone();
    b.connect_custom_item_activated(None, move |name| {
        note(&sink, format!("nest:{name}"));
        let button = target.borrow().clone();
        if let (Some(button), "x") = (button, name.as_str()) {
            let _ = button.set_active_custom_item("y");
        }
    });
    let sink = log.clone();
    b.connect_custom_item_activated(None, move |name| note(&sink, format!("late:{name}")));
    weak.replace(Some(b.clone()));
    let _ = b.set_active_custom_item("x");
    weak.replace(None);
    row("nested activation", take(&log));
    drop(placed);
    // The first handler destroys the button, reached through a hook cleared afterwards.
    let b = AppChooserButton::new(Some(TEXT), &AppCatalog::empty()).unwrap();
    let _placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
    b.append_custom_item(item("x", "Ex")).unwrap();
    let hook = Rc::new(RefCell::new(Some(b.clone())));
    let target = hook.clone();
    let sink = log.clone();
    b.connect_custom_item_activated(None, move |name| {
        note(&sink, format!("destroy:{name}"));
        let button = target.borrow().clone();
        if let Some(button) = button {
            button.widget().destroy();
        }
    });
    let sink = log.clone();
    b.connect_custom_item_activated(None, move |name| note(&sink, format!("late:{name}")));
    log.borrow_mut().clear();
    let _ = b.set_active_custom_item("x");
    hook.replace(None);
    row("destroying handler", take(&log));
    let refused = b.append_custom_item(item("z", "Zed")).is_err() && b.append_separator().is_err();
    row(
        APPEND_AFTER_DESTROY.0.trim_start_matches("button|"),
        if refused { "refused" } else { "accepted" }.to_owned(),
    );
    let b = AppChooserButton::new(Some(TEXT), &AppCatalog::empty()).unwrap();
    let notes = Notes::watch(&b.widget());
    let head = |b: &AppChooserButton| {
        b.get_heading()
            .map_or("null".to_owned(), |h| format!("'{h}'"))
    };
    let mut out = vec![head(&b)];
    for value in [Some(""), Some(""), Some("Pick"), Some("Pick"), None] {
        let _ = b.set_heading(value);
        out.push(format!("{}{}", head(&b), notes.take()));
    }
    row("heading", out.join(" "));
    type Get = fn(&AppChooserButton) -> bool;
    type Set = fn(&AppChooserButton, bool) -> Result<(), hex_toolkit::app_chooser::AppChooserError>;
    let flags: [(&str, Get, Set); 2] = [
        (
            "show-default-item",
            AppChooserButton::get_show_default_item,
            AppChooserButton::set_show_default_item,
        ),
        (
            "show-dialog-item",
            AppChooserButton::get_show_dialog_item,
            AppChooserButton::set_show_dialog_item,
        ),
    ];
    for (name, get, set) in flags {
        let default = get(&b);
        let mut out = vec![u8::from(default).to_string()];
        for value in [!default, !default, default] {
            let _ = set(&b, value);
            out.push(format!("{}{}", u8::from(get(&b)), notes.take()));
        }
        row(name, out.join(" "));
    }
    let made = AppChooserButton::new(None, &AppCatalog::empty());
    row(
        "new null type",
        if made.is_ok() { "object" } else { "refused" }.to_owned(),
    );
    let unknown =
        AppChooserButton::new(Some("application/x-hextk-unknown"), &AppCatalog::empty()).unwrap();
    row(
        "new unknown type",
        format!("rows:0 app:{}", app_name(unknown.get_app_info())),
    );
    drop(row);
    rows
}

struct WidgetLog(Log);

impl AppChooserWidgetClass for WidgetLog {
    fn application_selected(&self, _w: &AppChooserWidget, app: &AppInfo) {
        note(&self.0, format!("class-selected:{}", app.display_name));
    }
    fn application_activated(&self, _w: &AppChooserWidget, app: &AppInfo) {
        note(&self.0, format!("class-activated:{}", app.display_name));
    }
    fn populate_popup(&self, _w: &AppChooserWidget, app: &AppInfo, _menu: &Menu) {
        note(&self.0, format!("class-popup:{}", app.display_name));
    }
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

fn widget_rows(scene: &Scene) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("widget|{step}"), value));
    let log: Log = Rc::default();
    let catalog = fixture_catalog();
    let w = AppChooserWidget::with_class(Some(TEXT), &catalog, Rc::new(WidgetLog(log.clone())))
        .unwrap();
    let placed = scene.place(&OwnedWidget::new(w.clone()), Phase::Mapped);
    row("apps", apps(&w));
    // As the probe: every scenario starts from beta selected.
    let _ = w.select_application(id_of(BETA));
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("plain-selected:{}", app.display_name));
    });
    let sink = log.clone();
    w.connect_application_activated(move |app| {
        note(&sink, format!("plain-activated:{}", app.display_name));
    });
    let sink = log.clone();
    w.connect_populate_popup(move |(app, menu)| {
        note(&sink, format!("plain-popup:{}", app.display_name));
        note(&sink, format!("items:{}", menu.shell().items().len()));
    });
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("after-selected:{}", app.display_name));
    });
    log.borrow_mut().clear();
    let _ = w.select_application(id_of(ALPHA));
    row(
        "select alpha",
        format!("{} app:{}", take(&log), app_name(w.get_app_info())),
    );
    let _ = w.select_application(id_of(ALPHA));
    row("select alpha again", take(&log));
    let _ = w.select_application(id_of(BETA));
    row("select beta", take(&log));
    let _ = w.activate_application(id_of(ALPHA));
    row(
        "activate alpha",
        format!("{} app:{}", take(&log), app_name(w.get_app_info())),
    );
    // GTK's secondary press emits populate-popup, then the tree view selects the pressed row.
    let environment = MenuEnvironment::default();
    let menu = Menu::new(&environment).unwrap();
    let _ = w.populate_popup(id_of(BETA), &menu);
    let _ = w.select_application(id_of(BETA));
    row(
        "secondary press beta",
        format!("{} app:{}", take(&log), app_name(w.get_app_info())),
    );
    let _ = w.refresh();
    row(
        "refresh",
        format!(
            "{} apps:none app:{}",
            take(&log),
            app_name(w.get_app_info())
        ),
    );
    w.widget().destroy();
    let _ = w.activate_application(id_of(ALPHA));
    row("activate after destroy", take(&log));
    drop(placed);
    let w = AppChooserWidget::new(Some(TEXT), &catalog).unwrap();
    let _placed = scene.place(&OwnedWidget::new(w.clone()), Phase::Mapped);
    let _ = w.select_application(id_of(BETA));
    let target = Rc::new(RefCell::new(Some(w.clone())));
    let hook = target.clone();
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("nest-selected:{}", app.display_name));
        let chooser = hook.borrow().clone();
        if let Some(chooser) = chooser {
            if app.display_name == ALPHA {
                let _ = chooser.select_application(id_of(BETA));
            }
        }
    });
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("late-selected:{}", app.display_name));
    });
    let _ = w.select_application(id_of(ALPHA));
    target.replace(None);
    row(
        "nested selection",
        format!("{} app:{}", take(&log), app_name(w.get_app_info())),
    );
    let w = AppChooserWidget::new(Some(TEXT), &catalog).unwrap();
    let _placed2 = scene.place(&OwnedWidget::new(w.clone()), Phase::Mapped);
    let _ = w.select_application(id_of(BETA));
    let hook = Rc::new(RefCell::new(Some(w.clone())));
    let target = hook.clone();
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("destroy-selected:{}", app.display_name));
        let chooser = target.borrow().clone();
        if let Some(chooser) = chooser {
            chooser.widget().destroy();
        }
    });
    let sink = log.clone();
    w.connect_application_selected(move |app| {
        note(&sink, format!("late-selected:{}", app.display_name));
    });
    log.borrow_mut().clear();
    let _ = w.select_application(id_of(ALPHA));
    hook.replace(None);
    row("destroying selection handler", take(&log));
    // Accessors on a chooser without applications, as GTK's registry has none.
    let w = AppChooserWidget::new(Some(TEXT), &AppCatalog::empty()).unwrap();
    let notes = Notes::watch(&w.widget());
    let text = |w: &AppChooserWidget| {
        w.get_default_text()
            .map_or("null".to_owned(), |t| format!("'{t}'"))
    };
    let mut out = vec![w.get_default_text().unwrap_or_else(|| "null".to_owned())];
    for value in [Some(""), Some(""), Some("None"), None] {
        let _ = w.set_default_text(value);
        out.push(format!("{}{}", text(&w), notes.take()));
    }
    row("default-text", out.join(" "));
    type Get = fn(&AppChooserWidget) -> bool;
    type Set = fn(&AppChooserWidget, bool) -> Result<(), hex_toolkit::app_chooser::AppChooserError>;
    let flags: [(&str, Get, Set); 5] = [
        (
            "show-all",
            AppChooserWidget::get_show_all,
            AppChooserWidget::set_show_all,
        ),
        (
            "show-default",
            AppChooserWidget::get_show_default,
            AppChooserWidget::set_show_default,
        ),
        (
            "show-fallback",
            AppChooserWidget::get_show_fallback,
            AppChooserWidget::set_show_fallback,
        ),
        (
            "show-other",
            AppChooserWidget::get_show_other,
            AppChooserWidget::set_show_other,
        ),
        (
            "show-recommended",
            AppChooserWidget::get_show_recommended,
            AppChooserWidget::set_show_recommended,
        ),
    ];
    for (name, get, set) in flags {
        let default = get(&w);
        let mut out = vec![u8::from(default).to_string()];
        for value in [!default, !default, default] {
            let _ = set(&w, value);
            out.push(format!("{}{}", u8::from(get(&w)), notes.take()));
        }
        row(name, out.join(" "));
    }
    let _ = w.set_show_recommended(false);
    row("apps without recommended", apps(&w));
    let _ = w.set_show_all(true);
    row("apps with show-all", apps(&w));
    let n = AppChooserWidget::new(None, &AppCatalog::empty()).unwrap();
    let kind = n.get_content_type().unwrap_or_else(|| "null".to_owned());
    row("new null type", format!("type:{kind} apps:{}", apps(&n)));
    let u =
        AppChooserWidget::new(Some("application/x-hextk-unknown"), &AppCatalog::empty()).unwrap();
    row("new unknown type", format!("apps:{}", apps(&u)));
    // content-type is construct-only: HexTk has no writer, so the type and notifies stay.
    let notes = Notes::watch(&u.widget());
    let kind = u.get_content_type().unwrap_or_default();
    row("content-type write", format!("{kind}{}", notes.take()));
    drop(row);
    rows
}

fn dialog_rows(scene: &Scene) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("dialog|{step}"), value));
    let parent = scene.window();
    parent.set_title(Some(PARENT_TITLE)).unwrap();
    let d = AppChooserDialog::new_for_content_type(
        Some(&parent),
        AppChooserDialogFlags::NONE,
        TEXT,
        &AppCatalog::empty(),
        None,
    )
    .unwrap();
    let transient = d
        .window()
        .transient_for()
        .is_some_and(|t| t.title().as_deref() == Some(PARENT_TITLE));
    row(
        "new_for_content_type",
        format!(
            "widget:{} type:{} transient:{}",
            if d.get_widget().is_some() {
                "widget"
            } else {
                "null"
            },
            d.get_content_type().unwrap_or_default(),
            if transient { "parent" } else { "other" }
        ),
    );
    let notes = Notes::watch(&d.window().widget());
    let head = |d: &AppChooserDialog| {
        d.get_heading()
            .map_or("null".to_owned(), |h| format!("'{h}'"))
    };
    let mut out = vec![d.get_heading().unwrap_or_else(|| "null".to_owned())];
    for value in [Some(""), Some(""), Some("Pick"), Some("Pick"), None] {
        let _ = d.set_heading(value);
        out.push(format!("{}{}", head(&d), notes.take()));
    }
    row("heading", out.join(" "));
    let before = if d.get_gfile().is_some() {
        "file"
    } else {
        "null"
    };
    let _ = d.set_property("gfile", Some("/nonexistent/a.txt"));
    let after = if d.get_gfile().is_some() {
        "file"
    } else {
        "null"
    };
    row("gfile write", format!("{before}>{after}{}", notes.take()));
    d.window().widget().destroy();
    parent.widget().destroy();
    drop(row);
    rows
}

fn sweep(title: &'static str, group: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let rows = match group {
            "button" => button_rows(&scene),
            "widget" => widget_rows(&scene),
            _ => dialog_rows(&scene),
        };
        let mut sweep = Sweep::new(title);
        for (key, got) in rows {
            let want = if key == APPEND_AFTER_DESTROY.0 {
                APPEND_AFTER_DESTROY.1.to_owned()
            } else if key == NULL_TYPE.0 {
                NULL_TYPE.1.to_owned()
            } else {
                table.want(&key).to_owned()
            };
            if key == REFRESH {
                continue;
            }
            sweep.check(&key, group, got, want);
        }
        sweep.finish();
    });
}

#[test]
fn app_chooser_button_custom_items_dispatch_and_destroy_like_gtk() {
    sweep("app chooser button", "button");
}

#[test]
fn app_chooser_widget_signals_dispatch_reenter_and_end_at_destroy_like_gtk() {
    sweep("app chooser widget", "widget");
}

#[test]
fn app_chooser_dialog_heading_widget_and_construct_only_file_follow_gtk() {
    sweep("app chooser dialog", "dialog");
}
