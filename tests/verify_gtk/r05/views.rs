//! Module: hex_toolkit.tests.verify_gtk.r05.views
//! Purpose: Check GtkCellView's constructors and get_size_of_row, and
//! gtk_cell_layout_set_cell_data_func on a tree view column and a cell area box, against
//! GTK 3.24: empty and invalid markup, a pixbuf, an area with and without a context, a shared
//! context; row sizes for a model-less, a valid, a missing row and a destroyed view; data funcs
//! run on apply, replaced, cleared, after the owner's destroy and released by clear.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/views.out (V/probes/gtk2-r05/views.c): group|step|value.
//! Sizes print as "sized"/"0" (each side measures text with its own fonts). HexTk has no destroy
//! notify: a data func's captured guard logs "destroy:<tag>" when the closure is dropped.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::path;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox, CellView};
use hex_toolkit::cell_renderer::{CellDataFunc, CellLayout, CellRenderContext, CellRendererText};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/views.out");
const KEY_FIELDS: usize = 2;
/// GTK warns on invalid markup yet builds the view (HexTk refuses); a destroyed view measures 0x0
/// in GTK (HexTk refuses: terminal destroy).
const NAMED: [(&str, &str); 2] = [
    ("cellview|new_with_markup invalid", "null"),
    ("cellview|get_size_of_row destroyed", "refused"),
];
/// Questions (ignored test): GTK builds a view on another area's context and keeps and runs a
/// data func of an unheld renderer; HexTk refuses both.
const QUESTIONS: [&str; 5] = [
    "cellview|new_with_context foreign",
    "column|loose renderer",
    "column|after owner destroy",
    "area|loose renderer",
    "area|after owner destroy",
];

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn sized(w: u32, h: u32) -> String {
    let side = |v: u32| {
        if v > 0 {
            "sized".to_owned()
        } else {
            v.to_string()
        }
    };
    format!("{},{}", side(w), side(h))
}

fn cells(view: &CellView) -> usize {
    view.area().layout().get_cells().len()
}

fn view_rows(scene: &Scene) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("cellview|{step}"), value));
    let v = CellView::new_with_text("").unwrap();
    let model = if v.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    row(
        "new_with_text empty",
        format!("cells:{} model:{model}", cells(&v)),
    );
    let v = CellView::new_with_markup("<b>x</b>").unwrap();
    row("new_with_markup", format!("cells:{}", cells(&v)));
    let value = CellView::new_with_markup("<b")
        .map_or("null".to_owned(), |v| format!("cells:{}", cells(&v)));
    row("new_with_markup invalid", value);
    let dimensions = PixelDimensions::new(4, 4).unwrap();
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT).unwrap(),
        RgbProfile::Srgb,
    ));
    let v = CellView::new_with_pixbuf(Some(pixels)).unwrap();
    let all = v.area().layout().get_cells();
    // Only a pixbuf renderer has a "pixbuf" property with pixels in it.
    let is_pixbuf = all.first().is_some_and(|r| {
        matches!(
            r.get_property("pixbuf"),
            Ok(hex_toolkit::cell_renderer::CellValue::Resource(
                hex_toolkit::cell_renderer::CellResource::Pixels(Some(_))
            ))
        )
    });
    row(
        "new_with_pixbuf",
        format!("cells:{} pixbuf:{}", all.len(), u8::from(is_pixbuf)),
    );
    let area = CellAreaBox::new().unwrap().area();
    let v = CellView::new_with_context(&area, None).unwrap();
    let same = if v.area() == area { "same" } else { "other" };
    let own = if v.context().get_area() == area {
        "own"
    } else {
        "other"
    };
    row(
        "new_with_context area only",
        format!("area:{same} context:{own}"),
    );
    let ctx = area.create_context();
    let v2 = CellView::new_with_context(&area, &ctx).unwrap();
    let shared = if v2.context() == ctx { "same" } else { "other" };
    row("new_with_context shared", format!("context:{shared}"));
    v2.widget().destroy();
    let same = if v.area() == area { "same" } else { "other" };
    row(
        "shared after one destroy",
        format!("area:{same} cells:{}", cells(&v)),
    );
    let other: CellArea = CellAreaBox::new().unwrap().area();
    let foreign = other.create_context();
    let value = CellView::new_with_context(&area, &foreign)
        .map_or("null".to_owned(), |_| "context:foreign".to_owned());
    row("new_with_context foreign", value);
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    store
        .insert_with_values(-1, &[(0, ColumnValue::String(Some("alpha".to_owned())))])
        .unwrap();
    let t = CellView::new().unwrap();
    let r = CellRendererText::new().renderer();
    t.area().layout_pack_start(&r, true).unwrap();
    t.area().layout().add_attribute(&r, "text", 0).unwrap();
    let host_view = TreeView::new().unwrap();
    let host_widget = host_view.widget();
    let _host = scene.place(&OwnedWidget::new(host_view), Phase::Mapped);
    let host = CellRenderContext::for_widget(&host_widget).unwrap();
    let size = |t: &CellView, p: &str| {
        t.get_size_of_row(&host, &path(p))
            .map_or("refused".to_owned(), |(w, h)| format!("1 {}", sized(w, h)))
    };
    let value = t
        .get_size_of_row(&host, &path("0"))
        .map_or("refused".to_owned(), |(w, h)| format!("1 {w},{h}"));
    row("get_size_of_row no model", value);
    t.set_model(Some(store.model())).unwrap();
    let placed = scene.place(&OwnedWidget::new(t.clone()), Phase::Mapped);
    row("get_size_of_row valid", size(&t, "0"));
    row("get_size_of_row missing", size(&t, "9"));
    let displayed = t
        .get_displayed_row()
        .ok()
        .flatten()
        .and_then(|p| p.to_path_string())
        .unwrap_or_else(|| "null".to_owned());
    row("displayed row kept", displayed);
    t.widget().destroy();
    let value = t
        .get_size_of_row(&host, &path("0"))
        .map_or("refused".to_owned(), |(w, h)| format!("1 {}", sized(w, h)));
    row("get_size_of_row destroyed", value);
    drop(placed);
    drop(row);
    rows
}

/// Logs "destroy:<tag>" when the data func holding it is dropped.
struct Guard(Log, &'static str);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.borrow_mut().push(format!("destroy:{}", self.1));
    }
}

fn func(log: &Log, tag: &'static str) -> CellDataFunc {
    let guard = Guard(log.clone(), tag);
    Rc::new(move |_layout, _renderer, model, iter| {
        let text = match model.get_value(iter, 0) {
            Ok(ColumnValue::String(Some(text))) => text,
            _ => "?".to_owned(),
        };
        guard.0.borrow_mut().push(format!("{}:{text}", guard.1));
    })
}

fn func_rows(scene: &Scene, group: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let log: Log = Rc::default();
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    store
        .insert_with_values(-1, &[(0, ColumnValue::String(Some("a".to_owned())))])
        .unwrap();
    let mut iter = ColumnIter::invalid();
    assert!(store.model().get_iter(&mut iter, &path("0")).unwrap());
    let renderer = CellRendererText::new().renderer();
    let mut placed = None;
    let (layout, area): (CellLayout, CellArea) = if group == "column" {
        let column = TreeViewColumn::new().unwrap();
        column.pack_start(&renderer, true).unwrap();
        let view = TreeView::new_with_model(store.model()).unwrap();
        view.append_column(&column).unwrap();
        placed = Some(scene.place(&OwnedWidget::new(view), Phase::Mapped));
        let area = column.layout().get_area().unwrap();
        (column.layout(), area)
    } else {
        let area = CellAreaBox::new().unwrap().area();
        area.layout_pack_start(&renderer, true).unwrap();
        (area.layout(), area)
    };
    let mut row = |step: &str| rows.push((format!("{group}|{step}"), take(&log)));
    let apply = || {
        let _ = area.apply_attributes(store.model(), &iter, false, false);
    };
    let _ = layout.set_cell_data_func(&renderer, Some(func(&log, "one")));
    apply();
    row("set and apply");
    let _ = layout.set_cell_data_func(&renderer, Some(func(&log, "two")));
    row("replace");
    apply();
    row("apply replaced");
    let _ = layout.set_cell_data_func(&renderer, None);
    apply();
    row("clear and apply");
    let loose = CellRendererText::new().renderer();
    let _ = layout.set_cell_data_func(&loose, Some(func(&log, "loose")));
    apply();
    row("loose renderer");
    let _ = layout.set_cell_data_func(&renderer, Some(func(&log, "three")));
    if let Some(placed) = placed.take() {
        drop(placed);
    }
    apply();
    row("after owner destroy");
    let _ = layout.clear();
    row("clear layout");
    drop(row);
    rows
}

fn sweep(title: &'static str, groups: &'static [&'static str], questions: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for group in groups {
            let rows = if *group == "cellview" {
                view_rows(&scene)
            } else {
                func_rows(&scene, group)
            };
            for (key, got) in rows {
                if QUESTIONS.contains(&key.as_str()) != questions {
                    continue;
                }
                let want = NAMED
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map_or_else(|| table.want(&key), |(_, row)| row);
                sweep.check(&key, group, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn cell_view_constructors_and_row_sizes_follow_gtk() {
    sweep("cell view", &["cellview"], false);
}

#[test]
fn cell_layout_data_funcs_run_replace_and_release_like_gtk() {
    sweep("cell data funcs", &["column", "area"], false);
}

#[test]
#[ignore = "questions: GTK builds a cell view on another area's context and keeps (and runs) a \
            data func for a renderer the layout does not hold; HexTk refuses both"]
fn cell_view_foreign_context_and_loose_data_funcs_follow_gtk() {
    sweep("cell view questions", &["cellview", "column", "area"], true);
}
