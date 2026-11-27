//! Module: hex_toolkit.tests.verify_gtk.k11.color_chooser
//! Purpose: Sweep GtkColorChooserWidget through the GtkColorChooser interface (rgba, use-alpha,
//! palettes, show-editor and their notifies) in every phase, the color-activated signal steps and
//! the GtkColorSelectionDialog parts.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/chooser.out (V/probes/gtk-k11/chooser.c). Custom colors
//! persist in the chooser settings, so each row starts from fresh in-memory settings, as the
//! probe resets GSettings. GTK's disposed chooser still stores colors; terminal destroy refuses.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{SignalCase, check_signal};
use crate::gtk_k11_support::{KEY_FIELDS, Stage};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::GdkRgba;
use hex_toolkit::color_chooser::{
    ColorChooser, ColorChooserSettings, ColorControlValue, ColorSelectionDialog,
    ColorSelectionDialogProperty, ColorSelectionDialogValue,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/chooser.out");
const MEMBERS: [&str; 11] = [
    "defaults",
    "set_rgba palette",
    "set_rgba custom",
    "set_rgba same",
    "set_use_alpha",
    "add_palette",
    "add_palette null",
    "show-editor",
    "show-editor after custom",
    "prop rgba",
    "prop use-alpha",
];
const DEFAULT_STATE: &str = "rgba=1.000,1.000,1.000,1.000 alpha=true editor=false";

/// Terminal destroy: every write is refused, the chooser keeps white with alpha and no editor
/// and emits nothing (GTK's disposed chooser still selects colors and notifies).
fn destroyed_row(member: &str) -> Option<String> {
    let row = match member {
        "defaults" => return None,
        "set_use_alpha" => format!("{DEFAULT_STATE} [] []"),
        "add_palette" | "add_palette null" => format!("[] {DEFAULT_STATE} []"),
        _ => format!("{DEFAULT_STATE} []"),
    };
    Some(row)
}

/// GTK's widget set_rgba notifies "rgba" once from select_swatch and once more on its own (an
/// internal pass, not a second change); repeated adjacent names are compared as one.
fn collapse_repeats(row: &str) -> String {
    row.replace("rgba,rgba", "rgba")
}

fn rgba(color: GdkRgba) -> String {
    format!(
        "{:.3},{:.3},{:.3},{:.3}",
        color.red, color.green, color.blue, color.alpha
    )
}

fn state(chooser: &ColorChooser) -> String {
    format!(
        "rgba={} alpha={} editor={}",
        rgba(chooser.get_rgba()),
        chooser.get_use_alpha(),
        chooser.editor_visible()
    )
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

fn member(c: &ColorChooser, name: &str, log: &Log) -> String {
    let scarlet = GdkRgba::new(0.937, 0.161, 0.161, 1.0);
    let custom = GdkRgba::new(0.1, 0.2, 0.3, 0.4);
    let mine = [
        GdkRgba::new(1.0, 0.0, 0.0, 1.0),
        GdkRgba::new(0.0, 1.0, 0.0, 1.0),
        GdkRgba::new(0.0, 0.0, 1.0, 1.0),
        GdkRgba::new(0.5, 0.5, 0.0, 1.0),
        GdkRgba::new(0.0, 0.5, 0.5, 1.0),
        GdkRgba::new(0.5, 0.0, 0.5, 1.0),
    ];
    match name {
        "defaults" => return state(c),
        "set_rgba palette" => drop(c.set_rgba(scarlet)),
        "set_rgba custom" => drop(c.set_rgba(custom)),
        "set_rgba same" => {
            let _ = c.set_rgba(custom);
            log.take();
            let _ = c.set_rgba(custom);
        }
        "set_use_alpha" => {
            let _ = c.set_rgba(custom);
            log.take();
            let _ = c.set_use_alpha(false);
            let first = format!("{} {}", state(c), log.take());
            let _ = c.set_use_alpha(false);
            return format!("{first} {}", log.take());
        }
        "add_palette" | "add_palette null" => {
            let colors = (name == "add_palette").then_some(&mine[..]);
            let per_line = if colors.is_some() { 3 } else { 0 };
            let _ = c.add_palette(BoxOrientation::Horizontal, per_line, colors);
            let first = log.take();
            let _ = c.set_rgba(if colors.is_some() { mine[4] } else { scarlet });
            return format!("{first} {} {}", state(c), log.take());
        }
        "show-editor" => drop(c.set_property("show-editor", ColorControlValue::Bool(true))),
        "show-editor after custom" => {
            let _ = c.set_rgba(custom);
            log.take();
            let _ = c.set_property("show-editor", ColorControlValue::Bool(true));
        }
        "prop rgba" => drop(c.set_property("rgba", ColorControlValue::Rgba(custom))),
        "prop use-alpha" => drop(c.set_property("use-alpha", ColorControlValue::Bool(false))),
        _ => unreachable!("unknown member {name}"),
    }
    format!("{} {}", state(c), log.take())
}

/// A chooser over fresh in-memory settings (the probe resets the custom colors per row).
fn fresh_chooser() -> ColorChooser {
    ColorChooserSettings::set_default(&ColorChooserSettings::new_memory());
    ColorChooser::new().unwrap()
}

fn chooser_rows(filter: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in MEMBERS.iter().copied().filter(|name| filter(name)) {
                let chooser = fresh_chooser();
                let placed = stage.place(&OwnedWidget::new(chooser.clone()), phase);
                let log = Log::default();
                let sink = log.clone();
                chooser.connect_changed(move |change| sink.0.borrow_mut().push(change.property));
                let got = member(&chooser, name, &log);
                drop(placed);
                let gtk = table
                    .want(&format!("cc-{}|{name}", phase.label()))
                    .to_owned();
                let want = match phase {
                    Phase::Destroyed => destroyed_row(name).unwrap_or(gtk),
                    _ => gtk,
                };
                let (got, want) = (collapse_repeats(&got), collapse_repeats(&want));
                sweep.check(&format!("ColorChooser::{name}"), phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn color_chooser_rgba_and_use_alpha_notify_like_gtk_in_every_phase() {
    chooser_rows(
        |name| name == "defaults" || name.starts_with("set_") || name.starts_with("prop "),
        "ColorChooser rgba and use-alpha",
    );
}

#[test]
fn color_chooser_palettes_and_editor_match_gtk_in_every_phase() {
    chooser_rows(
        |name| name.starts_with("add_palette") || name.starts_with("show-editor"),
        "ColorChooser palettes and editor",
    );
}

#[test]
fn color_chooser_color_activated_runs_retires_and_stops_at_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("ColorChooser color-activated");
        let chooser = fresh_chooser();
        let placed = scene.place(&OwnedWidget::new(chooser.clone()), Phase::Mapped);
        let (connect, disconnect, trigger) = (chooser.clone(), chooser.clone(), chooser.clone());
        let case = SignalCase {
            widget: chooser.widget(),
            connect: Box::new(move |hook| Some(connect.connect_color_activated(move |_| hook()))),
            disconnect: Rc::new(move |id| disconnect.disconnect(id)),
            trigger: Box::new(move || {
                let _ = trigger.activate_color(GdkRgba::new(0.5, 0.5, 0.5, 1.0));
            }),
        };
        check_signal(&mut sweep, &table, "color-activated", &case);
        drop(placed);
        sweep.finish();
    });
}

#[test]
fn color_selection_dialog_parts_and_properties_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let _scene = Scene::open();
        let mut sweep = Sweep::new("ColorSelectionDialog");
        let dialog = ColorSelectionDialog::new(Some("Pick")).unwrap();
        let mut row = |case: &str, got: String| {
            sweep.check(
                "ColorSelectionDialog",
                case,
                got,
                table.want(&format!("csd|{case}")).to_owned(),
            );
        };
        let title = |dialog: &ColorSelectionDialog| {
            dialog
                .window()
                .title()
                .map_or("null".to_owned(), |title| title.to_string())
        };
        row("title", title(&dialog));
        let selection = dialog.color_selection();
        let same = match dialog.property(ColorSelectionDialogProperty::ColorSelection) {
            ColorSelectionDialogValue::Selection(other) => {
                crate::fixture::same_widget(&other.widget(), &selection.widget())
            }
            ColorSelectionDialogValue::Button(_) => false,
        };
        row(
            "selection",
            format!(
                "GtkColorSelection same={} palette={} opacity={}",
                u8::from(same),
                selection.get_has_palette(),
                selection.get_has_opacity_control()
            ),
        );
        for (case, property) in [
            ("ok", ColorSelectionDialogProperty::OkButton),
            ("cancel", ColorSelectionDialogProperty::CancelButton),
            ("help", ColorSelectionDialogProperty::HelpButton),
        ] {
            let ColorSelectionDialogValue::Button(button) = dialog.property(property) else {
                panic!("{case} is a button");
            };
            row(
                case,
                format!(
                    "{} visible={}",
                    button.label(),
                    button.widget().is_visible()
                ),
            );
        }
        row("resizable", dialog.window().resizable().to_string());
        let untitled = ColorSelectionDialog::new(None).unwrap();
        row("null title", title(&untitled));
        dialog.window().widget().destroy();
        untitled.window().widget().destroy();
        sweep.finish();
    });
}
