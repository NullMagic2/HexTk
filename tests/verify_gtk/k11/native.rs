//! Module: hex_toolkit.tests.verify_gtk.k11.native
//! Purpose: Sweep GtkNativeDialog through GtkFileChooserNative's fallback dialog (title, modal,
//! transient-for, labels, show, hide, response, run and their notifies, destroyed refusals),
//! GtkFileChooserButton and GtkFileChooserDialog parts and GtkMountOperation's parent and screen.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/native.out (V/probes/gtk-k11/native.c, portal off).
//! Every chooser uses the fixture's explicit desktop places; no mount is ever asked.

use crate::fixture::on_scenario_stack;
use crate::gtk_k11_support::{Fixture, KEY_FIELDS, system_mime};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::file_chooser::{
    FileChooserAction, FileChooserButton, FileChooserButtonProperty, FileChooserDialog,
    FileChooserNative, FileChooserNativeProperty,
};
use hex_toolkit::mount_operation::{MountOperation, MountProperty};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/native.out");
const SHOW_SETTLE: Duration = Duration::from_millis(200);
/// Terminal destroy: a destroyed native dialog refuses writes and show and emits nothing; GTK's
/// disposed GtkFileChooserNative still stores the title, modality and label and turns visible.
const DESTROYED_SET: &str =
    "title=Pick modal=false visible=false parent=null accept=_Pick cancel=null []";
const DESTROYED_SHOW: &str =
    "title=Pick modal=false visible=false parent=null accept=_Pick cancel=null responses=0 []";

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn watch(native: &FileChooserNative) -> Self {
        let log = Self::default();
        let sink = log.clone();
        native
            .native_dialog()
            .connect_notify(move |name| sink.0.borrow_mut().push(name));
        let sink = log.clone();
        native.connect_notify(move |event| {
            let name = match event.property {
                FileChooserNativeProperty::AcceptLabel => "accept-label",
                FileChooserNativeProperty::CancelLabel => "cancel-label",
            };
            sink.0.borrow_mut().push(name);
        });
        log
    }

    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

/// The label of a dialog action button (Button::label of the admitted widget).
fn button_label(widget: &hex_toolkit::widget_object::OwnedWidget) -> String {
    widget
        .downcast_ref::<hex_toolkit::widget::Button>()
        .map_or("other".to_owned(), |button| button.label())
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn state(native: &FileChooserNative) -> String {
    let dialog = native.native_dialog();
    format!(
        "title={} modal={} visible={} parent={} accept={} cancel={}",
        dialog
            .get_title()
            .map_or("null".to_owned(), |title| title.to_string()),
        dialog.get_modal(),
        dialog.get_visible(),
        if dialog.get_transient_for().is_some() {
            "window"
        } else {
            "null"
        },
        text(native.get_accept_label()),
        text(native.get_cancel_label())
    )
}

fn native(scene: &Scene, fixture: &Fixture) -> FileChooserNative {
    let context = scene.runtime().context();
    let native = FileChooserNative::with_desktop(
        Some("Pick"),
        None,
        FileChooserAction::Open,
        context,
        system_mime(),
        fixture.desktop(),
    )
    .unwrap();
    native.set_accept_label(Some("_Pick"));
    native
}

#[test]
fn native_dialog_properties_show_hide_response_and_run_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let fixture = Fixture::build("native");
        let mut sweep = Sweep::new("NativeDialog through FileChooserNative");
        let n = native(&scene, &fixture);
        let d = n.native_dialog();
        let log = Log::watch(&n);
        let responses = Rc::new(Cell::new(0));
        let last = Rc::new(Cell::new(0));
        let (sink, value) = (responses.clone(), last.clone());
        d.connect_response(move |(_, response)| {
            sink.set(sink.get() + 1);
            value.set(response.value());
        });
        let mut row = |case: &str, got: String| {
            sweep.check(
                "NativeDialog",
                case,
                got,
                table.want(&format!("native|{case}")).to_owned(),
            );
        };
        row("new", state(&n));
        let twice = |set: &dyn Fn()| {
            set();
            let first = log.take();
            set();
            format!("{} {first} {}", state(&n), log.take())
        };
        row("set_title", twice(&|| drop(d.set_title(Some("Other")))));
        row("set_modal", twice(&|| drop(d.set_modal(true))));
        let parent = scene.window();
        row(
            "set_transient_for",
            twice(&|| drop(d.set_transient_for(Some(&parent)))),
        );
        let _ = d.set_transient_for(None);
        log.take();
        row(
            "set_accept_label",
            twice(&|| n.set_accept_label(Some("_Go"))),
        );
        row(
            "set_cancel_label",
            twice(&|| n.set_cancel_label(Some("_Stop"))),
        );
        n.set_cancel_label(None);
        row(
            "set_cancel_label null",
            format!("{} {}", state(&n), log.take()),
        );
        let _ = n.show();
        scene.settle_for(SHOW_SETTLE);
        let shown = n.fallback_dialog().window().widget().is_visible();
        row(
            "show",
            format!(
                "{} {} fallback={}",
                state(&n),
                log.take(),
                if shown { "dialog" } else { "null" }
            ),
        );
        let _ = n.show();
        row("show again", format!("{} {}", state(&n), log.take()));
        let fallback = n.fallback_dialog();
        let label = |id| {
            fallback
                .dialog()
                .get_widget_for_response(id)
                .map_or("null".to_owned(), |button| button_label(&button))
        };
        let window = fallback.window();
        let got = format!(
            "accept={} cancel={} title={} modal={}",
            label(ResponseId::ACCEPT),
            label(ResponseId::CANCEL),
            window
                .title()
                .map_or("null".to_owned(), |title| title.to_string()),
            window.get_modal()
        );
        row("fallback buttons", got);
        responses.set(0);
        let _ = fallback.dialog().response(ResponseId::CANCEL);
        scene.settle_for(Duration::from_millis(100));
        let got = format!(
            "{} responses={} last={} {}",
            state(&n),
            responses.get(),
            last.get(),
            log.take()
        );
        row("response cancel", got);
        let _ = n.hide();
        row("hide hidden", format!("{} {}", state(&n), log.take()));
        let _ = n.show();
        scene.settle_for(SHOW_SETTLE);
        log.take();
        let _ = n.hide();
        row(
            "hide shown",
            format!("{} responses={} {}", state(&n), responses.get(), log.take()),
        );
        responses.set(0);
        let _ = d.set_modal(false);
        log.take();
        let main_loop = scene.runtime().main_loop();
        let respond = fallback.dialog();
        let source = main_loop.timeout_add(150, move || {
            let _ = respond.response(ResponseId::CANCEL);
            false
        });
        assert!(source.is_ok(), "the response timeout is queued");
        let result = d.run(&main_loop).map_or(0, |response| response.value());
        row(
            "run",
            format!(
                "{result} {} responses={} {}",
                state(&n),
                responses.get(),
                log.take()
            ),
        );
        n.destroy().unwrap();
        sweep.finish();
    });
}

#[test]
fn native_dialog_refuses_writes_and_show_after_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let fixture = Fixture::build("native-destroyed");
        let mut sweep = Sweep::new("NativeDialog after destroy");
        for case in ["set", "show"] {
            let n = native(&scene, &fixture);
            let log = Log::watch(&n);
            let d = n.native_dialog();
            let responses = Rc::new(Cell::new(0));
            let sink = responses.clone();
            d.connect_response(move |_| sink.set(sink.get() + 1));
            n.destroy().unwrap();
            let got = format!("{} {}", state(&n), log.take());
            sweep.check(
                "NativeDialog",
                "destroyed state",
                got,
                table.want("native|destroyed state").to_owned(),
            );
            let got = if case == "set" {
                let _ = d.set_title(Some("After"));
                let _ = d.set_modal(true);
                n.set_accept_label(Some("_Late"));
                format!("{} {}", state(&n), log.take())
            } else {
                let _ = n.show();
                scene.settle_for(Duration::from_millis(100));
                format!("{} responses={} {}", state(&n), responses.get(), log.take())
            };
            let want = if case == "set" {
                DESTROYED_SET
            } else {
                DESTROYED_SHOW
            };
            sweep.check(
                "NativeDialog",
                &format!("destroyed {case}"),
                got,
                want.to_owned(),
            );
        }
        sweep.finish();
    });
}

#[test]
fn file_chooser_button_dialog_and_mount_operation_parts_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let fixture = Fixture::build("button");
        let mut sweep = Sweep::new("FileChooserButton, FileChooserDialog and MountOperation");
        let dialog = |title: Option<&str>| {
            let context = scene.runtime().context();
            let buttons = [("_Cancel", ResponseId::CANCEL)];
            FileChooserDialog::with_desktop(
                title,
                None,
                FileChooserAction::Open,
                context,
                system_mime(),
                &buttons,
                fixture.desktop(),
            )
            .unwrap()
        };
        let button = FileChooserButton::new_with_dialog(dialog(None)).unwrap();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = log.clone();
        button.connect_property_notify(move |event| {
            sink.borrow_mut().push(match event.property {
                FileChooserButtonProperty::Dialog => "dialog",
                FileChooserButtonProperty::Title => "title",
                FileChooserButtonProperty::WidthChars => "width-chars",
            })
        });
        let focus_notes = Rc::new(Cell::new(0));
        let sink = focus_notes.clone();
        button
            .widget()
            .connect_notify(Some("focus-on-click"), move |_| sink.set(sink.get() + 1));
        let take = || {
            let mut names: Vec<&str> = log.borrow_mut().drain(..).collect();
            names.extend(std::iter::repeat_n(
                "focus-on-click",
                focus_notes.replace(0),
            ));
            format!("[{}]", names.join(","))
        };
        let mut row = |case: &str, got: String| {
            sweep.check("FileChooserButton", case, got, table.want(case).to_owned());
        };
        let new = format!(
            "title={} width={} focus={} dialog=null",
            text(button.get_title()),
            button.get_width_chars(),
            button.get_focus_on_click()
        );
        row("button|new", new);
        let _ = button.set_title("Choose");
        let first = take();
        let _ = button.set_title("Choose");
        row(
            "button|set_title",
            format!("{} {first} {}", text(button.get_title()), take()),
        );
        let _ = button.set_width_chars(12);
        let first = take();
        let _ = button.set_width_chars(12);
        row(
            "button|set_width_chars",
            format!("{} {first} {}", button.get_width_chars(), take()),
        );
        let _ = button.set_width_chars(-5);
        row(
            "button|set_width_chars -5",
            format!("{} {}", button.get_width_chars(), take()),
        );
        let _ = button.set_focus_on_click(false);
        let first = take();
        let _ = button.set_focus_on_click(false);
        row(
            "button|set_focus_on_click",
            format!("{} {first} {}", button.get_focus_on_click(), take()),
        );
        let context = scene.runtime().context();
        let save =
            FileChooserButton::new(Some("x"), FileChooserAction::Save, context, system_mime());
        row(
            "button|new save",
            (if save.is_ok() { "button" } else { "null" }).to_owned(),
        );
        let own = FileChooserButton::new_with_dialog(dialog(Some("Own"))).unwrap();
        row(
            "button|new_with_dialog",
            format!("title={}", text(own.get_title())),
        );
        let untitled = FileChooserButton::new_with_dialog(dialog(None)).unwrap();
        row(
            "button|new_with_dialog untitled",
            format!("title={}", text(untitled.get_title())),
        );
        let plain = dialog(Some("Own"));
        let window = plain.window();
        let got = format!(
            "title={} action={} modal={}",
            window
                .title()
                .map_or("null".to_owned(), |title| title.to_string()),
            crate::gtk_k11_file_chooser::action_number(plain.chooser().get_action()),
            window.get_modal()
        );
        row("dialog|new", got);
        let display = scene
            .runtime()
            .display_manager()
            .get_default_display()
            .unwrap();
        let screen = display.get_default_screen();
        let parent = scene.window();
        let mount = MountOperation::new(Some(&parent), &screen).unwrap();
        let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = notes.clone();
        mount.connect_changed(move |property| {
            sink.borrow_mut().push(match property {
                MountProperty::Parent => "parent",
                MountProperty::Screen => "screen",
                MountProperty::IsShowing => "is-showing",
            })
        });
        let take = || {
            format!(
                "[{}]",
                notes.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
            )
        };
        let same_screen = |mount: &MountOperation| {
            let current = mount.get_screen().unwrap();
            if current.get_number() == screen.get_number() {
                "default"
            } else {
                "other"
            }
        };
        let same = mount
            .get_parent()
            .is_some_and(|window| crate::fixture::same_widget(&window.widget(), &parent.widget()));
        let got = format!(
            "parent={} screen={} showing={}",
            if same { "same" } else { "other" },
            same_screen(&mount),
            mount.is_showing()
        );
        row("mount|new", got);
        let _ = mount.set_parent(Some(&parent));
        row("mount|set_parent same", take());
        let _ = mount.set_parent(None);
        let got = format!(
            "{} {}",
            if mount.get_parent().is_some() {
                "window"
            } else {
                "null"
            },
            take()
        );
        row("mount|set_parent null", got);
        let _ = mount.set_screen(&screen);
        let first = take();
        let _ = mount.set_screen(&screen);
        row(
            "mount|set_screen",
            format!("{} {first} {}", same_screen(&mount), take()),
        );
        let _ = mount.set_parent(Some(&parent));
        take();
        parent.widget().destroy();
        let got = format!(
            "{} screen={} {}",
            if mount.get_parent().is_some() {
                "window"
            } else {
                "null"
            },
            same_screen(&mount),
            take()
        );
        row("mount|parent destroyed", got);
        let orphan = MountOperation::new(None, &screen).unwrap();
        let got = format!(
            "parent={} showing={}",
            if orphan.get_parent().is_some() {
                "window"
            } else {
                "null"
            },
            orphan.is_showing()
        );
        row("mount|new null", got);
        sweep.finish();
    });
}
