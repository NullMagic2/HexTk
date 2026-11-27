//! Module: hex_toolkit.tests.verify_gtk.r02.message_more
//! Purpose: Verify the GtkMessageDialog constructors with boundary inputs (every buttons set,
//! empty text, OTHER type, markup characters, absent markup, flags) and every r02 member and
//! property on a mapped and on a destroyed message dialog, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: Constructor rows print "actions text use-markup type image modal header";
//! member rows print the result and the notify names (probes/message_more.out from
//! V/probes/gtk2-r02/message_more.c, one probe process per row). GTK segfaults on several
//! writes to a destroyed message dialog and writes into the disposed dialog otherwise; HexTk's
//! terminal destroy refuses them (DESTROYED, with the GTK crash rows marked).

use crate::fixture::{bind_text_services, on_scenario_stack};
use crate::gtk_k02_support::place_window;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{DialogFlags, MessageButtons, MessageDialog, MessageType, MessageValue};
use hex_toolkit::image::Image;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/message_more.out");
const KEY_FIELDS: usize = 2;
/// Terminal destroy: writes are refused with no notify, child getters fail closed. GTK crashes
/// on format_secondary_* and the secondary-text write (its "crash" rows).
const DESTROYED: [(&str, &str); 6] = [
    ("format_secondary_text", "-|[]"),
    ("format_secondary_markup", "-|[]"),
    ("set_image", "null|[]"),
    ("message-type set", "info|[]"),
    ("secondary-text set", "null|[]"),
    ("secondary-use-markup set", "false|[]"),
];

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
        Some(MessageValue::Image(image)) => {
            if image.is_some() { "image" } else { "null" }.to_owned()
        }
        Some(MessageValue::Area(area)) => if area.widget().is_destroyed() {
            "null"
        } else {
            "box"
        }
        .to_owned(),
        Some(MessageValue::Buttons(_)) => "write-only".to_owned(),
        None => "missing".to_owned(),
    }
}

fn describe(dialog: &MessageDialog) -> String {
    let window = dialog.dialog().window();
    format!(
        "{} {} {} {} {} {} {}",
        dialog.dialog().get_action_area().snapshot().children.len(),
        show(dialog, "text").replace("null", ""),
        show(dialog, "use-markup"),
        show(dialog, "message-type"),
        show(dialog, "image"),
        window.get_modal(),
        if dialog.dialog().get_header_bar().is_some() {
            "bar"
        } else {
            "nobar"
        }
    )
}

type Build = fn() -> MessageDialog;

fn builds() -> Vec<(&'static str, Build)> {
    use MessageButtons as B;
    use MessageType as T;
    vec![
        ("none other null", || {
            MessageDialog::new(None, T::Other, B::None, "").unwrap()
        }),
        ("ok empty", || {
            MessageDialog::new(None, T::Info, B::Ok, "").unwrap()
        }),
        ("close", || {
            MessageDialog::new(None, T::Warning, B::Close, "c").unwrap()
        }),
        ("cancel", || {
            MessageDialog::new(None, T::Error, B::Cancel, "c").unwrap()
        }),
        ("yes_no", || {
            MessageDialog::new(None, T::Question, B::YesNo, "q").unwrap()
        }),
        ("ok_cancel", || {
            MessageDialog::new(None, T::Info, B::OkCancel, "o").unwrap()
        }),
        ("markup characters", || {
            MessageDialog::new(None, T::Info, B::Ok, "<b>&").unwrap()
        }),
        ("new_with_markup", || {
            MessageDialog::new_with_markup(None, T::Info, B::Ok, Some("<b>m</b>")).unwrap()
        }),
        ("new_with_markup null", || {
            MessageDialog::new_with_markup(None, T::Info, B::Ok, None).unwrap()
        }),
        ("flags", || {
            let flags = DialogFlags {
                modal: true,
                destroy_with_parent: true,
                use_header_bar: true,
            };
            MessageDialog::with_flags(None, flags, T::Info, B::Ok, "f").unwrap()
        }),
    ]
}

#[test]
fn message_dialog_constructors_take_every_button_set_and_absent_text_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("message dialog constructors");
    for (name, build) in builds() {
        let dialog = build();
        let got = format!("{}|[]", describe(&dialog));
        sweep.check(
            name,
            "new",
            got.as_str(),
            table.want(&format!("new|{name}")),
        );
        dialog.dialog().window().widget().destroy();
    }
    sweep.finish();
}

type Run = fn(&MessageDialog) -> String;

fn members() -> Vec<(&'static str, Run)> {
    vec![
        ("set_markup", |d| {
            let _ = d.set_markup("<b>x</b>");
            "-".to_owned()
        }),
        ("format_secondary_text", |d| {
            let _ = d.format_secondary_text(Some("s"));
            "-".to_owned()
        }),
        ("format_secondary_markup", |d| {
            let _ = d.format_secondary_markup(Some("<i>s</i>"));
            "-".to_owned()
        }),
        ("get_image", |d| {
            if d.get_image().is_some() {
                "image"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("get_message_area", |d| {
            if d.get_message_area().widget().is_destroyed() {
                "null"
            } else {
                "box"
            }
            .to_owned()
        }),
        ("set_image", |d| {
            let _ = d.set_image(Some(OwnedWidget::new(Image::new())));
            if d.get_image().is_some() {
                "image"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("message-type", |d| show(d, "message-type")),
        ("message-type set", |d| {
            let _ = d.set_property("message-type", MessageValue::Type(MessageType::Error));
            show(d, "message-type")
        }),
        ("secondary-text", |d| show(d, "secondary-text")),
        ("secondary-text set", |d| {
            let _ = d.set_property("secondary-text", MessageValue::Text(Some("z".to_owned())));
            show(d, "secondary-text")
        }),
        ("secondary-use-markup", |d| show(d, "secondary-use-markup")),
        ("secondary-use-markup set", |d| {
            let _ = d.set_property("secondary-use-markup", MessageValue::Bool(true));
            show(d, "secondary-use-markup")
        }),
        ("buttons", |d| show(d, "buttons")),
        ("buttons set", |d| {
            let _ = d.set_property("buttons", MessageValue::Buttons(MessageButtons::YesNo));
            let area = d.dialog().get_action_area();
            if area.widget().is_destroyed() {
                return "0".to_owned();
            }
            area.snapshot().children.len().to_string()
        }),
        ("message-area", |d| show(d, "message-area")),
        ("image", |d| show(d, "image")),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in [Phase::Mapped, Phase::Destroyed] {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let parent = scene.window();
                let dialog =
                    MessageDialog::new(Some(&parent), MessageType::Info, MessageButtons::Ok, "M")
                        .unwrap();
                let window = dialog.dialog().window();
                window.set_default_size(100, 80).unwrap();
                bind_text_services(&window.widget());
                place_window(&scene, &window, phase);
                let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
                let sink = notes.clone();
                dialog.connect_notify(move |change| sink.borrow_mut().push(change.name));
                let value = run(&dialog);
                let got = format!("{value}|[{}]", notes.take().join(","));
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED.iter().find(|(n, _)| *n == name) {
                        want = (*row).to_owned();
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
                window.widget().destroy();
                parent.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn message_dialog_markup_and_secondary_text_methods_act_live_and_refuse_after_destroy() {
    sweep_members(
        "message dialog text methods",
        &[
            "set_markup",
            "format_secondary_text",
            "format_secondary_markup",
        ],
    );
}

#[test]
fn message_dialog_image_and_message_area_answer_like_gtk_and_end_with_destroy() {
    sweep_members(
        "message dialog image and area",
        &[
            "get_image",
            "get_message_area",
            "set_image",
            "message-area",
            "image",
        ],
    );
}

#[test]
fn message_dialog_type_secondary_and_buttons_properties_answer_like_gtk_and_end_with_destroy() {
    sweep_members(
        "message dialog properties",
        &[
            "message-type",
            "message-type set",
            "secondary-text",
            "secondary-text set",
            "secondary-use-markup",
            "secondary-use-markup set",
            "buttons",
            "buttons set",
        ],
    );
}
