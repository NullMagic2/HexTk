//! Module: hex_toolkit.tests.verify_gtk.k06.app_chooser
//! Purpose: Sweep GtkAppChooserWidget, GtkAppChooserButton and GtkAppChooserDialog for
//! "text/plain" with no installed application through every phase, against GTK 3.24: the
//! widget's show-* flags and default text, the button's heading and items, the dialog's
//! heading, chooser, file and content type, with HexTk's terminal destroy rows named.
//! Created: 2026-11-23
//! Architecture: probes/app_chooser.out (V/probes/gtk-k06/app_chooser.c, run with XDG data dirs
//! holding no applications). HexTk's twin is an empty AppCatalog: no desktop file is read and
//! nothing can be launched; no test activates an application. The widget and button sit in a
//! scene toplevel; the dialog is its own toplevel.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::app_chooser::{
    AppCatalog, AppChooser, AppChooserButton, AppChooserCustomEntry, AppChooserDialog,
    AppChooserDialogFlags, AppChooserWidget,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/app_chooser.out");
const KEY_FIELDS: usize = 3;
const CONTENT_TYPE: &str = "text/plain";
const SETTLE: std::time::Duration = std::time::Duration::from_millis(20);
/// Writes HexTk refuses on a destroyed chooser (terminal destroy keeps the last state and
/// notifies nothing); GTK writes them into the disposed widget.
const DESTROYED_REFUSED: [&str; 9] = [
    "default-text",
    "show-all",
    "show-default",
    "show-fallback",
    "show-other",
    "show-recommended",
    "heading",
    "show-default-item",
    "show-dialog-item",
];
/// Open: HexTk's AppChooserButton is an inline button list, not a GtkComboBox (catalog
/// limits), so it has no combo "changed" signal and no "active" notify.
const COMBO_ROWS: [&str; 3] = ["show-default-item", "show-dialog-item", "custom items"];

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

type Get<T> = fn(&T) -> String;
type Set<T> = fn(&T);

struct Member<T> {
    name: &'static str,
    get: Get<T>,
    set: Option<Set<T>>,
}

fn member<T>(name: &'static str, get: Get<T>, set: Option<Set<T>>) -> Member<T> {
    Member { name, get, set }
}

fn widget_members() -> Vec<Member<AppChooserWidget>> {
    vec![
        member(
            "default-text",
            |w| text(w.get_default_text()),
            Some(|w| {
                let _ = w.set_default_text(Some("none here"));
            }),
        ),
        member(
            "show-all",
            |w| w.get_show_all().to_string(),
            Some(|w| {
                let _ = w.set_show_all(true);
            }),
        ),
        member(
            "show-default",
            |w| w.get_show_default().to_string(),
            Some(|w| {
                let _ = w.set_show_default(true);
            }),
        ),
        member(
            "show-fallback",
            |w| w.get_show_fallback().to_string(),
            Some(|w| {
                let _ = w.set_show_fallback(true);
            }),
        ),
        member(
            "show-other",
            |w| w.get_show_other().to_string(),
            Some(|w| {
                let _ = w.set_show_other(true);
            }),
        ),
        member(
            "show-recommended",
            |w| w.get_show_recommended().to_string(),
            Some(|w| {
                let _ = w.set_show_recommended(false);
            }),
        ),
        member("content-type", |w| text(w.get_content_type()), None),
        member("app-info", |w| app(w.get_app_info().is_some()), None),
        member(
            "refresh",
            |w| {
                let _ = w.refresh();
                app(w.get_app_info().is_some())
            },
            None,
        ),
    ]
}

fn app(present: bool) -> String {
    if present { "app" } else { "null" }.to_owned()
}

/// The button with the probe's custom-item-activated log (combo "changed" has no twin).
struct ButtonCtx {
    button: AppChooserButton,
    signals: Rc<RefCell<Vec<String>>>,
}

fn button_members() -> Vec<Member<ButtonCtx>> {
    vec![
        member(
            "heading",
            |b| text(b.button.get_heading()),
            Some(|b| {
                let _ = b.button.set_heading(Some("Pick"));
            }),
        ),
        member(
            "show-default-item",
            |b| b.button.get_show_default_item().to_string(),
            Some(|b| {
                let _ = b.button.set_show_default_item(true);
            }),
        ),
        member(
            "show-dialog-item",
            |b| b.button.get_show_dialog_item().to_string(),
            Some(|b| {
                let _ = b.button.set_show_dialog_item(true);
            }),
        ),
        member("content-type", |b| text(b.button.get_content_type()), None),
        member("app-info", |b| app(b.button.get_app_info().is_some()), None),
        member(
            "refresh",
            |b| {
                let _ = b.button.refresh();
                app(b.button.get_app_info().is_some())
            },
            None,
        ),
        member(
            "custom items",
            |b| {
                let button = &b.button;
                b.signals.borrow_mut().clear();
                let _ = button.append_separator();
                for (name, label) in [("x", "Ex"), ("y", "Why")] {
                    let _ = button.append_custom_item(AppChooserCustomEntry {
                        name: name.to_owned(),
                        label: Some(label.to_owned()),
                        icon: None,
                    });
                }
                for name in ["y", "y", "missing"] {
                    let _ = button.set_active_custom_item(name);
                }
                format!("[{}]", b.signals.borrow().join(","))
            },
            None,
        ),
    ]
}

fn dialog_members() -> Vec<Member<AppChooserDialog>> {
    vec![
        member(
            "heading",
            |d| text(d.get_heading()),
            Some(|d| {
                let _ = d.set_heading(Some("Pick"));
            }),
        ),
        member(
            "widget",
            |d| {
                if d.get_widget().is_some() {
                    "widget"
                } else {
                    "null"
                }
                .to_owned()
            },
            None,
        ),
        member(
            "gfile",
            |d| {
                if d.get_gfile().is_some() {
                    "file"
                } else {
                    "null"
                }
                .to_owned()
            },
            None,
        ),
        member("content-type", |d| text(d.get_content_type()), None),
        member("app-info", |d| app(d.get_app_info().is_some()), None),
    ]
}

fn expected(table: &ProbeTable, kind: &str, phase: Phase, name: &str) -> String {
    let gtk = table
        .want(&format!("{kind}|{}|{name}", phase.label()))
        .to_owned();
    if phase != Phase::Destroyed || !DESTROYED_REFUSED.contains(&name) {
        return gtk;
    }
    let default = gtk.split('|').next().unwrap().to_owned();
    format!("{default}|{default}|[]|{default}|[]")
}

/// One member row: default, then (for writable members) the write twice with notifies.
fn run_member<T>(member: &Member<T>, target: &T, widget: &WidgetState) -> String {
    let notes = Notes::watch(widget);
    let default = (member.get)(target);
    let Some(set) = member.set else {
        return default;
    };
    set(target);
    let after = (member.get)(target);
    let first = notes.take();
    set(target);
    format!(
        "{default}|{after}|{first}|{}|{}",
        (member.get)(target),
        notes.take()
    )
}

fn sweep_in_window<T: 'static>(
    title: &'static str,
    kind: &'static str,
    make: fn() -> (T, OwnedWidget, WidgetState),
    members: fn() -> Vec<Member<T>>,
    combo_rows: bool,
) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for member in members() {
                if COMBO_ROWS.contains(&member.name) != combo_rows {
                    continue;
                }
                let (target, owned, widget) = make();
                let _placed = scene.place(&owned, phase);
                scene.settle_for(SETTLE);
                let got = run_member(&member, &target, &widget);
                sweep.check(
                    member.name,
                    phase.label(),
                    got,
                    expected(&table, kind, phase, member.name),
                );
            }
        }
        sweep.finish();
    });
}

fn make_widget() -> (AppChooserWidget, OwnedWidget, WidgetState) {
    let chooser = AppChooserWidget::new(Some(CONTENT_TYPE), &AppCatalog::empty()).unwrap();
    let widget = chooser.widget();
    (chooser.clone(), OwnedWidget::new(chooser), widget)
}

fn make_button() -> (ButtonCtx, OwnedWidget, WidgetState) {
    let button = AppChooserButton::new(Some(CONTENT_TYPE), &AppCatalog::empty()).unwrap();
    let signals: Rc<RefCell<Vec<String>>> = Rc::default();
    let sink = signals.clone();
    button.connect_custom_item_activated(None, move |name| {
        sink.borrow_mut()
            .push(format!("custom-item-activated:{name}"));
    });
    let widget = button.widget();
    let owned = OwnedWidget::new(button.clone());
    (ButtonCtx { button, signals }, owned, widget)
}

fn widget_flags() -> Vec<Member<AppChooserWidget>> {
    widget_members()
        .into_iter()
        .filter(|m| m.set.is_some())
        .collect()
}

fn widget_reads() -> Vec<Member<AppChooserWidget>> {
    widget_members()
        .into_iter()
        .filter(|m| m.set.is_none())
        .collect()
}

#[test]
fn app_chooser_widget_flags_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_in_window(
        "app chooser widget flags",
        "widget",
        make_widget,
        widget_flags,
        false,
    );
}

#[test]
fn app_chooser_widget_type_info_and_refresh_read_like_gtk_in_every_phase() {
    sweep_in_window(
        "app chooser widget reads",
        "widget",
        make_widget,
        widget_reads,
        false,
    );
}

#[test]
fn app_chooser_button_heading_and_reads_follow_gtk_in_every_phase() {
    sweep_in_window(
        "app chooser button",
        "button",
        make_button,
        button_members,
        false,
    );
}

#[test]
#[ignore = "open: HexTk's AppChooserButton is not a GtkComboBox (no changed signal, no active notify)"]
fn app_chooser_button_items_and_combo_notifies_follow_gtk() {
    sweep_in_window(
        "app chooser button items",
        "button",
        make_button,
        button_members,
        true,
    );
}

#[test]
fn app_chooser_dialog_heading_chooser_and_reads_follow_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("app chooser dialog");
        for phase in Phase::ALL {
            for member in dialog_members() {
                // GTK crashes on a destroyed dialog's app info; the probe has no such row.
                if phase == Phase::Destroyed && member.name == "app-info" {
                    continue;
                }
                let parent = scene.window();
                let dialog = AppChooserDialog::new_for_content_type(
                    Some(&parent),
                    AppChooserDialogFlags::NONE,
                    CONTENT_TYPE,
                    &AppCatalog::empty(),
                    None,
                )
                .unwrap();
                let window = dialog.window();
                crate::gtk_k02_support::place_window(&scene, &window, phase);
                let got = run_member(&member, &dialog, &window.widget());
                let want = expected(&table, "dialog", phase, member.name);
                sweep.check(member.name, phase.label(), got, want);
                window.widget().destroy();
                parent.widget().destroy();
            }
        }
        sweep.finish();
    });
}
