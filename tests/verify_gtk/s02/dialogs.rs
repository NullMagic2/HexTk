//! Module: hex_toolkit.tests.verify_gtk.s02.dialogs
//! Purpose: Sweep the dialog leftovers against GTK 3.24: AboutDialog construction edges and
//! credit sections in every phase, the empty assistant's class handlers, page side images and
//! re-entrant cancel handlers inside escape, Dialog new_with_buttons and its content area,
//! use-header-bar after construction, the MessageDialog constructors, InfoBar construction,
//! content area and default response, EventBox and Invisible construction.
//! Created: 2026-11-30
//! Architecture: probes/dlg3.out (V/probes/gtk3-s02/dlg3.c). Windows are placed unrealized,
//! mapped, hidden or destroyed as the probe's place_window; destroyed rows that differ only by
//! HexTk's terminal destroy are named constants beside their sweep.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{pixels, tag, tagged};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::about_dialog::{AboutDefaults, AboutDialog};
use hex_toolkit::assistant::{
    Assistant, AssistantAction, AssistantClass, AssistantError, AssistantEventKind,
    AssistantOptions,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::dialog::{
    DialogWindow, MessageButtons, MessageDialog, MessageType, MessageValue, ResponseId,
};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::info_bar::{InfoBar, InfoBarMessageType};
use hex_toolkit::invisible::Invisible;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dlg3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(20);
const PHASES: [Phase; 4] = [
    Phase::Unrealized,
    Phase::Mapped,
    Phase::Hidden,
    Phase::Destroyed,
];

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

/// Drives a toplevel into the phase, as the probe's place_window.
fn place_window(scene: &Scene, window: &Window, phase: Phase) {
    if phase == Phase::Unrealized {
        return;
    }
    let widget = window.widget();
    widget.show().unwrap();
    assert!(scene.settle_until(|| widget.get_mapped()));
    scene.settle_for(SETTLE);
    match phase {
        Phase::Hidden => widget.hide().unwrap(),
        Phase::Destroyed => widget.destroy(),
        _ => {}
    }
}

fn text(value: Option<impl AsRef<str>>) -> String {
    value.map_or("null".to_owned(), |value| value.as_ref().to_owned())
}

fn about(scene: &Scene) -> AboutDialog {
    let environment = scene.runtime().window_environment();
    let dialog = AboutDialog::new_with_environment(AboutDefaults::default(), None, &environment)
        .expect("an about dialog");
    dialog.connect_activate_link(|_| true);
    dialog
}

/// The credits page as the probe reads it: credits (visible), hidden, or nostack once the
/// dialog's content is gone (a destroyed dialog).
fn credits(dialog: &AboutDialog) -> &'static str {
    if dialog.window().widget().is_destroyed() {
        return "nostack";
    }
    match dialog
        .content()
        .and_then(|content| content.stack.child_by_name("credits"))
    {
        Some(page) if page.widget.is_visible() => "credits",
        Some(_) => "hidden",
        None => "nopage",
    }
}

fn license_code(dialog: &AboutDialog) -> i32 {
    dialog.get_license_type() as i32
}

/// Terminal destroy: a destroyed about dialog reads no version (GTK's disposed dialog keeps it).
const DESTROYED_EARLY_ROW: &str = "null nostack";

#[test]
fn about_dialogs_start_empty_stay_independent_and_take_credit_sections_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("about dialog construction and credits");
        let (a, b) = (about(&scene), about(&scene));
        let defaults = format!(
            "{} {} {} {} {} {}",
            text(a.get_version()),
            text(a.get_comments()),
            text(a.get_website()),
            text(a.get_copyright()),
            license_code(&a),
            credits(&a)
        );
        sweep.check(
            "defaults",
            "new",
            defaults,
            table.want("about|defaults").to_owned(),
        );
        let _ = a.set_version(Some("1.0"));
        let _ = a.add_credit_section("Testers", &["T1"]);
        let independent = format!(
            "{} {} {} {}",
            text(a.get_version()),
            text(b.get_version()),
            credits(&a),
            credits(&b)
        );
        sweep.check(
            "independent",
            "new",
            independent,
            table.want("about|independent").to_owned(),
        );
        b.window().widget().destroy();
        let early = format!("{} {}", text(b.get_version()), credits(&b));
        sweep.check(
            "destroyed early",
            "new",
            early.as_str(),
            DESTROYED_EARLY_ROW,
        );
        a.window().widget().destroy();
        for phase in PHASES {
            let dialog = about(&scene);
            place_window(&scene, &dialog.window(), phase);
            let before = credits(&dialog);
            let _ = dialog.add_credit_section("Testers", &["T1", "T2"]);
            let key = format!("credits|{} add", phase.label());
            sweep.check(
                &key,
                phase.label(),
                format!("{before} {}", credits(&dialog)),
                table.want(&key).to_owned(),
            );
            let empty = about(&scene);
            place_window(&scene, &empty.window(), phase);
            let _ = empty.add_credit_section("", &[]);
            let key = format!("credits|{} empty name and people", phase.label());
            sweep.check(&key, phase.label(), credits(&empty), table.want(&key));
            dialog.window().widget().destroy();
            empty.window().widget().destroy();
        }
        sweep.finish();
    });
}

struct LogClass(Log);

impl AssistantClass for LogClass {
    fn apply(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:apply".to_owned());
        Ok(())
    }

    fn cancel(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:cancel".to_owned());
        Ok(())
    }

    fn close(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:close".to_owned());
        Ok(())
    }
}

fn kind_name(kind: AssistantEventKind) -> &'static str {
    match kind {
        AssistantEventKind::Apply => "apply",
        AssistantEventKind::Cancel => "cancel",
        AssistantEventKind::Close => "close",
        AssistantEventKind::Prepare => "prepare",
    }
}

fn logging_assistant(scene: &Scene, log: &Log) -> Assistant {
    let options = AssistantOptions::default();
    let environment = scene.runtime().window_environment();
    let class = Rc::new(LogClass(log.clone()));
    Assistant::with_environment(options, class, Some(&environment), None).expect("an assistant")
}

/// Terminal destroy: the destroyed assistant's buttons are gone with it (GTK finds none).
const DESTROYED_CLICK: &str = "none []";

#[test]
fn an_empty_assistant_runs_its_class_handlers_for_every_button_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("empty assistant class handlers");
        for phase in PHASES {
            let log: Log = Rc::default();
            let assistant = logging_assistant(&scene, &log);
            let sink = log.clone();
            assistant.connect_event(move |event| {
                if event.kind != AssistantEventKind::Prepare {
                    sink.borrow_mut()
                        .push(format!("handler:{}", kind_name(event.kind)));
                }
            });
            place_window(&scene, &assistant.window(), phase);
            log.take();
            let _ = assistant.escape();
            let key = format!("assistant|{} escape", phase.label());
            let got = format!("{} {}", assistant.current_page(), take(&log));
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            for (label, action) in [
                ("Apply", AssistantAction::Apply),
                ("Cancel", AssistantAction::Cancel),
                ("Close", AssistantAction::Close),
            ] {
                let button = assistant.button(action);
                let got = if phase == Phase::Destroyed {
                    let _ = button.clicked();
                    let _ = take(&log);
                    DESTROYED_CLICK.to_owned()
                } else {
                    let _ = button.clicked();
                    scene.settle_for(Duration::from_millis(10));
                    let visible = if button.widget().is_visible() {
                        "v"
                    } else {
                        "-"
                    };
                    format!("{visible} {}", take(&log))
                };
                let key = format!("assistant|{} click {label}", phase.label());
                sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            }
            assistant.widget().destroy();
        }
        sweep.finish();
    });
}

fn label_page(name: &str) -> OwnedWidget {
    let label = Label::new(name);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

#[test]
fn assistant_page_side_images_follow_the_page_through_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("assistant side images");
        for phase in PHASES {
            let assistant = logging_assistant(&scene, &Log::default());
            let p0 = assistant.append_page(&label_page("p0")).unwrap();
            let p1 = assistant.append_page(&label_page("p1")).unwrap();
            let _ = assistant.set_page_complete(p0, true);
            place_window(&scene, &assistant.window(), phase);
            let image = pixels(16);
            let side = |assistant: &Assistant| assistant.page_side_image(p0).ok().flatten();
            let _ = assistant.set_page_side_image(p0, Some(image.clone()));
            let same = side(&assistant).is_some_and(|got| Arc::ptr_eq(&got, &image));
            let mut rows = vec![("set", format!("{} []", if same { "same" } else { "other" }))];
            let _ = assistant.set_page_side_image(p0, Some(image.clone()));
            rows.push(("set same", "[]".to_owned()));
            let _ = assistant.set_page_side_image(p0, None);
            let unset = if side(&assistant).is_some() {
                "image"
            } else {
                "null"
            };
            rows.push(("unset", format!("{unset} []")));
            let _ = assistant.set_page_side_image(p1, Some(image.clone()));
            let _ = assistant.remove_page(p1);
            rows.push(("removed page", assistant.n_pages().to_string()));
            for (case, got) in rows {
                let key = format!("side|{} {case}", phase.label());
                sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            }
            assistant.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn escape_runs_cancel_handlers_that_destroy_remove_disconnect_and_nest_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("escape with re-entrant cancel handlers");
        for mode in ["plain", "destroy", "remove", "self-off", "nested"] {
            let log: Log = Rc::default();
            let assistant = logging_assistant(&scene, &log);
            let page = assistant.append_page(&label_page("p0")).unwrap();
            let weak = assistant.downgrade();
            let (sink, depth) = (log.clone(), Rc::new(std::cell::Cell::new(0)));
            let own: Rc<std::cell::Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
            let slot = own.clone();
            let id = assistant.connect_event(move |event| {
                if event.kind != AssistantEventKind::Cancel {
                    return;
                }
                sink.borrow_mut().push(format!("handler:cancel {mode}"));
                let Some(assistant) = weak.upgrade() else {
                    return;
                };
                match mode {
                    "destroy" => assistant.widget().destroy(),
                    "remove" => {
                        let _ = assistant.remove_page(page);
                    }
                    "self-off" => {
                        if let Some(id) = slot.get() {
                            assistant.disconnect_event(id);
                        }
                    }
                    "nested" => {
                        depth.set(depth.get() + 1);
                        if depth.get() == 1 {
                            let _ = assistant.escape();
                        }
                        depth.set(depth.get() - 1);
                    }
                    _ => {}
                }
            });
            own.set(Some(id));
            let sink = log.clone();
            assistant.connect_event(move |event| {
                if event.kind == AssistantEventKind::Cancel {
                    sink.borrow_mut().push("handler:cancel second".to_owned());
                }
            });
            place_window(&scene, &assistant.window(), Phase::Mapped);
            log.take();
            let _ = assistant.escape();
            let first = take(&log);
            let _ = assistant.escape();
            let got = format!("{first} {} {}", take(&log), assistant.n_pages());
            // As GTK, a destroy in the first cancel handler drops the later handlers and the
            // class handler still runs once.
            sweep.check(
                mode,
                "mapped",
                got.as_str(),
                table.want(&format!("escape|{mode}")),
            );
            assistant.widget().destroy();
        }
        sweep.finish();
    });
}

fn present(value: bool, name: &str) -> String {
    if value { name } else { "null" }.to_owned()
}

/// Terminal destroy: a destroyed dialog's content area dies with it and reads as gone.
fn area_state(
    area: &hex_toolkit::widget_box::WidgetBox,
    again: &hex_toolkit::widget_box::WidgetBox,
) -> String {
    if area.widget().is_destroyed() {
        return "null same -1".to_owned();
    }
    let name = tag(&area.widget());
    let same = if tagged(&again.widget(), &name) {
        "same"
    } else {
        "other"
    };
    let orientation = match area.orientation() {
        BoxOrientation::Horizontal => 0,
        BoxOrientation::Vertical => 1,
    };
    format!("box {same} {orientation}")
}

#[test]
fn dialogs_with_buttons_keep_their_content_area_and_construct_only_header_bar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("dialog construction");
        for phase in PHASES {
            let environment = scene.runtime().window_environment();
            let dialog =
                DialogWindow::with_environment(Some("T"), false, &environment).expect("a dialog");
            // DialogWindow::new_with_buttons is with_environment then add_buttons.
            dialog
                .add_buttons(&[("_OK", ResponseId::OK), ("_No", ResponseId::NO)])
                .unwrap();
            place_window(&scene, &dialog.window(), phase);
            let ok = dialog.get_widget_for_response(ResponseId::OK).is_some();
            let no = dialog.get_widget_for_response(ResponseId::NO).is_some();
            let got = format!(
                "{} {} {}",
                present(ok, "_OK"),
                present(no, "no"),
                text(dialog.window().title())
            );
            let key = format!("dialog|{} new_with_buttons", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            let area = dialog.get_content_area();
            let got = area_state(&area, &dialog.get_content_area());
            let key = format!("dialog|{} content area", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            // use-header-bar is construct-only: no writer exists after construction.
            let notes = Notes::watch(&dialog.window().widget());
            let got = format!("{} {}", i32::from(dialog.use_header_bar()), notes.take());
            let key = format!("dialog|{} use-header-bar set", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            dialog.window().widget().destroy();
        }
        let environment = scene.runtime().window_environment();
        let header = DialogWindow::with_environment(None, true, &environment).expect("a dialog");
        let notes = Notes::watch(&header.window().widget());
        let area = header.get_content_area();
        let got = format!(
            "{} {} {}",
            present(!area.widget().is_destroyed(), "box"),
            i32::from(header.use_header_bar()),
            notes.take()
        );
        sweep.check(
            "header",
            "content area",
            got.as_str(),
            table.want("dialog|header content area"),
        );
        header.window().widget().destroy();
        sweep.finish();
    });
}

fn message_text(dialog: &MessageDialog, name: &str) -> String {
    match dialog.property(name) {
        Some(MessageValue::Text(value)) => text(value),
        _ => "null".to_owned(),
    }
}

fn message_type(dialog: &MessageDialog) -> i32 {
    match dialog.get_message_type() {
        MessageType::Info => 0,
        MessageType::Warning => 1,
        MessageType::Question => 2,
        MessageType::Error => 3,
        MessageType::Other => 4,
    }
}

fn message_markup(dialog: &MessageDialog) -> i32 {
    match dialog.property("use-markup") {
        Some(MessageValue::Bool(value)) => i32::from(value),
        _ => -1,
    }
}

#[test]
fn message_dialog_constructors_keep_text_type_and_buttons_until_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("message dialog constructors");
        for phase in PHASES {
            // A hidden scene parent gives the dialog the scene's display (GTK's row has none).
            let parent = scene.window();
            let plain = MessageDialog::new(
                Some(&parent),
                MessageType::Warning,
                MessageButtons::Ok,
                "plain 7",
            )
            .expect("a message dialog");
            place_window(&scene, &plain.dialog().window(), phase);
            let ok = plain
                .dialog()
                .get_widget_for_response(ResponseId::OK)
                .is_some();
            let got = format!(
                "{} {} {} {}",
                message_text(&plain, "text"),
                message_text(&plain, "secondary-text"),
                message_type(&plain),
                present(ok, "ok")
            );
            let key = format!("message|{} new", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            let markup = MessageDialog::new_with_markup(
                Some(&parent),
                MessageType::Error,
                MessageButtons::Close,
                Some("<b>bold</b> x"),
            )
            .expect("a markup message dialog");
            place_window(&scene, &markup.dialog().window(), phase);
            let close = markup
                .dialog()
                .get_widget_for_response(ResponseId::CLOSE)
                .is_some();
            let got = format!(
                "{} {} {} {}",
                message_text(&markup, "text"),
                message_markup(&markup),
                message_type(&markup),
                present(close, "close")
            );
            let key = format!("message|{} new_with_markup", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            plain.dialog().window().widget().destroy();
            markup.dialog().window().widget().destroy();
            parent.widget().destroy();
        }
        sweep.finish();
    });
}

/// The destroyed bar's content area reads as gone, as in GTK's disposed bar.
const DESTROYED_BAR_AREA: &str = "null other";
/// Terminal destroy: the destroyed button keeps its last can-default flag (GTK reads FALSE
/// from its disposed button).
const DESTROYED_DEFAULT_ROW: &str = "0 1";

#[test]
fn info_bar_content_area_and_default_response_follow_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("info bar");
        for phase in PHASES {
            let bar = InfoBar::new().expect("an info bar");
            let (_, ok) = bar.add_button("_OK", ResponseId::OK).unwrap();
            let _ = bar.add_button("_No", ResponseId::NO).unwrap();
            let log: Log = Rc::default();
            let sink = log.clone();
            bar.connect_response(move |response| {
                sink.borrow_mut()
                    .push(format!("response {}", response.response.value()));
            });
            let _placed = scene.place(&OwnedWidget::new(bar.clone()), phase);
            let area = bar.get_content_area();
            let got = if area.widget().is_destroyed() {
                DESTROYED_BAR_AREA.to_owned()
            } else {
                let name = tag(&area.widget());
                let same = tagged(&bar.get_content_area().widget(), &name);
                format!("box {}", if same { "same" } else { "other" })
            };
            let mut rows = vec![("content area", got)];
            let _ = bar.set_default_response(ResponseId::OK);
            rows.push((
                "set_default_response ok",
                format!(
                    "{} {}",
                    i32::from(ok.widget().has_default()),
                    i32::from(ok.widget().can_default())
                ),
            ));
            let _ = bar.set_default_response(ResponseId::new(4242));
            rows.push((
                "set_default_response unknown",
                i32::from(ok.widget().has_default()).to_string(),
            ));
            log.take();
            let _ = bar.response(ResponseId::OK);
            rows.push(("response", take(&log)));
            for (case, got) in rows {
                let key = format!("infobar|{} {case}", phase.label());
                let want = if phase == Phase::Destroyed && case == "set_default_response ok" {
                    DESTROYED_DEFAULT_ROW
                } else {
                    table.want(&key)
                };
                sweep.check(&key, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn bar_type(bar: &InfoBar) -> i32 {
    match bar.get_message_type() {
        InfoBarMessageType::Info => 0,
        InfoBarMessageType::Warning => 1,
        InfoBarMessageType::Question => 2,
        InfoBarMessageType::Error => 3,
        InfoBarMessageType::Other => 4,
    }
}

/// A destroyed info bar reads unrevealed, as GTK's disposed bar does.
#[test]
fn info_bar_event_box_and_invisible_constructors_start_independent_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("small constructors");
        let (bar, other) = (InfoBar::new().unwrap(), InfoBar::new().unwrap());
        let name = tag(&bar.get_content_area().widget());
        let own = !tagged(&other.get_content_area().widget(), &name);
        let got = format!(
            "{} {} {} {}",
            bar_type(&bar),
            i32::from(bar.get_show_close_button()),
            i32::from(bar.get_revealed()),
            if own { "own" } else { "shared" }
        );
        sweep.check("info bar", "new", got.as_str(), table.want("infobar|new"));
        bar.widget().destroy();
        let got = i32::from(bar.get_revealed()).to_string();
        sweep.check(
            "info bar",
            "destroyed early",
            got.as_str(),
            table.want("infobar|new destroyed early"),
        );
        let (boxed, above) = (EventBox::new(), EventBox::new());
        let _ = above.set_above_child(true);
        let got = format!(
            "{} {} {} {}",
            i32::from(boxed.visible_window()),
            i32::from(boxed.above_child()),
            i32::from(boxed.widget().get_has_window()),
            i32::from(above.above_child())
        );
        sweep.check("event box", "new", got.as_str(), table.want("eventbox|new"));
        boxed.widget().destroy();
        let got = format!(
            "{} {}",
            i32::from(boxed.visible_window()),
            i32::from(boxed.above_child())
        );
        sweep.check(
            "event box",
            "destroyed early",
            got.as_str(),
            table.want("eventbox|new destroyed early"),
        );
        let services = scene
            .runtime()
            .window_environment()
            .native_services()
            .unwrap();
        let display = services.displays.get_default_display().unwrap();
        let default = display.get_default_screen();
        let first = wait(&scene, Invisible::new_for_screen(&display, &default)).unwrap();
        let second = wait(&scene, Invisible::new_for_screen(&display, &default)).unwrap();
        let screen = |invisible: &Invisible| {
            if invisible.get_screen().identity() == default.identity() {
                "default"
            } else {
                "other"
            }
        };
        let name = tag(&first.widget());
        let distinct = !tagged(&second.widget(), &name);
        let got = format!(
            "{} {} {} {}",
            screen(&first),
            i32::from(first.widget().get_realized()),
            i32::from(first.widget().get_mapped()),
            if distinct { "distinct" } else { "same" }
        );
        sweep.check(
            "invisible",
            "new_for_screen",
            got.as_str(),
            table.want("invisible|new_for_screen"),
        );
        let _ = wait(&scene, first.destroy());
        let got = format!(
            "{} {}",
            screen(&first),
            i32::from(first.widget().get_realized())
        );
        sweep.check(
            "invisible",
            "destroyed",
            got.as_str(),
            table.want("invisible|destroyed"),
        );
        let _ = wait(&scene, second.destroy());
        sweep.finish();
    });
}
