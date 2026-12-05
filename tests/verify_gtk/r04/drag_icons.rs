//! Module: hex_toolkit.tests.verify_gtk.r04.drag_icons
//! Purpose: Check gtk_tree_view_create_row_drag_icon and gtk_icon_view_create_drag_icon against
//! GTK 3.24: an icon for a laid-out row or item (size, one-pixel black frame or none), none for a
//! path naming nothing, none before realize and after destroy.
//! Created: 2026-11-27
//! Architecture: Rows come from probes/drag_icons.out (V/probes/gtk2-r04/drag_icons.c): a tree
//! view without headers in the 100x80 scene window, an icon view in a 200x150 scrolled window.
//! Tree icon heights print against the row height ("1r+2"), icon view icons against the item's
//! tip area ("item+0x+0"): the fixture's line metrics are an open k04 difference. The icons
//! render on the software renderer.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, text};
use crate::gtk_r04_support::KEY_FIELDS;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellRenderContext, CellRendererText};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnListStore, ColumnType};
use hex_toolkit::icon_view::IconView;
use hex_toolkit::renderer::{Renderer, VectorRenderedFrame};
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::vector_render::VectorCoverage;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/drag_icons.out");
const SETTLE: Duration = Duration::from_millis(50);
const HOLDER_WIDTH: i32 = 200;
const HOLDER_HEIGHT: i32 = 150;
const SCAN_LIMIT: u32 = 4096;
/// The probe's paths; "1:0" is a list path one level too deep (icon views read its first
/// index as GTK does; for tree views it is the question test's).
const PATHS: [&str; 2] = ["1", "9"];
const DEEP_PATH: &str = "1:0";

fn store() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        store.insert_with_values(-1, &[(0, text(name))]).unwrap();
    }
    store
}

fn size(frame: &VectorRenderedFrame) -> (u32, u32) {
    let surface = frame.surface();
    let width = (0..SCAN_LIMIT)
        .take_while(|x| surface.pixel(*x, 0).is_some())
        .count() as u32;
    let height = (0..SCAN_LIMIT)
        .take_while(|y| surface.pixel(0, *y).is_some())
        .count() as u32;
    (width, height)
}

fn black(frame: &VectorRenderedFrame, x: u32, y: u32) -> &'static str {
    match frame.surface().pixel(x, y) {
        Some(p) if p.red == 0 && p.green == 0 && p.blue == 0 => "black",
        _ => "color",
    }
}

/// "102x1r+2/black": width, height against the row height, frame corner; the probe's middle pixel
/// is the theme's view background (Adwaita in GTK), so it is not compared (k10 theme lesson).
fn describe_tree(frame: Option<VectorRenderedFrame>, row: i32) -> String {
    let Some(frame) = frame else {
        return "null".to_owned();
    };
    let (width, height) = size(&frame);
    let height = if row > 0 && height as i32 > row {
        format!("1r+{}", height as i32 - row)
    } else {
        height.to_string()
    };
    format!("{width}x{height}/{}", black(&frame, 0, 0))
}

/// GTK's tree row without each icon's middle-pixel field.
fn without_middle(gtk: &str) -> String {
    gtk.split(' ')
        .map(|step| {
            if step.matches('/').count() == 2 {
                step.rsplit_once('/').map_or(step, |(head, _)| head)
            } else {
                step
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn describe_item(frame: Option<VectorRenderedFrame>, item: (i32, i32)) -> String {
    let Some(frame) = frame else {
        return "null".to_owned();
    };
    let (width, height) = size(&frame);
    format!(
        "item{:+}x{:+}",
        width as i32 - item.0,
        height as i32 - item.1
    )
}

fn tree_row(scene: &Scene, phase: Phase, paths: &[&str]) -> String {
    let model = store();
    let view = TreeView::new_with_model(model.model()).unwrap();
    let column = TreeViewColumn::new_with_attributes(
        "Name",
        &CellRendererText::new().renderer(),
        &[("text", 0)],
    )
    .unwrap();
    view.append_column(&column).unwrap();
    view.set_headers_visible(false).unwrap();
    let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
    scene.settle_for(SETTLE);
    let row = if matches!(phase, Phase::Mapped | Phase::Hidden) {
        view.get_background_area(Some(&path("0")), None)
            .map_or(0, |area| area.height)
    } else {
        0
    };
    let renderer = Renderer::software();
    let context = CellRenderContext::for_widget(&view.widget()).ok();
    let out: Vec<String> = paths
        .iter()
        .map(|text| {
            let frame = context.as_ref().and_then(|context| {
                view.create_row_drag_icon(
                    &path(text),
                    context,
                    &renderer,
                    RgbProfile::Srgb,
                    VectorCoverage::Center,
                )
                .ok()
            });
            format!("{text}:{}", describe_tree(frame, row))
        })
        .collect();
    drop(placed);
    out.join(" ")
}

fn icon_item(scene: &Scene, phase: Phase, paths: &[&str]) -> String {
    let model = store();
    let view = IconView::new_with_model(model.model()).unwrap();
    view.set_text_column(0).unwrap();
    let sw = ScrolledWindow::new().unwrap();
    sw.set_policies(ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::External,
        vertical: ScrolledWindowPolicy::External,
    })
    .unwrap();
    sw.widget()
        .set_size_request(HOLDER_WIDTH, HOLDER_HEIGHT)
        .unwrap();
    sw.add(OwnedWidget::new(view.clone())).unwrap();
    view.widget().show().unwrap();
    let mut placed: Option<Placed> = None;
    if phase != Phase::Unrealized {
        placed = Some(scene.place(&OwnedWidget::new(sw), Phase::Mapped));
        scene.settle_for(SETTLE);
        match phase {
            Phase::Hidden => view.widget().hide().unwrap(),
            Phase::Destroyed => view.widget().destroy(),
            _ => {}
        }
    }
    let item = if matches!(phase, Phase::Mapped | Phase::Hidden) {
        let tooltip = Tooltip::new();
        let _ = view.set_tooltip_item(&tooltip, &path("1"));
        tooltip.tip_area().map_or((0, 0), |a| (a.width, a.height))
    } else {
        (0, 0)
    };
    let renderer = Renderer::software();
    let context = CellRenderContext::for_widget(&view.widget()).ok();
    let out: Vec<String> = paths
        .iter()
        .map(|text| {
            let frame = context.as_ref().and_then(|context| {
                view.create_drag_icon(
                    &path(text),
                    context,
                    &renderer,
                    RgbProfile::Srgb,
                    VectorCoverage::Center,
                )
                .ok()
            });
            format!("{text}:{}", describe_item(frame, item))
        })
        .collect();
    drop(placed);
    out.join(" ")
}

/// GTK's row without the deep-path step (the question test below).
fn without_deep(gtk: &str) -> String {
    gtk.split(' ')
        .filter(|step| !step.starts_with(&format!("{DEEP_PATH}:")))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn tree_view_row_drag_icon_frames_a_laid_out_row_only_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("tree view row drag icon");
        for phase in Phase::ALL {
            let got = tree_row(&scene, phase, &PATHS);
            let want = without_middle(&without_deep(
                table.want(&format!("{}|tree", phase.label())),
            ));
            sweep.check("create_row_drag_icon", phase.label(), got, want);
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_drag_icon_is_the_padded_item_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("icon view drag icon");
        for phase in Phase::ALL {
            let got = icon_item(&scene, phase, &[PATHS[0], PATHS[1], DEEP_PATH]);
            let want = table.want(&format!("{}|icon", phase.label())).to_owned();
            sweep.check("create_drag_icon", phase.label(), got, want);
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "question: for a list path one level too deep (\"1:0\") GTK's create_row_drag_icon \
            draws row 1 (gtk_list_store_get_iter reads the first index); HexTk's views resolve \
            paths exactly (gtk-k05 decision) and return no icon"]
fn tree_view_row_drag_icon_takes_a_too_deep_list_path_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let got = tree_row(&scene, Phase::Mapped, &[DEEP_PATH]);
        let gtk = table.want("mapped|tree");
        let want = gtk
            .split(' ')
            .find(|step| step.starts_with(&format!("{DEEP_PATH}:")))
            .unwrap();
        assert_eq!(
            got,
            without_middle(want),
            "TreeView::create_row_drag_icon deep path [mapped]"
        );
    });
}
