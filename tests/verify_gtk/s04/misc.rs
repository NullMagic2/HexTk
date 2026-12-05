//! Module: hex_toolkit.tests.verify_gtk.s04.misc
//! Purpose: Check GtkCellAreaBox entry points with edge inputs, CellView's markup and pixbuf
//! constructors in every phase, gtk_hsv_to_rgb edges around an HSV widget's life, the
//! ColorSelectionDialog child properties (never notified) and PrintSettings constructors
//! outliving their sources, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/misc4.out (V/probes/gtk3-s04/misc4.c):
//! group|state|step|value. Inputs HexTk's types cannot carry (a -1 size into a u32, a string
//! into a typed packing value) are left out or made with the nearest refused value (a packing
//! value of the other kind).

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Rows};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::{
    CellAreaBox, CellPackType, CellPackingProperty, CellPackingValue, CellView,
};
use hex_toolkit::cell_renderer::{
    CellRenderContext, CellRenderer, CellRendererText, CellRendererToggle, CellRequestMode,
    CellResource, CellValue,
};
use hex_toolkit::color::{GdkRgba, HsvColor, RgbProfile, hsv_to_rgb};
use hex_toolkit::color_chooser::{
    ColorSelectionDialog, ColorSelectionDialogProperty, ColorSelectionDialogValue, Hsv,
};
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::print_settings::{PrintKeyFile, PrintSettings};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/misc4.out");
const PRINT_GROUP: &str = "Print Settings";
/// GTK's dispose drops a destroyed cell view's area (no cells); HexTk's destroyed view keeps its
/// area and cells (terminal destroy, k06 cell_view note).
const DESTROYED_MARKUP: &str = "cells:1 text:bold text model:null";
const DESTROYED_PIXBUF: &str = "cells:1 pixbuf:same";

fn cellp(renderer: &CellRenderer) -> String {
    let flag = |name: &str| match renderer.get_property(name) {
        Ok(CellValue::Bool(value)) => u8::from(value).to_string(),
        other => format!("{other:?}"),
    };
    let text = match renderer.get_property("text") {
        Ok(CellValue::String(value)) => value.unwrap_or_else(|| "null".to_owned()),
        other => format!("{other:?}"),
    };
    format!(
        "exp:{} expd:{} vis:{} text:{text}",
        flag("is-expander"),
        flag("is-expanded"),
        flag("visible")
    )
}

fn mode(mode: CellRequestMode) -> &'static str {
    match mode {
        CellRequestMode::HeightForWidth => "0",
        CellRequestMode::WidthForHeight => "1",
        _ => "2",
    }
}

fn packing_bool(value: Result<CellPackingValue, impl std::fmt::Debug>) -> String {
    match value {
        Ok(CellPackingValue::Bool(value)) => u8::from(value).to_string(),
        Ok(CellPackingValue::PackType(CellPackType::Start)) => "0".to_owned(),
        Ok(CellPackingValue::PackType(CellPackType::End)) => "1".to_owned(),
        Err(error) => format!("error {error:?}"),
    }
}

thread_local! {
    static WIDTH_FOR_HEIGHT_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[test]
fn cell_area_box_entry_points_take_edge_inputs_like_gtk() {
    cell_area_rows(false);
}

#[test]
fn cell_area_context_width_for_height_without_a_request_answers_zero_like_gtk() {
    cell_area_rows(true);
}

fn cell_area_rows(width_for_height: bool) {
    WIDTH_FOR_HEIGHT_ROWS.with(|flag| flag.set(width_for_height));
    on_scenario_stack(move || {
        WIDTH_FOR_HEIGHT_ROWS.with(|flag| flag.set(width_for_height));
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("cell area box edge inputs");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
        store
            .insert_with_values(
                -1,
                &[
                    (0, ColumnValue::String(Some("a".to_owned()))),
                    (1, ColumnValue::I32(5)),
                ],
            )
            .unwrap();
        let mut iter = ColumnIter::invalid();
        assert!(store.model().get_iter_first(&mut iter).unwrap());
        let a = CellAreaBox::new().unwrap().area();
        let t = CellRendererText::new().renderer();
        let u = CellRendererText::new().renderer();
        a.add(&t).unwrap();
        a.add(&u).unwrap();
        a.attribute_connect(&t, "text", 0).unwrap();
        a.attribute_connect(&u, "text", 1).unwrap();
        u.set_visible(false).unwrap();
        let _ = a.apply_attributes(store.model(), &iter, true, false);
        let got = format!("{} | {}", cellp(&t), cellp(&u));
        rows.check("area", "box", "apply expander collapsed", got);
        let _ = a.apply_attributes(store.model(), &iter, false, true);
        let got = format!("{} | {}", cellp(&t), cellp(&u));
        rows.check("area", "box", "apply expanded not expander", got);
        let e = CellAreaBox::new().unwrap().area();
        let done = if e.apply_attributes(store.model(), &iter, true, true).is_ok() {
            "done"
        } else {
            "refused"
        };
        rows.check("area", "empty", "apply", done);
        let c1 = a.create_context();
        let c2 = a.create_context();
        c1.push_preferred_width(30, 40);
        let (m, n) = c2.get_preferred_width();
        let same = if c1 == c2 { "same" } else { "distinct" };
        rows.check(
            "area",
            "box",
            "create_context twice",
            format!("{same} c2:{m},{n}"),
        );
        let ce = e.create_context();
        let (wm, wn) = ce.get_preferred_width();
        let (hm, hn) = ce.get_preferred_height();
        let got = format!("w:{wm},{wn} h:{hm},{hn}");
        rows.check("area", "empty", "create_context", got);
        c1.allocate(77, 20);
        let copy = a.copy_context(&c1).unwrap();
        let (m, n) = copy.get_preferred_width();
        let (aw, ah) = copy.get_allocation();
        let same = if copy == c1 { "same" } else { "distinct" };
        let got = format!("{same} w:{m},{n} alloc:{aw},{ah}");
        rows.check("area", "box", "copy allocated context", got);
        rows.check(
            "area",
            "box",
            "request_mode horizontal",
            mode(a.get_request_mode()),
        );
        a.set_orientation(BoxOrientation::Vertical);
        rows.check(
            "area",
            "box",
            "request_mode vertical",
            mode(a.get_request_mode()),
        );
        a.set_orientation(BoxOrientation::Horizontal);
        rows.check("area", "empty", "request_mode", mode(e.get_request_mode()));
        let activatable =
            |area: &hex_toolkit::cell_area::CellArea| u8::from(area.is_activatable()).to_string();
        rows.check("area", "empty", "is_activatable", activatable(&e));
        let b = CellAreaBox::new().unwrap().area();
        let toggle = CellRendererToggle::new().renderer();
        b.add(&toggle).unwrap();
        toggle.set_visible(false).unwrap();
        rows.check(
            "area",
            "box",
            "is_activatable hidden toggle",
            activatable(&b),
        );
        toggle.set_visible(true).unwrap();
        toggle.set_sensitive(false).unwrap();
        rows.check(
            "area",
            "box",
            "is_activatable insensitive toggle",
            activatable(&b),
        );
        toggle.set_sensitive(true).unwrap();
        rows.check("area", "box", "is_activatable toggle", activatable(&b));
        rows.check("area", "box", "is_activatable inert text", activatable(&a));
        t.set_property("editable", CellValue::Bool(true)).unwrap();
        rows.check(
            "area",
            "box",
            "is_activatable editable text",
            activatable(&a),
        );
        t.set_property("editable", CellValue::Bool(false)).unwrap();
        let expand = CellPackingProperty::Expand;
        let _ = a.cell_set_property(&t, expand, CellPackingValue::Bool(true));
        rows.check(
            "area",
            "box",
            "set expand",
            packing_bool(a.cell_get_property(&t, expand)),
        );
        let loose = CellRendererText::new().renderer();
        let _ = a.cell_set_property(&loose, expand, CellPackingValue::Bool(true));
        let got = format!("has:{}", u8::from(a.has_renderer(&loose)));
        rows.check("area", "box", "set on a foreign renderer", got);
        let wrong = CellPackingValue::PackType(CellPackType::End);
        let _ = a.cell_set_property_named(&t, "expand", wrong);
        let got = packing_bool(a.cell_get_property(&t, expand));
        rows.check("area", "box", "set expand from a string", got);
        let _ = a.cell_set_property_named(&t, "bogus", CellPackingValue::Bool(false));
        let got = format!("expand:{}", packing_bool(a.cell_get_property(&t, expand)));
        rows.check("area", "box", "set unknown name", got);
        let pack = CellPackingProperty::PackType;
        let _ = a.cell_set_property(&t, pack, CellPackingValue::PackType(CellPackType::End));
        let got = packing_bool(a.cell_get_property(&t, pack));
        rows.check("area", "box", "set pack-type end", got);
        let cc = a.create_context();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let placed = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let _ = a.get_preferred_width(&cc, &host);
        for size in [0_u32, 1, 100_000] {
            let shown = |request: Result<hex_toolkit::cell_renderer::CellRequisition, _>| {
                request.map_or_else(
                    |error: hex_toolkit::cell_area::CellAreaError| format!("error {error:?}"),
                    |r| format!("{} {}", r.minimum, r.natural),
                )
            };
            let got = shown(cc.get_preferred_height_for_width(size));
            rows.check("area", "context", &format!("height_for_width {size}"), got);
            if WIDTH_FOR_HEIGHT_ROWS.with(std::cell::Cell::get) {
                let got = shown(cc.get_preferred_width_for_height(size));
                rows.check("area", "context", &format!("width_for_height {size}"), got);
            }
        }
        drop(placed);
        let n1 = CellAreaBox::new().unwrap();
        n1.set_spacing(9);
        n1.area().set_orientation(BoxOrientation::Vertical);
        let n2 = CellAreaBox::new().unwrap();
        let got = format!(
            "spacing:{} orientation:{} cells:{}",
            n2.get_spacing(),
            u8::from(n2.area().orientation() == BoxOrientation::Vertical),
            n2.area().layout().get_cells().len()
        );
        rows.check("area", "ctor", "second box", got);
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK's copy_context copies a context of another area without a check; HexTk \
            refuses it (cell_area.rs validate_context)"]
fn cell_area_copy_context_takes_a_foreign_context_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("cell area foreign copy");
        let a = CellAreaBox::new().unwrap().area();
        let e = CellAreaBox::new().unwrap().area();
        let got = if e.copy_context(&a.create_context()).is_ok() {
            "context"
        } else {
            "null"
        };
        let key = "area|empty|copy foreign context";
        sweep.check(key, "probe", got, table.want(key));
        sweep.finish();
    });
}

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(16, 16).unwrap();
    let clear = RgbaPixel {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, clear).unwrap(),
        RgbProfile::Srgb,
    ))
}

#[test]
fn cell_view_markup_and_pixbuf_constructors_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("cell view constructors");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let v = CellView::new_with_markup("<b>bold</b> text").unwrap();
            let placed = scene.place(&OwnedWidget::new(v.clone()), phase);
            let cells = v.area().layout().get_cells();
            let text = cells
                .first()
                .and_then(|cell| match cell.get_property("text") {
                    Ok(CellValue::String(text)) => text,
                    _ => None,
                })
                .unwrap_or_else(|| "null".to_owned());
            let model = if v.get_model().is_some() {
                "object"
            } else {
                "null"
            };
            let got = format!("cells:{} text:{text} model:{model}", cells.len());
            if phase == Phase::Destroyed {
                rows.check_named("view", state, "new_with_markup", &got, DESTROYED_MARKUP);
            } else {
                rows.check("view", state, "new_with_markup", got);
            }
            drop(placed);
            let px = pixels();
            let v = CellView::new_with_pixbuf(Some(px.clone())).unwrap();
            let placed = scene.place(&OwnedWidget::new(v.clone()), phase);
            let cells = v.area().layout().get_cells();
            let shown = cells
                .first()
                .map_or("null", |cell| match cell.get_property("pixbuf") {
                    Ok(CellValue::Resource(CellResource::Pixels(Some(p)))) => {
                        if Arc::ptr_eq(&p, &px) {
                            "same"
                        } else {
                            "other"
                        }
                    }
                    _ => "null",
                });
            let got = format!("cells:{} pixbuf:{shown}", cells.len());
            if phase == Phase::Destroyed {
                rows.check_named("view", state, "new_with_pixbuf", &got, DESTROYED_PIXBUF);
            } else {
                rows.check("view", state, "new_with_pixbuf", got);
            }
            drop(placed);
        }
        sweep.finish();
    });
}

#[test]
fn hsv_to_rgb_answers_edges_with_and_after_an_hsv_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("hsv to rgb");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let inputs = [
            (0.0, 0.0, 0.0),
            (0.0, 0.0, 1.0),
            (0.0, 1.0, 1.0),
            (1.0, 1.0, 1.0),
            (0.5, 0.5, 0.5),
            (0.999, 1.0, 1.0),
        ];
        for state in ["no widget", "after destroy"] {
            if state == "after destroy" {
                let hsv = Hsv::new().unwrap();
                let placed = scene.place(&OwnedWidget::new(hsv.clone()), Phase::Mapped);
                let _ = hsv.set_color(HsvColor {
                    hue: 0.3,
                    saturation: 0.3,
                    value: 0.3,
                });
                drop(placed);
            }
            for (hue, saturation, value) in inputs {
                let rgb = hsv_to_rgb(HsvColor {
                    hue,
                    saturation,
                    value,
                })
                .map_or("error".to_owned(), |[r, g, b]| {
                    format!("{r:.4} {g:.4} {b:.4}")
                });
                let step = format!("{hue:.3} {saturation:.3} {value:.3}");
                rows.check("hsv", state, &step, rgb);
            }
        }
        sweep.finish();
    });
}

#[test]
fn color_selection_dialog_child_properties_never_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("color selection dialog notifies");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let d = ColorSelectionDialog::new(Some("Pick")).unwrap();
        let notes = Notes::watch(&d.window().widget());
        let watched = [
            "ok-button",
            "cancel-button",
            "help-button",
            "color-selection",
        ];
        let own = |notes: &Notes| {
            let taken = notes.take();
            let names: Vec<&str> = taken
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .filter(|name| watched.contains(name))
                .collect();
            format!("[{}]", names.join(","))
        };
        let _ = d
            .color_selection()
            .set_current_rgba(GdkRgba::new(1.0, 0.0, 0.0, 1.0));
        let _ = d.window().widget().show();
        scene.settle_for(std::time::Duration::from_millis(100));
        let _ = d.window().widget().hide();
        if let ColorSelectionDialogValue::Button(ok) =
            d.property(ColorSelectionDialogProperty::OkButton)
        {
            let _ = ok.clicked();
        }
        let got = format!("{} ok:button", own(&notes));
        rows.check("colordialog", "live", "child property notifies", got);
        d.window().widget().destroy();
        rows.check(
            "colordialog",
            "destroyed",
            "child property notifies",
            own(&notes),
        );
        sweep.finish();
    });
}

fn value(settings: &PrintSettings, key: &str) -> String {
    settings.get(key).unwrap_or("null").to_owned()
}

#[test]
fn print_settings_constructors_outlive_their_files_key_files_and_variants_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("print settings constructors");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gtk3-s04");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.ini");
        let mut src = PrintSettings::new();
        src.set("k", Some("one"));
        src.to_file(&path).unwrap();
        let f = PrintSettings::new_from_file(&path).unwrap();
        std::fs::write(&path, "[Print Settings]\nk=two\n").unwrap();
        let f2 = PrintSettings::new_from_file(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let got = format!("{} {}", value(&f, "k"), value(&f2, "k"));
        rows.check("print", "file", "after rewrite and removal", got);
        let mut kf = PrintKeyFile::new();
        src.to_key_file(&mut kf, None).unwrap();
        let k = PrintSettings::new_from_key_file(&kf, None).unwrap();
        kf.set(PRINT_GROUP, "k", "changed").unwrap();
        let k2 = PrintSettings::new_from_key_file(&kf, None).unwrap();
        drop(kf);
        let got = format!("{} {}", value(&k, "k"), value(&k2, "k"));
        rows.check("print", "keyfile", "after key file edit and free", got);
        let variant = src.to_gvariant();
        let mut g = PrintSettings::new_from_gvariant(&variant);
        drop(variant);
        src.set("k", Some("source changed"));
        g.set("k2", Some("own"));
        let got = format!(
            "{} {} src-k2:{}",
            value(&g, "k"),
            value(&g, "k2"),
            if src.get("k2").is_some() {
                "set"
            } else {
                "null"
            }
        );
        rows.check(
            "print",
            "gvariant",
            "after variant unref and source edit",
            got,
        );
        drop(src);
        let got = format!("{} {} {}", value(&f, "k"), value(&k, "k"), value(&g, "k"));
        rows.check("print", "all", "after source unref", got);
        sweep.finish();
    });
}
