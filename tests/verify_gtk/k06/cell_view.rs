//! Module: hex_toolkit.tests.verify_gtk.k06.cell_view
//! Purpose: Sweep the GtkCellView members (model, displayed row with valid, missing and
//! model-less paths, background as string, rgba, colour and both setters, background-set,
//! draw-sensitive, fit-model, cell area and context) through every phase of the view, against
//! GTK 3.24, with HexTk's terminal destroy rows named.
//! Created: 2026-11-23
//! Architecture: probes/cell_view.out (V/probes/gtk-k06/cell_view.c): a fresh view with a text
//! cell on column 0 of a list a/b/c per row; default, a sample written twice, the read-back
//! value and the widget notifies of each write.

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_support::show_rgba;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellView, CellViewValue};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::color::GdkRgba;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/cell_view.out");
const KEY_FIELDS: usize = 2;
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const RED_COLOR: GdkColor = GdkColor {
    pixel: 0,
    red: u16::MAX,
    green: 0,
    blue: 0,
};
/// Writes HexTk refuses on a destroyed view (terminal destroy keeps the last state, no notify);
/// GTK writes them into the disposed view.
const DESTROYED_REFUSED: [&str; 10] = [
    "model",
    "background",
    "background-rgba",
    "background-gdk",
    "set_background_color",
    "set_background_rgba",
    "background-set",
    "draw-sensitive",
    "fit-model",
    "displayed-row",
];
/// GTK's dispose drops the area and its context; HexTk's destroyed view keeps its last state.
const DESTROYED_KEEPS: [&str; 2] = ["cell-area", "cell-area-context"];

struct Ctx {
    view: CellView,
    store: ColumnModel,
}

type Get = fn(&Ctx) -> String;
type Set = fn(&Ctx);

fn rgba(c: &Ctx) -> String {
    match c.view.get_property("background-rgba") {
        Ok(CellViewValue::Rgba(Some(color))) => show_rgba(&color),
        _ => "null".to_owned(),
    }
}

fn row(c: &Ctx) -> String {
    c.view
        .get_displayed_row()
        .ok()
        .flatten()
        .and_then(|path| path.to_path_string())
        .unwrap_or_else(|| "null".to_owned())
}

fn set_row(c: &Ctx, path: &str) {
    let _ = c
        .view
        .set_displayed_row(Some(&TreePath::from_string(path).unwrap()));
}

fn flag(c: &Ctx, name: &str) -> String {
    match c.view.get_property(name) {
        Ok(CellViewValue::Bool(value)) => value.to_string(),
        _ => "error".to_owned(),
    }
}

fn members() -> Vec<(&'static str, Get, Option<Set>, bool)> {
    vec![
        (
            "model",
            |c| {
                if c.view.get_model().is_some() {
                    "store"
                } else {
                    "null"
                }
                .to_owned()
            },
            Some(|c| {
                let _ = c.view.set_model(Some(&c.store));
            }),
            false,
        ),
        ("displayed-row", row, Some(|c| set_row(c, "1")), true),
        ("displayed-row bad", row, Some(|c| set_row(c, "7")), true),
        (
            "displayed-row no model",
            row,
            Some(|c| set_row(c, "1")),
            false,
        ),
        (
            "background",
            rgba,
            Some(|c| {
                let red = CellViewValue::String(Some("red".to_owned()));
                let _ = c.view.set_property("background", red);
            }),
            false,
        ),
        (
            "background-rgba",
            rgba,
            Some(|c| {
                let _ = c
                    .view
                    .set_property("background-rgba", CellViewValue::Rgba(Some(RED)));
            }),
            false,
        ),
        (
            "background-gdk",
            rgba,
            Some(|c| {
                let red = CellViewValue::Color(Some(RED_COLOR));
                let _ = c.view.set_property("background-gdk", red);
            }),
            false,
        ),
        (
            "set_background_color",
            rgba,
            Some(|c| {
                let _ = c.view.set_background_color(Some(RED_COLOR));
            }),
            false,
        ),
        (
            "set_background_rgba",
            rgba,
            Some(|c| {
                let _ = c.view.set_background_rgba(Some(RED));
            }),
            false,
        ),
        (
            "background-set",
            |c| flag(c, "background-set"),
            Some(|c| {
                let _ = c
                    .view
                    .set_property("background-set", CellViewValue::Bool(true));
            }),
            false,
        ),
        (
            "draw-sensitive",
            |c| c.view.get_draw_sensitive().to_string(),
            Some(|c| {
                let _ = c.view.set_draw_sensitive(true);
            }),
            false,
        ),
        (
            "fit-model",
            |c| c.view.get_fit_model().to_string(),
            Some(|c| {
                let _ = c.view.set_fit_model(true);
            }),
            false,
        ),
        (
            "cell-area",
            |c| match c.view.get_property("cell-area") {
                Ok(CellViewValue::Area(_)) => "object".to_owned(),
                _ => "null".to_owned(),
            },
            None,
            false,
        ),
        (
            "cell-area-context",
            |c| match c.view.get_property("cell-area-context") {
                Ok(CellViewValue::Context(_)) => "object".to_owned(),
                _ => "null".to_owned(),
            },
            None,
            false,
        ),
    ]
}

fn expected(table: &ProbeTable, phase: Phase, name: &str) -> String {
    let gtk = table.want(&format!("{}|{name}", phase.label())).to_owned();
    if phase != Phase::Destroyed {
        return gtk;
    }
    if DESTROYED_KEEPS.contains(&name) {
        return "object".to_owned();
    }
    if !DESTROYED_REFUSED.contains(&name) {
        return gtk;
    }
    let default = gtk.split('|').next().unwrap().to_owned();
    format!("{default}|{default}|[]|{default}|[]")
}

fn store() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(name.to_owned())))])
            .unwrap();
    }
    store.model().clone()
}

fn sweep_members(title: &'static str, select: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, get, set, with_model) in members().into_iter().filter(|m| select(m.0)) {
                let view = CellView::new().unwrap();
                let cell = CellRendererText::new().renderer();
                let layout = view.area().layout();
                layout.pack_start(&cell, true).unwrap();
                layout.add_attribute(&cell, "text", 0).unwrap();
                let ctx = Ctx {
                    view: view.clone(),
                    store: store(),
                };
                if with_model {
                    ctx.view.set_model(Some(&ctx.store)).unwrap();
                }
                let _placed = scene.place(&OwnedWidget::new(view), phase);
                scene.settle_for(std::time::Duration::from_millis(20));
                let notes = Notes::watch(&ctx.view.widget());
                let default = get(&ctx);
                let got = match set {
                    None => default,
                    Some(set) => {
                        set(&ctx);
                        let after = get(&ctx);
                        let first = notes.take();
                        set(&ctx);
                        format!("{default}|{after}|{first}|{}|{}", get(&ctx), notes.take())
                    }
                };
                sweep.check(name, phase.label(), got, expected(&table, phase, name));
            }
        }
        sweep.finish();
    });
}

#[test]
fn cell_view_model_and_displayed_row_follow_gtk_in_every_phase() {
    sweep_members("cell view model and row", |name| {
        name == "model" || name.starts_with("displayed-row")
    });
}

#[test]
fn cell_view_backgrounds_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_members("cell view backgrounds", |name| name.contains("background"));
}

#[test]
fn cell_view_flags_and_area_follow_gtk_in_every_phase() {
    sweep_members("cell view flags and area", |name| {
        matches!(
            name,
            "draw-sensitive" | "fit-model" | "cell-area" | "cell-area-context"
        )
    });
}
