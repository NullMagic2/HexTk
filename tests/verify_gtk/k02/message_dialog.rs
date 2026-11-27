//! Module: hex_toolkit.tests.verify_gtk.k02.message_dialog
//! Purpose: Sweep the GtkMessageDialog properties and text/markup/image methods through every
//! dialog phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each property runs default, set, same and clear on a fresh INFO/OK dialog with
//! text "M"; a method block follows on one more dialog. Rows record the values and the notify
//! names (probes/message_dialog.out from V/probes/gtk-k02/message_dialog.c). GTK crashes on
//! most writes to a destroyed message dialog, so that phase covers the text property only.

use crate::fixture::{bind_text_services, on_scenario_stack, same_widget};
use crate::gtk_k02_support::place_window;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{MessageButtons, MessageDialog, MessageType, MessageValue};
use hex_toolkit::image::Image;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/message_dialog.out");
const KEY_FIELDS: usize = 3;
const STEPS: [&str; 3] = ["set", "same", "clear"];
/// GTK 3.24.52 segfaults writing use-markup on a destroyed message dialog, so the probe's
/// destroyed phase covers the text property only and no method.
const DESTROYED_PROPERTIES: [&str; 1] = ["text"];
/// Destroyed-dialog rows under HexTk's terminal-destroy rule: the write is refused, so no
/// notification follows (GTK notifies text although its label is gone).
const DESTROYED_WRITE: &str = "null|[]";

fn nick(kind: MessageType) -> &'static str {
    match kind {
        MessageType::Info => "info",
        MessageType::Warning => "warning",
        MessageType::Question => "question",
        MessageType::Error => "error",
        MessageType::Other => "other",
    }
}

fn show(dialog: &MessageDialog, name: &str) -> String {
    match dialog.property(name) {
        Some(MessageValue::Text(text)) => text.unwrap_or_else(|| "null".to_owned()),
        Some(MessageValue::Bool(flag)) => flag.to_string(),
        Some(MessageValue::Type(kind)) => nick(kind).to_owned(),
        Some(_) => "other".to_owned(),
        None => "missing".to_owned(),
    }
}

/// The value written at a step of a property: step 2 clears.
fn value(name: &str, step: usize) -> MessageValue {
    match name {
        "text" | "secondary-text" => MessageValue::Text((step != 2).then(|| "T".to_owned())),
        "message-type" => MessageValue::Type(if step == 2 {
            MessageType::Info
        } else {
            MessageType::Warning
        }),
        _ => MessageValue::Bool(step != 2),
    }
}

/// The parent only lends its environment (GTK's probe has no parent; no message property
/// depends on it).
fn new_dialog(scene: &Scene, phase: Phase) -> MessageDialog {
    let parent = scene.window();
    let dialog = MessageDialog::new(Some(&parent), MessageType::Info, MessageButtons::Ok, "M")
        .expect("the message dialog builds");
    let window = dialog.dialog().window();
    bind_text_services(&window.widget());
    place_window(scene, &window, phase);
    dialog
}

fn recorder(dialog: &MessageDialog) -> Rc<RefCell<Vec<&'static str>>> {
    let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let sink = notes.clone();
    dialog.connect_notify(move |change| sink.borrow_mut().push(change.name));
    notes
}

fn take(notes: &Rc<RefCell<Vec<&'static str>>>) -> String {
    format!("[{}]", notes.take().join(","))
}

fn sweep_properties(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in names {
                if phase == Phase::Destroyed && !DESTROYED_PROPERTIES.contains(name) {
                    continue;
                }
                let dialog = new_dialog(&scene, phase);
                let notes = recorder(&dialog);
                let mut rows = vec![("default", format!("{}|[]", show(&dialog, name)))];
                for (step, label) in STEPS.iter().enumerate() {
                    let _ = dialog.set_property(name, value(name, step));
                    rows.push((label, format!("{}|{}", show(&dialog, name), take(&notes))));
                }
                for (step, got) in rows {
                    let mut want = table.want(&format!("{}|{name}|{step}", phase.label()));
                    if phase == Phase::Destroyed && step != "default" {
                        want = DESTROYED_WRITE;
                    }
                    sweep.check(&format!("{name} {step}"), phase.label(), got.as_str(), want);
                }
                dialog.dialog().window().widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn message_dialog_primary_text_round_trips_and_notifies_like_gtk() {
    sweep_properties("message dialog primary text", &["text", "use-markup"]);
}

#[test]
fn message_dialog_secondary_text_round_trips_and_notifies_like_gtk() {
    sweep_properties(
        "message dialog secondary text",
        &["secondary-text", "secondary-use-markup"],
    );
}

#[test]
fn message_dialog_type_round_trips_and_notifies_like_gtk() {
    sweep_properties("message dialog type", &["message-type"]);
}

#[test]
fn message_dialog_markup_format_and_image_methods_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("message dialog methods");
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let dialog = new_dialog(&scene, phase);
            let notes = recorder(&dialog);
            let pair = |a: &str, b: &str| format!("{} {}", show(&dialog, a), show(&dialog, b));
            let mut rows = Vec::new();
            let _ = dialog.set_markup("<b>m</b>");
            rows.push((
                "set_markup",
                format!("{}|{}", pair("text", "use-markup"), take(&notes)),
            ));
            let _ = dialog.format_secondary_text(Some("s 1"));
            let secondary = |notes| {
                format!(
                    "{}|{}",
                    pair("secondary-text", "secondary-use-markup"),
                    take(notes)
                )
            };
            rows.push(("format_secondary_text", secondary(&notes)));
            let _ = dialog.format_secondary_markup(Some("<i>y</i>"));
            rows.push(("format_secondary_markup", secondary(&notes)));
            let _ = dialog.format_secondary_text(None);
            rows.push(("format_secondary_text null", secondary(&notes)));
            let area = dialog.get_message_area();
            let area = if area.widget().is_destroyed() {
                "null"
            } else {
                "box"
            };
            rows.push(("get_message_area", format!("{area}|[]")));
            let image = Image::new();
            let _ = dialog.set_image(Some(OwnedWidget::new(image.clone())));
            let shown = match dialog.get_image() {
                None => "null",
                Some(got) if same_widget(&got.widget_state(), &image.widget()) => "image",
                Some(_) => "other",
            };
            rows.push(("set_image", format!("{shown}|{}", take(&notes))));
            for (member, got) in rows {
                let want = table.want(&format!("{}|{member}|call", phase.label()));
                sweep.check(member, phase.label(), got.as_str(), want);
            }
            dialog.dialog().window().widget().destroy();
        }
        sweep.finish();
    });
}
