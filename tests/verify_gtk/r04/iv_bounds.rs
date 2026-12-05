//! Module: hex_toolkit.tests.verify_gtk.r04.iv_bounds
//! Purpose: Sweep the GtkIconView typed accessors (repeated, extreme and guarded writes), item
//! queries, tooltip context and tip areas, the cell-area property and the constructors at their
//! edges against GTK 3.24, unrealized, mapped, hidden and destroyed.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh view over (text, int, pixbuf) rows "a" "b" "c" with
//! text column 0 inside a 200x150 scrolled window without scrollbars (probes/iv_bounds.out from
//! V/probes/gtk2-r04/iv_bounds.c), so the toplevel never grows to the view (k05 open item).
//! Destroyed rows follow HexTk's terminal-destroy table below.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, show_path, text};
use crate::gtk_r04_support::{KEY_FIELDS, Steps, bit, destroyed_or};
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::icon_view::{IconView, IconViewDropPosition};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/iv_bounds.out");
const HOLDER_WIDTH: i32 = 200;
const HOLDER_HEIGHT: i32 = 150;
const ICON_SIDE: u32 = 8;
const SETTLE: Duration = Duration::from_millis(50);
const SENTINEL: GdkRectangle = GdkRectangle {
    x: -9,
    y: -9,
    width: -9,
    height: -9,
};
/// GTK crashes on an unrealized view's tooltip context and tip areas (probe rows "crash").
const GTK_CRASH_ROWS: [&str; 2] = ["tooltip_context", "tooltip_areas"];
/// Terminal destroy: a destroyed view refuses every write and keeps the state its destroy left
/// (no notify); GTK's disposed view takes the writes.
const DESTROYED_ROWS: [(&str, &str); 13] = [
    ("activate_on_single_click", "0 0[] 0[] 0[]"),
    ("item_orientation", "1 1[] 1[] 1[]"),
    ("columns", "-1 -1[] -1[] -1[] -1[]"),
    ("item_width", "-1 -1[] -1[] -1[] -1[]"),
    ("spacing", "0 0[] 0[] 0[] 0[]"),
    ("row_spacing", "6 6[] 6[] 6[] 6[]"),
    ("column_spacing", "6 6[] 6[] 6[] 6[]"),
    ("margin", "6 6[] 6[] 6[] 6[]"),
    ("item_padding", "6 6[] 6[] 6[] 6[]"),
    ("text_column", "0 0[] 0[] 0[] 0[] 0[] 0[]"),
    ("markup_column", "-1 -1[] -1[] -1[] -1[] -1[] -1[]"),
    ("tooltip_column", "-1 -1[] -1[] -1[] -1[] -1[] -1[]"),
    (
        "pixbuf_column",
        "-1/0 -1/0[] -1/0[] -1/0[] -1/0[] -1/0[] -1/0[]",
    ),
];
/// gtk_icon_view_set_tooltip_cell with a renderer the area does not pack leaves its rectangle
/// uninitialized (the probe printed stack zeros); HexTk sets no tip area (k04 misuse row).
const LOOSE_CELL_ROW: (&str, &str) = ("loose-cell:0,0,0,0", "loose-cell:unset");

struct Row {
    view: IconView,
    tooltip: Tooltip,
    steps: Steps,
}

type Member = fn(&mut Row);

fn cells_of(view: &IconView) -> Vec<hex_toolkit::cell_renderer::CellRenderer> {
    view.cell_area()
        .map_or_else(Vec::new, |area| area.layout().get_cells())
}

fn cells(view: &IconView) -> usize {
    view.cell_area()
        .map_or(0, |area| area.layout().get_cells().len())
}

/// A tip rectangle with its height against the text cell height ("t", "t+12"), as the probe
/// prints it: the fixture's line metrics are an open k04 difference.
fn rect(rect: GdkRectangle, text_height: i32) -> String {
    let (x, y, width, height) = (rect.x, rect.y, rect.width, rect.height);
    if text_height > 0 && height == text_height {
        return format!("{x},{y},{width},t");
    }
    if text_height > 0 && height > text_height {
        return format!("{x},{y},{width},t+{}", height - text_height);
    }
    format!("{x},{y},{width},{height}")
}

fn drop_number(position: IconViewDropPosition) -> i32 {
    match position {
        IconViewDropPosition::NoDrop => 0,
        IconViewDropPosition::Into => 1,
        IconViewDropPosition::Left => 2,
        IconViewDropPosition::Right => 3,
        IconViewDropPosition::Above => 4,
        IconViewDropPosition::Below => 5,
    }
}

fn ints(row: &mut Row, get: fn(&IconView) -> i32, set: fn(&IconView, i32), values: &[i32]) {
    row.steps.add(get(&row.view));
    for value in values {
        set(&row.view, *value);
        let now = get(&row.view);
        row.steps.step(now);
    }
}

fn unsigned(row: &mut Row, get: fn(&IconView) -> u32, set: fn(&IconView, u32), values: &[u32]) {
    row.steps.add(get(&row.view));
    for value in values {
        set(&row.view, *value);
        let now = get(&row.view);
        row.steps.step(now);
    }
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("activate_on_single_click", |row| {
            let initial = row.view.get_activate_on_single_click();
            row.steps.add(bit(initial));
            for value in [!initial, !initial, initial] {
                row.view.set_activate_on_single_click(value);
                let now = bit(row.view.get_activate_on_single_click());
                row.steps.step(now);
            }
        }),
        ("item_orientation", |row| {
            let number = |o: BoxOrientation| match o {
                BoxOrientation::Horizontal => 0,
                BoxOrientation::Vertical => 1,
            };
            row.steps.add(number(row.view.get_item_orientation()));
            for value in [
                BoxOrientation::Horizontal,
                BoxOrientation::Horizontal,
                BoxOrientation::Vertical,
            ] {
                let _ = row.view.set_item_orientation(value);
                let now = number(row.view.get_item_orientation());
                row.steps.step(now);
            }
        }),
        ("columns", |row| {
            ints(
                row,
                IconView::get_columns,
                |v, n| {
                    let _ = v.set_columns(n);
                },
                &[3, 3, -5, -1],
            )
        }),
        ("item_width", |row| {
            ints(
                row,
                IconView::get_item_width,
                |v, n| {
                    let _ = v.set_item_width(n);
                },
                &[50, 50, -5, -1],
            )
        }),
        ("spacing", |row| {
            ints(
                row,
                IconView::get_spacing,
                |v, n| {
                    let _ = v.set_spacing(n);
                },
                &[4, 4, -3, 0],
            )
        }),
        ("row_spacing", |row| {
            unsigned(
                row,
                IconView::get_row_spacing,
                |v, n| {
                    let _ = v.set_row_spacing(n);
                },
                &[0, 0, 9, 6],
            )
        }),
        ("column_spacing", |row| {
            unsigned(
                row,
                IconView::get_column_spacing,
                |v, n| {
                    let _ = v.set_column_spacing(n);
                },
                &[0, 0, 9, 6],
            )
        }),
        ("margin", |row| {
            unsigned(
                row,
                IconView::get_margin,
                |v, n| {
                    let _ = v.set_margin(n);
                },
                &[0, 0, 9, 6],
            )
        }),
        ("item_padding", |row| {
            unsigned(
                row,
                IconView::get_item_padding,
                |v, n| {
                    let _ = v.set_item_padding(n);
                },
                &[0, 0, 9, 6],
            )
        }),
        ("text_column", |row| {
            ints(
                row,
                IconView::get_text_column,
                |v, n| {
                    let _ = v.set_text_column(n);
                },
                &[-1, -1, 1, 2, 0, 0],
            )
        }),
        ("markup_column", |row| {
            ints(
                row,
                IconView::get_markup_column,
                |v, n| {
                    let _ = v.set_markup_column(n);
                },
                &[0, 0, 1, 2, -1, -1],
            )
        }),
        ("tooltip_column", |row| {
            ints(
                row,
                IconView::get_tooltip_column,
                |v, n| {
                    let _ = v.set_tooltip_column(n);
                },
                &[0, 0, 9, -2, -1, -1],
            )
        }),
        ("pixbuf_column", |row| {
            let state = |view: &IconView| format!("{}/{}", view.get_pixbuf_column(), cells(view));
            row.steps.add(state(&row.view));
            for value in [2, 2, 0, 1, -1, -1] {
                let _ = row.view.set_pixbuf_column(value);
                let now = state(&row.view);
                row.steps.step(now);
            }
        }),
        ("items", items),
        ("tooltip_context", tooltip_context),
        ("tooltip_areas", tooltip_areas),
        ("cell_area", |row| {
            // GTK compares the property with gtk_cell_layout_get_area: one object in HexTk.
            let own = if row.view.cell_area().is_some() {
                "own"
            } else {
                "null"
            };
            row.steps.add(format!("cell-area:{own}"));
            row.steps.step("");
        }),
        ("constructors", |row| {
            let a = IconView::new().unwrap();
            row.steps.add(format!(
                "new:{},{},{},{},{}",
                if a.get_model().is_some() {
                    "object"
                } else {
                    "null"
                },
                a.get_columns(),
                a.get_text_column(),
                bit(matches!(a.get_visible_range(), Ok(Some(_)))),
                bit(matches!(a.get_item_at_pos(1, 1), Ok(Some(_))))
            ));
            let empty = ColumnListStore::new(&[ColumnType::String]).unwrap();
            let b = IconView::new_with_model(empty.model()).unwrap();
            row.steps.add(format!(
                "empty-model:{},{}",
                if b.get_model().is_some() {
                    "object"
                } else {
                    "null"
                },
                bit(matches!(b.get_visible_range(), Ok(Some(_))))
            ));
            let area = CellAreaBox::new().unwrap().area();
            let marker = CellRendererText::new().renderer();
            area.layout().pack_end(&marker, false).unwrap();
            let own = |view: Result<IconView, _>| match view {
                Ok(view) if cells_of(&view).iter().any(|c| c.id() == marker.id()) => "own",
                _ => "other",
            };
            let first = own(IconView::new_with_area(&area));
            let second = own(IconView::new_with_area(&area));
            row.steps.add(format!("area-shared:{first}/{second}"));
            row.steps.step("");
        }),
    ]
}

const POINTS: [(i64, i64); 4] = [(12, 12), (-5, -5), (190, 140), (1000, 1000)];

fn items(row: &mut Row) {
    let view = row.view.clone();
    for (x, y) in POINTS {
        let value = match view.get_item_at_pos(x, y) {
            Ok(Some((path, cell))) => format!(
                "at:1,{},{}",
                show_path(Some(&path)),
                if cell.is_some() { "cell" } else { "null" }
            ),
            _ => "at:0,null,null".to_owned(),
        };
        row.steps.add(value);
    }
    for (x, y) in POINTS {
        let value = match view.get_dest_item_at_pos(x, y) {
            Ok(Some((path, position))) => format!(
                "dest:1,{},{}",
                show_path(Some(&path)),
                drop_number(position)
            ),
            _ => "dest:0,null,9".to_owned(),
        };
        row.steps.add(value);
    }
    let place = |text: &str| {
        let p = path(text);
        format!(
            "{},{}",
            view.get_item_row(&p).unwrap_or(-1),
            view.get_item_column(&p).unwrap_or(-1)
        )
    };
    row.steps
        .add(format!("row-col:{}/{}", place("2"), place("9")));
    let range = match view.get_visible_range() {
        Ok(Some((first, last))) => format!(
            "range:1,{},{}",
            show_path(Some(&first)),
            show_path(Some(&last))
        ),
        _ => "range:0,null,null".to_owned(),
    };
    row.steps.add(range);
    row.steps.step("");
}

fn context(row: &Row, x: i64, y: i64, keyboard: bool) -> String {
    match row.view.get_tooltip_context(x, y, keyboard) {
        Ok(Some(event)) => format!("1,{}", show_path(Some(&event.path))),
        _ => "0,null".to_owned(),
    }
}

fn tooltip_context(row: &mut Row) {
    for (x, y, keyboard) in [
        (12, 12, false),
        (190, 140, false),
        (-3, -3, false),
        (0, 0, true),
    ] {
        let value = format!("ctx:{}", context(row, x, y, keyboard));
        row.steps.add(value);
    }
    let _ = row.view.set_cursor(&path("1"), None, false);
    row.steps.take();
    let value = format!("keyboard-cursor:{}", context(row, 0, 0, true));
    row.steps.add(value);
    row.steps.step("");
}

fn tip(row: &Row, text_height: i32) -> String {
    let area = row.tooltip.tip_area();
    let _ = row.tooltip.set_tip_area(Some(SENTINEL));
    match area {
        Some(area) if area != SENTINEL => rect(area, text_height),
        _ => "unset".to_owned(),
    }
}

fn tooltip_areas(row: &mut Row) {
    row.steps.add("layout:ok");
    let _ = row.tooltip.set_tip_area(Some(SENTINEL));
    let view = row.view.clone();
    let one = path("1");
    let text = view
        .cell_area()
        .and_then(|area| area.layout().get_cells().into_iter().next());
    let _ = view.set_tooltip_cell(&row.tooltip, &one, text.as_ref());
    let t = match row.tooltip.tip_area() {
        Some(area) if area != SENTINEL && area.height > 0 => area.height,
        _ => 0,
    };
    let _ = row.tooltip.set_tip_area(Some(SENTINEL));
    let _ = view.set_tooltip_item(&row.tooltip, &one);
    let value = format!("item:{}", tip(row, t));
    row.steps.add(value);
    let _ = view.set_tooltip_cell(&row.tooltip, &one, text.as_ref());
    let value = format!("cell:{}", tip(row, t));
    row.steps.add(value);
    let _ = view.set_tooltip_cell(&row.tooltip, &one, None);
    let value = format!("null-cell:{}", tip(row, t));
    row.steps.add(value);
    let loose = CellRendererText::new().renderer();
    let _ = view.set_tooltip_cell(&row.tooltip, &one, Some(&loose));
    let value = format!("loose-cell:{}", tip(row, t));
    row.steps.add(value);
    let _ = view.set_tooltip_item(&row.tooltip, &path("9"));
    let value = format!("far:{}", tip(row, t));
    row.steps.add(value);
    row.steps.step("");
}

fn build() -> (IconView, OwnedWidget) {
    let pixel_type = ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>());
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32, pixel_type]).unwrap();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, red).unwrap(),
        RgbProfile::Srgb,
    ));
    for (index, name) in ["a", "b", "c"].iter().enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (0, text(name)),
                    (1, ColumnValue::I32(index as i32)),
                    (2, ColumnValue::boxed(pixels.clone())),
                ],
            )
            .unwrap();
    }
    let view = IconView::new_with_model(store.model()).unwrap();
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
    (view, OwnedWidget::new(sw))
}

fn place(scene: &Scene, view: &IconView, holder: &OwnedWidget, phase: Phase) -> Placed {
    if phase == Phase::Unrealized {
        return scene.place(holder, phase);
    }
    let placed = scene.place(holder, Phase::Mapped);
    scene.settle_for(SETTLE);
    match phase {
        Phase::Hidden => view.widget().hide().unwrap(),
        Phase::Destroyed => view.widget().destroy(),
        _ => {}
    }
    placed
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, member) in members() {
                if !names.contains(&name)
                    || (phase == Phase::Unrealized && GTK_CRASH_ROWS.contains(&name))
                {
                    continue;
                }
                let (view, holder) = build();
                let placed = place(&scene, &view, &holder, phase);
                let mut row = Row {
                    view: view.clone(),
                    tooltip: Tooltip::new(),
                    steps: Steps::new(Some(Notes::watch(&view.widget()))),
                };
                member(&mut row);
                let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
                drop(placed);
                let gtk = table.want(&format!("{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk).to_owned()
                } else {
                    gtk.replace(LOOSE_CELL_ROW.0, LOOSE_CELL_ROW.1)
                };
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_accessors_take_repeated_extreme_and_guarded_writes_like_gtk() {
    sweep_members(
        "icon view accessors",
        &[
            "activate_on_single_click",
            "item_orientation",
            "columns",
            "item_width",
            "spacing",
            "row_spacing",
            "column_spacing",
            "margin",
            "item_padding",
        ],
    );
}

#[test]
fn icon_view_model_columns_refuse_mistyped_columns_like_gtk() {
    sweep_members(
        "icon view model columns",
        &[
            "text_column",
            "markup_column",
            "tooltip_column",
            "pixbuf_column",
        ],
    );
}

#[test]
fn icon_view_item_queries_answer_edges_like_gtk() {
    sweep_members(
        "icon view item queries",
        &["items", "cell_area", "constructors"],
    );
}

#[test]
fn icon_view_tooltip_context_and_tip_areas_follow_gtk() {
    sweep_members("icon view tooltips", &["tooltip_context", "tooltip_areas"]);
}
