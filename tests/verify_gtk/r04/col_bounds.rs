//! Module: hex_toolkit.tests.verify_gtk.r04.col_bounds
//! Purpose: Sweep the GtkTreeViewColumn typed accessors (repeated, clamped and guarded writes),
//! its cell layout members with renderers it does not pack, its constructors and its read-only
//! width, x-offset and cell-area properties against GTK 3.24, for a column alone, in a mapped
//! view and orphaned by its view's destroy.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh "Name" column over text column 0 beside an "Extra"
//! column (probes/col_bounds.out from V/probes/gtk2-r04/col_bounds.c). Notifications come from
//! the column's changed signal under GTK's property names. A column has no destroy of its own:
//! its lifecycle states are alone, viewed and orphaned (the view destroyed), as in gtk-k05.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_column_props::property_name;
use crate::gtk_k05_support::text;
use crate::gtk_r04_support::{KEY_FIELDS, Steps, bit};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox};
use hex_toolkit::cell_renderer::{
    CellDataFunc, CellRenderContext, CellRenderer, CellRendererText, CellValue,
};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{TreeColumnSizing, TreeViewColumn};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/col_bounds.out");
const STATES: [&str; 3] = ["alone", "viewed", "orphaned"];
const SETTLE: Duration = Duration::from_millis(30);
const ALLOCATION_SETTLE: Duration = Duration::from_millis(100);

struct Row {
    column: TreeViewColumn,
    extra: TreeViewColumn,
    cell: CellRenderer,
    loose: CellRenderer,
    model: ColumnModel,
    store: ColumnListStore,
    view: Option<TreeView>,
    notes: Rc<RefCell<Vec<String>>>,
    steps: Steps,
}

impl Row {
    fn add(&mut self, value: impl std::fmt::Display) {
        self.steps.add(value);
    }

    /// A value with the column's notify names since the last step, as the probe's step().
    fn step(&mut self, value: impl std::fmt::Display) {
        let names = std::mem::take(&mut *self.notes.borrow_mut()).join(",");
        self.steps.add(format!("{value}[{names}]"));
    }

    fn cells(&self) -> usize {
        self.column.layout().get_cells().len()
    }

    fn iter(&self, path: &str) -> ColumnIter {
        let mut iter = ColumnIter::invalid();
        assert!(self.model.get_iter_from_string(&mut iter, path).unwrap());
        iter
    }

    fn fill(&self, path: &str) {
        let iter = self.iter(path);
        let _ = self
            .column
            .cell_set_cell_data(&self.model, &iter, false, false);
    }
}

/// Whether the column lays out the area's cells: a renderer packed into the area shows among
/// the column's cells (CellArea has no public identity; the marker stays packed).
fn packs_into(area: &CellArea, column: &TreeViewColumn) -> bool {
    let marker = CellRendererText::new().renderer();
    if area.layout().pack_end(&marker, false).is_err() {
        return false;
    }
    let found = column
        .layout()
        .get_cells()
        .iter()
        .any(|cell| cell.id() == marker.id());
    found
}

fn text_of(renderer: &CellRenderer) -> String {
    match renderer.get_property("text") {
        Ok(CellValue::String(Some(text))) => text,
        _ => "null".to_owned(),
    }
}

fn set_text(renderer: &CellRenderer, value: &str) {
    renderer
        .set_property("text", CellValue::String(Some(value.to_owned())))
        .unwrap();
}

type Member = fn(&mut Row);

fn flag(row: &mut Row, get: fn(&TreeViewColumn) -> bool, set: fn(&TreeViewColumn, bool)) {
    let initial = get(&row.column);
    row.add(bit(initial));
    for value in [!initial, !initial, initial] {
        set(&row.column, value);
        let now = bit(get(&row.column));
        row.step(now);
    }
}

fn order_number(order: TreeSortOrder) -> i32 {
    match order {
        TreeSortOrder::Ascending => 0,
        TreeSortOrder::Descending => 1,
    }
}

fn sizing_number(sizing: TreeColumnSizing) -> i32 {
    match sizing {
        TreeColumnSizing::GrowOnly => 0,
        TreeColumnSizing::Autosize => 1,
        TreeColumnSizing::Fixed => 2,
    }
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("clickable", |row| {
            flag(
                row,
                TreeViewColumn::get_clickable,
                TreeViewColumn::set_clickable,
            )
        }),
        ("expand", |row| {
            flag(row, TreeViewColumn::get_expand, TreeViewColumn::set_expand)
        }),
        ("reorderable", |row| {
            flag(
                row,
                TreeViewColumn::get_reorderable,
                TreeViewColumn::set_reorderable,
            )
        }),
        ("resizable", |row| {
            flag(
                row,
                TreeViewColumn::get_resizable,
                TreeViewColumn::set_resizable,
            )
        }),
        ("sort_indicator", |row| {
            flag(
                row,
                TreeViewColumn::get_sort_indicator,
                TreeViewColumn::set_sort_indicator,
            )
        }),
        ("visible", |row| {
            flag(
                row,
                TreeViewColumn::get_visible,
                TreeViewColumn::set_visible,
            )
        }),
        ("alignment", |row| {
            row.add(format!("{:.3}", row.column.get_alignment()));
            for value in [0.25, 0.25, 1.5, -1.0, 0.5] {
                let _ = row.column.set_alignment(value);
                let now = format!("{:.3}", row.column.get_alignment());
                row.step(now);
            }
        }),
        ("spacing", |row| {
            row.add(row.column.get_spacing());
            for value in [4, 4, -3, 0] {
                let _ = row.column.set_spacing(value);
                let now = row.column.get_spacing();
                row.step(now);
            }
        }),
        ("sort_order", |row| {
            row.add(order_number(row.column.get_sort_order()));
            for order in [
                TreeSortOrder::Descending,
                TreeSortOrder::Descending,
                TreeSortOrder::Ascending,
            ] {
                row.column.set_sort_order(order);
                let now = order_number(row.column.get_sort_order());
                row.step(now);
            }
        }),
        ("sizing", |row| {
            row.add(sizing_number(row.column.get_sizing()));
            for sizing in [
                TreeColumnSizing::Fixed,
                TreeColumnSizing::Fixed,
                TreeColumnSizing::Autosize,
                TreeColumnSizing::GrowOnly,
            ] {
                let _ = row.column.set_sizing(sizing);
                let now = sizing_number(row.column.get_sizing());
                row.step(now);
            }
        }),
        ("reads", |row| {
            let widget = if row.column.get_widget().is_some() {
                "object"
            } else {
                "null"
            };
            let sized = |width: i32| if width > 0 { "sized" } else { "0" };
            let values = [
                format!("widget:{widget}"),
                format!("width:{}", sized(row.column.get_width())),
                format!(
                    "x-offset:{}/{}",
                    row.column.get_x_offset(),
                    sized(row.extra.get_x_offset())
                ),
                format!(
                    "cell-area:{}",
                    if packs_into(&row.column.get_cell_area(), &row.column) {
                        "own"
                    } else {
                        "other"
                    }
                ),
            ];
            for value in values {
                row.add(value);
            }
            row.step("");
        }),
        ("pack", |row| {
            let (cell, loose) = (row.cell.clone(), row.loose.clone());
            let _ = row.column.pack_start(&cell, true);
            let now = format!("start-again:{}", row.cells());
            row.step(now);
            let _ = row.column.pack_end(&cell, true);
            let now = format!("end-again:{}", row.cells());
            row.step(now);
            let _ = row.column.pack_end(&loose, false);
            let now = format!("end-new:{}", row.cells());
            row.step(now);
            let _ = row.column.pack_start(&loose, false);
            let now = format!("start-packed:{}", row.cells());
            row.step(now);
        }),
        ("attributes", |row| {
            let (cell, loose) = (row.cell.clone(), row.loose.clone());
            let _ = row.column.add_attribute(&loose, "text", 0);
            row.fill("1");
            let now = format!("add-loose:{}/{}", text_of(&cell), text_of(&loose));
            row.step(now);
            let _ = row.column.clear_attributes(&loose);
            let now = format!("clear-loose:{}", text_of(&cell));
            row.step(now);
            // GTK's cell_set_cell_data returns at once for a NULL model; Rust has no NULL model.
            set_text(&cell, "z");
            let now = format!("null-model:{}", text_of(&cell));
            row.step(now);
            let _ = row.column.set_attributes(&cell, &[("text", 0)]);
            row.fill("1");
            let now = format!("set-again:{}", text_of(&cell));
            row.step(now);
            let _ = row.column.clear_attributes(&cell);
            set_text(&cell, "z");
            row.fill("1");
            let now = format!("cleared:{}", text_of(&cell));
            row.step(now);
            let _ = row.column.clear_attributes(&cell);
            let now = format!("cleared-again:{}", text_of(&cell));
            row.step(now);
        }),
        ("data_func_packed", |row| {
            let calls = Rc::new(Cell::new(0));
            let sink = calls.clone();
            let function: CellDataFunc = Rc::new(move |_, _, _, _| sink.set(sink.get() + 1));
            let cell = row.cell.clone();
            let _ = row.column.set_cell_data_func(&cell, Some(function));
            row.fill("0");
            let now = format!("packed:{}", calls.get());
            row.step(now);
            let now = format!("null-model:{}", calls.get());
            row.step(now);
            let _ = row.column.set_cell_data_func(&cell, None);
            row.fill("0");
            let now = format!("unset:{}/{}", calls.get(), text_of(&cell));
            row.step(now);
        }),
        ("clear", |row| {
            let _ = row.column.clear();
            let now = format!("clear:{}", row.cells());
            row.step(now);
            let _ = row.column.clear();
            let now = format!("again:{}", row.cells());
            row.step(now);
            let _ = row.column.queue_resize();
            row.step("queue_resize");
        }),
        ("constructors", |row| {
            let renderer = CellRendererText::new().renderer();
            let a = TreeViewColumn::new_with_attributes("", &renderer, &[("text", 0)]).unwrap();
            row.add(format!(
                "attributes-empty-title:{}/{}",
                a.get_title(),
                a.layout().get_cells().len()
            ));
            let area = CellAreaBox::new().unwrap().area();
            let own = |column: Result<TreeViewColumn, _>| match column {
                Ok(column) if packs_into(&area, &column) => "own",
                _ => "other",
            };
            let first = own(TreeViewColumn::new_with_cell_area(&area));
            let second = own(TreeViewColumn::new_with_cell_area(&area));
            row.add(format!("area-shared:{first}/{second}"));
            let c = TreeViewColumn::new().unwrap();
            row.add(format!("new:{}/{}", c.get_title(), bit(c.get_visible())));
            row.step("");
        }),
    ]
}

fn build(scene: &Scene, state: usize) -> (Row, Option<Placed>) {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    for (index, name) in ["a", "b", "c"].iter().enumerate() {
        store
            .insert_with_values(-1, &[(0, text(name)), (1, ColumnValue::I32(index as i32))])
            .unwrap();
    }
    let cell = CellRendererText::new().renderer();
    let column = TreeViewColumn::new_with_attributes("Name", &cell, &[("text", 0)]).unwrap();
    let extra = TreeViewColumn::new_with_attributes(
        "Extra",
        &CellRendererText::new().renderer(),
        &[("text", 0)],
    )
    .unwrap();
    let mut placed = None;
    let mut view = None;
    if state > 0 {
        let tree = TreeView::new_with_model(store.model()).unwrap();
        tree.append_column(&column).unwrap();
        tree.append_column(&extra).unwrap();
        placed = Some(scene.place(&OwnedWidget::new(tree.clone()), Phase::Mapped));
        scene.settle_for(SETTLE);
        if state == 2 {
            tree.widget().destroy();
        }
        view = Some(tree);
    }
    let notes = Rc::new(RefCell::new(Vec::new()));
    let sink = notes.clone();
    column.connect_changed(move |property| {
        sink.borrow_mut().push(property_name(*property).to_owned())
    });
    let row = Row {
        column,
        extra,
        cell,
        loose: CellRendererText::new().renderer(),
        model: store.model().clone(),
        store,
        view,
        notes,
        steps: Steps::new(None),
    };
    (row, placed)
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (state, label) in STATES.iter().enumerate() {
            for (name, member) in members() {
                if !names.contains(&name) {
                    continue;
                }
                let (mut row, placed) = build(&scene, state);
                member(&mut row);
                let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
                drop(placed);
                let want = table.want(&format!("{label}|{name}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_column_flag_accessors_take_repeated_writes_and_notify_once_like_gtk() {
    sweep_members(
        "tree column flags",
        &[
            "clickable",
            "expand",
            "reorderable",
            "resizable",
            "sort_indicator",
            "visible",
        ],
    );
}

#[test]
fn tree_column_value_accessors_clamp_and_refuse_like_gtk() {
    sweep_members(
        "tree column values",
        &["alignment", "spacing", "sort_order", "sizing", "reads"],
    );
}

#[test]
fn tree_column_cell_layout_members_refuse_strangers_and_repeats_like_gtk() {
    sweep_members(
        "tree column cell layout",
        &[
            "pack",
            "attributes",
            "data_func_packed",
            "clear",
            "constructors",
        ],
    );
}

/// cell_get_size measures the last row data: "a" then a wider text of the same height; sizes
/// compare as "sized" (fixture glyph and line metrics are an open k04 difference, 13x20 vs 12x21).
#[test]
fn tree_column_cell_get_size_measures_the_last_row_data_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (row, placed) = build(&scene, 1);
        let view = row.view.clone().unwrap();
        let context = CellRenderContext::for_widget(&view.widget()).unwrap();
        row.fill("0");
        let (width, height) = row.column.cell_get_size(&context).unwrap();
        let iter = row.iter("0");
        row.store
            .set_value(&iter, 0, text("wide wide wide"))
            .unwrap();
        row.fill("0");
        let (wide, high) = row.column.cell_get_size(&context).unwrap();
        drop(placed);
        let sized = |value: u32| if value > 0 { "sized" } else { "0" };
        let got = format!(
            "a:-9,-9,{},{} wide:{},{}",
            sized(width),
            sized(height),
            if wide > width { "wider" } else { "same" },
            if high == height { "same" } else { "other" }
        );
        let gtk = table.want("viewed|size");
        let first: Vec<&str> = gtk.split(' ').next().unwrap().split(',').collect();
        let gtk_sized = |field: &str| {
            if field.parse::<i32>().unwrap() > 0 {
                "sized"
            } else {
                "0"
            }
        };
        let wide = gtk.split(' ').nth(1).unwrap();
        let want = format!(
            "{},{},{},{} {wide}",
            first[0],
            first[1],
            gtk_sized(first[2]),
            gtk_sized(first[3])
        );
        assert_eq!(got, want, "TreeViewColumn::cell_get_size [viewed]");
    });
}

/// width and x-offset notify while a view allocates its columns and when a removal moves one;
/// GTK notifies once per allocation pass, so the rows compare which names notified, not how often.
#[test]
fn tree_column_width_and_x_offset_notify_on_allocation_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (row, _) = build(&scene, 0);
        let log = Rc::new(RefCell::new(Vec::new()));
        for (tag, column) in [("name", &row.column), ("extra", &row.extra)] {
            let sink = log.clone();
            column.connect_changed(move |property| {
                let name = property_name(*property);
                if name == "width" || name == "x-offset" {
                    sink.borrow_mut().push(format!("{tag}:{name}"));
                }
            });
        }
        let take = || {
            let mut names = std::mem::take(&mut *log.borrow_mut());
            names.sort();
            names.dedup();
            format!("[{}]", names.join(","))
        };
        let view = TreeView::new_with_model(&row.model).unwrap();
        view.append_column(&row.column).unwrap();
        view.append_column(&row.extra).unwrap();
        let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        scene.settle_for(ALLOCATION_SETTLE);
        let map = take();
        view.remove_column(&row.column).unwrap();
        scene.settle_for(ALLOCATION_SETTLE);
        let remove = take();
        let removed = format!(
            "removed:{}/{}",
            if row.column.get_width() > 0 {
                "sized"
            } else {
                "0"
            },
            row.extra.get_x_offset()
        );
        drop(placed);
        scene.settle_for(Duration::from_millis(50));
        let destroy = take();
        let got = format!("map:{map} remove:{remove} {removed} destroy:{destroy}");
        let gtk = table.want("viewed|allocation_notify");
        let unique = |step: &str| {
            let Some((head, list)) = step.split_once('[') else {
                return step.to_owned();
            };
            let mut names: Vec<&str> = list
                .trim_end_matches(']')
                .split(',')
                .filter(|n| !n.is_empty())
                .collect();
            names.sort_unstable();
            names.dedup();
            format!("{head}[{}]", names.join(","))
        };
        let want: Vec<String> = gtk.split(' ').map(unique).collect();
        assert_eq!(got, want.join(" "), "TreeViewColumn width/x-offset notify");
    });
}
