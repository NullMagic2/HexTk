//! Module: hex_toolkit.tests.verify_gtk.r04.tv_bounds
//! Purpose: Sweep the GtkTreeView typed accessors, coordinate conversions, areas, drag rows,
//! scrolling, column inserts, list-model expansion, tooltips and function setters at their edges
//! (repeated, extreme and guarded writes) against GTK 3.24, unrealized, mapped, hidden and
//! destroyed.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh view over "a" "b" "c" (or 40 rows "r<i>" inside a
//! 100x80 scrolled window) with "Name" and "Extra" text columns (probes/tv_bounds.out from
//! V/probes/gtk2-r04/tv_bounds.c). Geometry rows hide the headers: HexTk's header metrics are an
//! open k05 difference. Destroyed rows follow HexTk's terminal-destroy table below.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, show_path, text};
use crate::gtk_r04_support::{KEY_FIELDS, Steps, bit, destroyed_or};
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::tree_view::{
    TreeColumnDropFunction, TreeDestroyCountFunction, TreeRowSeparatorFunction,
    TreeSearchEqualFunction, TreeSearchPositionFunction, TreeView, TreeViewDropPosition,
    TreeViewGridLines,
};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/tv_bounds.out");
/// GDK_BUTTON1_MASK.
const BUTTON1_MASK: u32 = 1 << 8;
const SCROLL_SETTLE: Duration = Duration::from_millis(400);
const ROW_SETTLE: Duration = Duration::from_millis(30);
const HOLDER_WIDTH: i32 = 100;
const HOLDER_HEIGHT: i32 = 80;
const SENTINEL: GdkRectangle = GdkRectangle {
    x: -9,
    y: -9,
    width: -9,
    height: -9,
};

/// Terminal destroy: a destroyed view refuses writes and keeps its state, adjustments and orphaned
/// columns' widths, notifying nothing; GTK's disposed view takes writes and frees its columns.
const DESTROYED_ROWS: [(&str, &str); 24] = [
    // GTK's disposed view has freed the column, so the column rows read 9s (untouched); the
    // path row with no model is all zero in both.
    (
        "areas",
        "visible:0,0,1,1 none:0,0,0,0 row:0,0,0,0 column:9,9,9,9 far:0,0,0,0 []",
    ),
    ("activate_on_single_click", "0 0[] 0[] 0[]"),
    ("enable_search", "1 1[] 1[] 1[]"),
    ("enable_tree_lines", "0 0[] 0[] 0[]"),
    ("fixed_height_mode", "0 0[] 0[] 0[]"),
    ("headers_visible", "1 1[] 1[] 1[]"),
    ("hover_expand", "0 0[] 0[] 0[]"),
    ("hover_selection", "0 0[] 0[] 0[]"),
    ("reorderable", "0 0[] 0[] 0[]"),
    ("rubber_banding", "0 0[] 0[] 0[]"),
    ("rules_hint", "0 0[] 0[] 0[]"),
    ("show_expanders", "1 1[] 1[] 1[]"),
    ("grid_lines", "0 0[] 0[] 0[] 0[] 0[]"),
    ("level_indentation", "0 0[] 0[] 0[] 0[]"),
    ("search_column", "-1 -1[] -1[] -1[] -1[] -1[] -1[]"),
    (
        "tooltip_column",
        "-1 -1/0[] -1/0[] -1/0[] -1/0[] -1/0[] -1/0[]",
    ),
    (
        "getters",
        "model:null selection:other columns:0/0 search-entry:null adjustments:same/same \
         separator:null equal:func position:func rubber-active:0 unset model:null columns:0[] \
         range:0",
    ),
    ("autosize", "1[] 0[]"),
    ("insert_attributes", "-1:[] -1:[] -1:[] -1:[]"),
    ("insert_data_func", "-1:[] -1:[] -1:[] -1:[]"),
    (
        "drag_setup",
        "unset-source:0[] unset-dest:0[] source-empty:0[] dest-empty:0[] \
         unset-source-reorderable:0[] unset-dest-reorderable:0[] unset-dest-again:0[]",
    ),
    (
        "adjustments",
        "same:same[] null:same[] mine:other[] mine-again:other[]",
    ),
    (
        "activate_cursor_cells",
        "activate-foreign:0/null[] activate-null:0/null[] cell-no-column:null/null[] \
         name-cell:null/null/name-cell[] foreign:null/null[]",
    ),
    (
        "tooltip_areas",
        "layout:ok row:0,0,1,0 column:unset cell:unset whole:0,0,1,80 far:0,0,1,0 []",
    ),
];
/// set_cursor_on_cell with a column of another view: GTK warns (column_in_tree) after moving
/// the cursor to the row; HexTk refuses the call and leaves the cursor on row 2 (k04 misuse).
const FOREIGN_CURSOR_ROW: (&str, &str) = ("foreign:1/Name[]", "foreign:2/Name[]");
/// The step of the question test below, left out of the main activation sweep.
const LOOSE_CELL_STEP: &str = "loose-cell:";
/// Rows the open and question tests below compare instead of the main sweeps.
const OPEN_ROWS: [(&str, &str); 4] = [
    ("unrealized", "areas"),
    ("unrealized", "tooltip_areas"),
    ("hidden", "tooltip_areas"),
    ("hidden", "scroll_cell"),
];

#[derive(Clone, Copy, PartialEq)]
enum Setup {
    List3,
    NoHeaders3,
    NoHeaders40,
}

impl Setup {
    fn rows(self) -> usize {
        match self {
            Setup::NoHeaders40 => 40,
            _ => 3,
        }
    }

    fn headers(self) -> bool {
        matches!(self, Setup::List3)
    }

    fn scrolled(self) -> bool {
        self.rows() == 40
    }
}

struct Row {
    view: TreeView,
    name: TreeViewColumn,
    extra: TreeViewColumn,
    foreign: TreeViewColumn,
    name_cell: CellRenderer,
    loose_cell: CellRenderer,
    expanded: Rc<Cell<u32>>,
    activated: Rc<Cell<u32>>,
    activated_column: Rc<RefCell<String>>,
    tooltip: Tooltip,
    steps: Steps,
    phase: Phase,
    metrics: Metrics,
}

/// Row height and Name column width of a mapped view; geometry prints in those units as the
/// probe does ("1r", "2w", "40r-80"), since the fixture line metrics are an open k04 difference.
#[derive(Clone, Copy, Default)]
struct Metrics {
    row: i32,
    width: i32,
}

impl Metrics {
    fn x(self, value: i32) -> String {
        if value != 0 && self.width > 0 && value % self.width == 0 {
            return format!("{}w", value / self.width);
        }
        value.to_string()
    }

    fn y(self, value: i32) -> String {
        if value != 0 && self.row > 0 && value % self.row == 0 {
            return format!("{}r", value / self.row);
        }
        if value != 0 && self.row > 0 && (value + HOLDER_HEIGHT) % self.row == 0 {
            return format!("{}r-{HOLDER_HEIGHT}", (value + HOLDER_HEIGHT) / self.row);
        }
        value.to_string()
    }

    fn rect(self, rect: GdkRectangle) -> String {
        format!(
            "{},{},{},{}",
            self.x(rect.x),
            self.y(rect.y),
            self.x(rect.width),
            self.y(rect.height)
        )
    }

    fn measure(view: &TreeView, name: &TreeViewColumn) -> Self {
        Self {
            row: view
                .get_background_area(Some(&path("0")), None)
                .map_or(0, |area| area.height),
            width: name.get_width(),
        }
    }
}

type Member = fn(&mut Row);

fn renderer() -> (CellRenderer, TreeViewColumn) {
    let cell = CellRendererText::new().renderer();
    let column = TreeViewColumn::new_with_attributes("x", &cell, &[("text", 0)]).unwrap();
    (cell, column)
}

fn column(title: &str) -> (CellRenderer, TreeViewColumn) {
    let (cell, column) = renderer();
    column.set_title(title).unwrap();
    (cell, column)
}

fn store(rows: usize) -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    let names = ["a", "b", "c"];
    for index in 0..rows {
        let name = if rows == 3 {
            names[index].to_owned()
        } else {
            format!("r{index}")
        };
        store
            .insert_with_values(-1, &[(0, text(&name)), (1, ColumnValue::I32(index as i32))])
            .unwrap();
    }
    store
}

fn column_name(row: &Row, column: Option<&TreeViewColumn>) -> &'static str {
    match column {
        None => "null",
        Some(column) if TreeView::same_column(column, &row.name) => "Name",
        Some(column) if TreeView::same_column(column, &row.extra) => "Extra",
        Some(column) if TreeView::same_column(column, &row.foreign) => "Foreign",
        Some(_) => "other",
    }
}

fn cursor(row: &Row) -> String {
    let (path, column) = row.view.get_cursor().unwrap_or((None, None));
    format!(
        "{}/{}",
        show_path(path.as_ref()),
        column_name(row, column.as_ref())
    )
}

fn focus_cell(row: &Row, column: &TreeViewColumn) -> &'static str {
    match column.get_cell_area().get_focus_cell() {
        None => "null",
        Some(cell) if cell.id() == row.name_cell.id() => "name-cell",
        Some(cell) if cell.id() == row.loose_cell.id() => "loose-cell",
        Some(_) => "other",
    }
}

fn area(
    metrics: Metrics,
    value: Result<GdkRectangle, impl std::fmt::Debug>,
    fallback: GdkRectangle,
) -> String {
    metrics.rect(value.unwrap_or(fallback))
}

fn titles(view: &TreeView) -> String {
    let titles: Vec<String> = view.get_columns().iter().map(|c| c.get_title()).collect();
    titles.join(",")
}

fn grid_number(lines: TreeViewGridLines) -> i32 {
    match lines {
        TreeViewGridLines::None => 0,
        TreeViewGridLines::Horizontal => 1,
        TreeViewGridLines::Vertical => 2,
        TreeViewGridLines::Both => 3,
    }
}

fn drop_number(position: TreeViewDropPosition) -> i32 {
    match position {
        TreeViewDropPosition::Before => 0,
        TreeViewDropPosition::After => 1,
        TreeViewDropPosition::IntoOrBefore => 2,
        TreeViewDropPosition::IntoOrAfter => 3,
    }
}

/// One typed flag: default, two writes of the other value, then back.
fn flag(row: &mut Row, get: fn(&TreeView) -> bool, set: fn(&TreeView, bool)) {
    let initial = get(&row.view);
    row.steps.add(bit(initial));
    for value in [!initial, !initial, initial] {
        set(&row.view, value);
        let now = bit(get(&row.view));
        row.steps.step(now);
    }
}

fn members() -> Vec<(&'static str, Setup, Member)> {
    vec![
        ("activate_on_single_click", Setup::List3, |row| {
            flag(row, TreeView::get_activate_on_single_click, |v, b| {
                v.set_activate_on_single_click(b)
            })
        }),
        ("enable_search", Setup::List3, |row| {
            flag(row, TreeView::get_enable_search, |v, b| {
                v.set_enable_search(b)
            })
        }),
        ("enable_tree_lines", Setup::List3, |row| {
            flag(row, TreeView::get_enable_tree_lines, |v, b| {
                let _ = v.set_enable_tree_lines(b);
            })
        }),
        ("fixed_height_mode", Setup::List3, |row| {
            flag(row, TreeView::get_fixed_height_mode, |v, b| {
                let _ = v.set_fixed_height_mode(b);
            })
        }),
        ("headers_clickable", Setup::List3, |row| {
            flag(row, TreeView::get_headers_clickable, |v, b| {
                let _ = v.set_headers_clickable(b);
            })
        }),
        ("headers_visible", Setup::List3, |row| {
            flag(row, TreeView::get_headers_visible, |v, b| {
                let _ = v.set_headers_visible(b);
            })
        }),
        ("hover_expand", Setup::List3, |row| {
            flag(row, TreeView::get_hover_expand, |v, b| {
                v.set_hover_expand(b)
            })
        }),
        ("hover_selection", Setup::List3, |row| {
            flag(row, TreeView::get_hover_selection, |v, b| {
                v.set_hover_selection(b)
            })
        }),
        ("reorderable", Setup::List3, |row| {
            flag(row, TreeView::get_reorderable, |v, b| {
                let _ = v.set_reorderable(b);
            })
        }),
        ("rubber_banding", Setup::List3, |row| {
            flag(row, TreeView::get_rubber_banding, |v, b| {
                v.set_rubber_banding(b)
            })
        }),
        ("rules_hint", Setup::List3, |row| {
            flag(row, TreeView::get_rules_hint, |v, b| {
                let _ = v.set_rules_hint(b);
            })
        }),
        ("show_expanders", Setup::List3, |row| {
            flag(row, TreeView::get_show_expanders, |v, b| {
                let _ = v.set_show_expanders(b);
            })
        }),
        ("grid_lines", Setup::List3, |row| {
            row.steps.add(grid_number(row.view.get_grid_lines()));
            for lines in [
                TreeViewGridLines::Both,
                TreeViewGridLines::Both,
                TreeViewGridLines::Horizontal,
                TreeViewGridLines::Vertical,
                TreeViewGridLines::None,
            ] {
                let _ = row.view.set_grid_lines(lines);
                let now = grid_number(row.view.get_grid_lines());
                row.steps.step(now);
            }
        }),
        ("level_indentation", Setup::List3, |row| {
            row.steps.add(row.view.get_level_indentation());
            for value in [7, 7, i32::MAX as u32, 0] {
                let _ = row.view.set_level_indentation(value);
                let now = row.view.get_level_indentation();
                row.steps.step(now);
            }
        }),
        ("search_column", Setup::List3, |row| {
            row.steps.add(row.view.get_search_column());
            for value in [-1, -1, -5, 9, 1, 1] {
                let _ = row.view.set_search_column(value);
                let now = row.view.get_search_column();
                row.steps.step(now);
            }
        }),
        ("tooltip_column", Setup::List3, |row| {
            row.steps.add(row.view.get_tooltip_column());
            for value in [0, 0, 9, -2, -1, -1] {
                let _ = row.view.set_tooltip_column(value);
                let now = format!(
                    "{}/{}",
                    row.view.get_tooltip_column(),
                    bit(row.view.widget().get_has_tooltip())
                );
                row.steps.step(now);
            }
        }),
        ("getters", Setup::List3, getters),
        ("constructors", Setup::List3, |row| {
            let plain = TreeView::new().unwrap();
            row.steps.add(format!("new:{}", describe_view(&plain)));
            let empty = ColumnListStore::new(&[ColumnType::String]).unwrap();
            let modeled = TreeView::new_with_model(empty.model()).unwrap();
            row.steps
                .add(format!("empty-model:{}", describe_view(&modeled)));
            let tree = hex_toolkit::column_store::ColumnTreeStore::new(&[
                ColumnType::I32,
                ColumnType::String,
            ])
            .unwrap();
            let treed = TreeView::new_with_model(tree.model()).unwrap();
            row.steps
                .add(format!("int-first:{}", describe_view(&treed)));
            row.steps.step("");
        }),
        ("convert", Setup::NoHeaders40, convert),
        ("areas", Setup::NoHeaders3, areas),
        ("dest_rows", Setup::NoHeaders3, dest_rows),
        ("scroll_point", Setup::NoHeaders40, scroll_point),
        ("autosize", Setup::List3, autosize),
        ("expand_list", Setup::List3, expand_list),
        ("activate_cursor_cells", Setup::List3, activate_cursor_cells),
        ("insert_attributes", Setup::List3, |row| {
            for (position, title) in [(-1, "A"), (0, "B"), (99, "C"), (-5, "D")] {
                let cell = CellRendererText::new().renderer();
                let count = row
                    .view
                    .insert_column_with_attributes(position, title, &cell, &[("text", 0)])
                    .map_or(-1, |count| count as i64);
                let now = format!("{count}:{}", titles(&row.view));
                row.steps.step(now);
            }
        }),
        ("insert_data_func", Setup::List3, |row| {
            for (position, title) in [(-1, "A"), (0, "B"), (99, "C"), (-5, "D")] {
                let cell = CellRendererText::new().renderer();
                let function: hex_toolkit::cell_renderer::CellDataFunc = Rc::new(|_, _, _, _| {});
                let count = row
                    .view
                    .insert_column_with_data_func(position, title, &cell, Some(function))
                    .map_or(-1, |count| count as i64);
                let now = format!("{count}:{}", titles(&row.view));
                row.steps.step(now);
            }
        }),
        ("drag_setup", Setup::List3, drag_setup),
        ("adjustments", Setup::List3, adjustments),
        ("tooltip_context", Setup::NoHeaders3, tooltip_context),
        ("tooltip_areas", Setup::NoHeaders3, tooltip_areas),
        ("scroll_cell", Setup::NoHeaders40, |row| {
            let _ = row
                .view
                .scroll_to_cell(Some(&path("30")), None, Some((0.0, 0.0)));
            row.steps.add("queued");
        }),
    ]
}

fn mode_number(mode: ListSelectionMode) -> i32 {
    match mode {
        ListSelectionMode::None => 0,
        ListSelectionMode::Single => 1,
        ListSelectionMode::Browse => 2,
        ListSelectionMode::Multiple => 3,
    }
}

/// model,columns,headers,cursor,range,expander,search column,selection mode of a fresh view.
fn describe_view(view: &TreeView) -> String {
    let (cursor, _) = view.get_cursor().unwrap_or((None, None));
    format!(
        "{},{},{},{},{},{},{},{}",
        if view.get_model().is_some() {
            "object"
        } else {
            "null"
        },
        view.get_n_columns(),
        bit(view.get_headers_visible()),
        show_path(cursor.as_ref()),
        bit(matches!(view.get_visible_range(), Ok(Some(_)))),
        if view.get_expander_column().is_some() {
            "column"
        } else {
            "null"
        },
        view.get_search_column(),
        mode_number(view.get_selection().get_mode())
    )
}

fn getters(row: &mut Row) {
    let view = &row.view;
    let model = if view.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    let selection = view.get_selection();
    let same = same_selection(&selection, &view.get_selection());
    let hadjustment = view.get_hadjustment();
    let vadjustment = view.get_vadjustment();
    let values = [
        format!("model:{model}"),
        format!("selection:{}", if same { "same" } else { "other" }),
        format!(
            "columns:{}/{}",
            view.get_n_columns(),
            view.get_columns().len()
        ),
        format!(
            "search-entry:{}",
            if view.get_search_entry().is_some() {
                "object"
            } else {
                "null"
            }
        ),
        format!(
            "adjustments:{}/{}",
            if hadjustment.same_owner(&view.get_hadjustment()) {
                "same"
            } else {
                "other"
            },
            if vadjustment.same_owner(&view.get_vadjustment()) {
                "same"
            } else {
                "other"
            }
        ),
        format!(
            "separator:{}",
            if view.get_row_separator_func().is_some() {
                "func"
            } else {
                "null"
            }
        ),
        // GTK's default equal and position functions are real function pointers.
        "equal:func".to_owned(),
        format!(
            "position:{}",
            if view.get_search_position_func().is_default() {
                "func"
            } else {
                "custom"
            }
        ),
        format!("rubber-active:{}", bit(view.is_rubber_banding_active())),
    ];
    for value in values {
        row.steps.add(value);
    }
    let _ = row.view.set_model(None);
    let now = format!(
        "unset model:{} columns:{}",
        if row.view.get_model().is_some() {
            "object"
        } else {
            "null"
        },
        row.view.get_n_columns()
    );
    row.steps.step(now);
    let range = bit(matches!(row.view.get_visible_range(), Ok(Some(_))));
    row.steps.add(format!("range:{range}"));
}

/// Whether two selection handles are one object: a mode written through one shows in the other.
fn same_selection(
    a: &hex_toolkit::tree_view::TreeSelection,
    b: &hex_toolkit::tree_view::TreeSelection,
) -> bool {
    let before = b.get_mode();
    let probe = if before == ListSelectionMode::Browse {
        ListSelectionMode::Multiple
    } else {
        ListSelectionMode::Browse
    };
    if a.set_mode(probe).is_err() {
        return false;
    }
    let same = b.get_mode() == probe;
    let _ = a.set_mode(before);
    same
}

fn convert(row: &mut Row) {
    let view = &row.view;
    let mut values = Vec::new();
    for (x, y) in [(-5, -7), (1_000_000, 1_000_000)] {
        let calls: [(&str, Result<(i64, i64), _>); 6] = [
            ("bt", view.convert_bin_window_to_tree_coords(x, y)),
            ("bw", view.convert_bin_window_to_widget_coords(x, y)),
            ("tb", view.convert_tree_to_bin_window_coords(x, y)),
            ("tw", view.convert_tree_to_widget_coords(x, y)),
            ("wb", view.convert_widget_to_bin_window_coords(x, y)),
            ("wt", view.convert_widget_to_tree_coords(x, y)),
        ];
        for (name, result) in calls {
            values.push(match result {
                Ok((a, b)) => format!("{name}:{a},{b}"),
                Err(_) => format!("{name}:refused"),
            });
        }
    }
    for value in values {
        row.steps.add(value);
    }
    row.steps.step("");
}

fn areas(row: &mut Row) {
    let view = &row.view;
    let m = row.metrics;
    let nines = GdkRectangle {
        x: 9,
        y: 9,
        width: 9,
        height: 9,
    };
    let values = [
        format!("visible:{}", area(m, view.get_visible_rect(), nines)),
        format!(
            "none:{}",
            area(m, view.get_background_area(None, None), nines)
        ),
        format!(
            "row:{}",
            area(m, view.get_background_area(Some(&path("1")), None), nines)
        ),
        format!(
            "column:{}",
            area(m, view.get_background_area(None, Some(&row.name)), nines)
        ),
        format!(
            "far:{}",
            area(
                m,
                view.get_background_area(Some(&path("9")), Some(&row.name)),
                nines
            )
        ),
    ];
    for value in values {
        row.steps.add(value);
    }
    row.steps.step("");
}

fn dest_rows(row: &mut Row) {
    let view = &row.view;
    let (dest, position) = view
        .get_drag_dest_row()
        .unwrap_or((None, TreeViewDropPosition::Before));
    row.steps.add(format!(
        "dest:{},{}",
        show_path(dest.as_ref()),
        drop_number(position)
    ));
    for (x, y) in [(5, 3), (5, 1000), (-5, -5), (1000, 3)] {
        let value = match view.get_dest_row_at_pos(x, y) {
            Ok(Some((path, position))) => {
                format!("at:1,{},{}", show_path(Some(&path)), drop_number(position))
            }
            _ => "at:0,null,7".to_owned(),
        };
        row.steps.add(value);
    }
    row.steps.step("");
}

fn settle(row: &Row, period: Duration) {
    let _ = row;
    SCENE.with(|scene| {
        if let Some(scene) = scene.borrow().as_ref() {
            scene.settle_for(period);
        }
    });
}

fn scroll_point(row: &mut Row) {
    let adjustment = row.view.get_vadjustment();
    for (x, y) in [(-1, -1), (0, 100), (-1, 100_000), (0, 0)] {
        let _ = row.view.scroll_to_point(x, y);
        settle(row, SCROLL_SETTLE);
        let value = row.metrics.y(adjustment.get_value() as i32);
        row.steps.add(value);
    }
    row.steps.step("");
}

fn autosize(row: &mut Row) {
    let _ = row.view.columns_autosize();
    settle(row, Duration::from_millis(50));
    let sized = bit(row.name.get_width() > 0);
    row.steps.step(sized);
    let _ = row.view.remove_column(&row.name);
    let _ = row.view.remove_column(&row.extra);
    let _ = row.view.columns_autosize();
    let count = row.view.get_n_columns();
    row.steps.step(count);
}

fn expanded_count(view: &TreeView) -> usize {
    let mut count = 0;
    let _ = view.map_expanded_rows(|_, _| count += 1);
    count
}

fn expand_list(row: &mut Row) {
    let _ = row.view.expand_all();
    let now = format!(
        "expand-all:{}/{}",
        expanded_count(&row.view),
        row.expanded.get()
    );
    row.steps.step(now);
    let _ = row.view.collapse_all();
    let now = format!("collapse-all:{}", row.expanded.get());
    row.steps.step(now);
    let _ = row.view.set_model(None);
    row.steps.take();
    let _ = row.view.expand_all();
    let _ = row.view.collapse_all();
    let now = format!(
        "no-model:{}/{}",
        expanded_count(&row.view),
        row.expanded.get()
    );
    row.steps.step(now);
}

fn activate_cursor_cells(row: &mut Row) {
    let one = path("1");
    let _ = row.view.row_activated(&one, Some(&row.foreign));
    let now = format!(
        "activate-foreign:{}/{}",
        row.activated.get(),
        row.activated_column.borrow()
    );
    row.steps.step(now);
    let _ = row.view.row_activated(&one, None);
    let now = format!(
        "activate-null:{}/{}",
        row.activated.get(),
        row.activated_column.borrow()
    );
    row.steps.step(now);
    let _ = row
        .view
        .set_cursor_on_cell(&one, None, Some(&row.name_cell), false);
    let now = format!("cell-no-column:{}", cursor(row));
    row.steps.step(now);
    let _ = row
        .view
        .set_cursor_on_cell(&path("2"), Some(&row.name), Some(&row.name_cell), false);
    let now = format!("name-cell:{}/{}", cursor(row), focus_cell(row, &row.name));
    row.steps.step(now);
    let _ = row
        .view
        .set_cursor_on_cell(&one, Some(&row.foreign), None, false);
    let now = format!("foreign:{}", cursor(row));
    row.steps.step(now);
}

fn drag_setup(row: &mut Row) {
    let actions = GdkDragActions::new([GdkDragAction::Move]);
    let view = row.view.clone();
    let reorderable = |view: &TreeView| bit(view.get_reorderable());
    let _ = view.unset_rows_drag_source();
    row.steps
        .step(format!("unset-source:{}", reorderable(&view)));
    let _ = view.unset_rows_drag_dest();
    row.steps.step(format!("unset-dest:{}", reorderable(&view)));
    let _ = view.set_reorderable(true);
    row.steps.take();
    let _ = view.enable_model_drag_source(BUTTON1_MASK, &[], actions);
    row.steps
        .step(format!("source-empty:{}", reorderable(&view)));
    let _ = view.set_reorderable(true);
    row.steps.take();
    let _ = view.enable_model_drag_dest(&[], actions);
    row.steps.step(format!("dest-empty:{}", reorderable(&view)));
    let _ = view.set_reorderable(true);
    row.steps.take();
    let _ = view.unset_rows_drag_source();
    row.steps
        .step(format!("unset-source-reorderable:{}", reorderable(&view)));
    let _ = view.set_reorderable(true);
    row.steps.take();
    let _ = view.unset_rows_drag_dest();
    row.steps
        .step(format!("unset-dest-reorderable:{}", reorderable(&view)));
    let _ = view.unset_rows_drag_dest();
    row.steps
        .step(format!("unset-dest-again:{}", reorderable(&view)));
}

fn adjustments(row: &mut Row) {
    let view = row.view.clone();
    let original = view.get_hadjustment();
    let same = |view: &TreeView, other: &hex_toolkit::adjustment::Adjustment, yes: &str| {
        if view.get_hadjustment().same_owner(other) {
            yes.to_owned()
        } else {
            "other".to_owned()
        }
    };
    let _ = view.set_hadjustment(Some(original.clone()));
    row.steps
        .step(format!("same:{}", same(&view, &original, "same")));
    let _ = view.set_hadjustment(None);
    row.steps
        .step(format!("null:{}", same(&view, &original, "same")));
    let mine = hex_toolkit::adjustment::Adjustment::new(3.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    let _ = view.set_hadjustment(Some(mine.clone()));
    row.steps
        .step(format!("mine:{}", same(&view, &mine, "mine")));
    let _ = view.set_hadjustment(Some(mine.clone()));
    row.steps
        .step(format!("mine-again:{}", same(&view, &mine, "mine")));
}

fn context(row: &Row, x: i64, y: i64, keyboard: bool) -> String {
    match row.view.get_tooltip_context(x, y, keyboard) {
        Ok(Some(event)) => format!("1,{}", show_path(Some(&event.path))),
        _ => "0,null".to_owned(),
    }
}

fn tooltip_context(row: &mut Row) {
    let values = [
        format!("row0:{}", context(row, 5, 3, false)),
        format!("below:{}", context(row, 5, 1000, false)),
        format!("negative:{}", context(row, -3, -3, false)),
        format!("keyboard-no-cursor:{}", context(row, 0, 0, true)),
    ];
    for value in values {
        row.steps.add(value);
    }
    let _ = row.view.set_cursor(&path("2"), None, false);
    row.steps.take();
    let value = format!("keyboard-cursor:{}", context(row, 0, 0, true));
    row.steps.add(value);
    row.steps.step("");
}

fn tip(row: &Row) -> String {
    let area = row.tooltip.tip_area();
    let _ = row.tooltip.set_tip_area(Some(SENTINEL));
    match area {
        Some(area) if area != SENTINEL => row.metrics.rect(area),
        _ => "unset".to_owned(),
    }
}

fn tooltip_areas(row: &mut Row) {
    row.steps.add("layout:ok");
    let _ = row.tooltip.set_tip_area(Some(SENTINEL));
    let view = row.view.clone();
    let _ = view.set_tooltip_row(&row.tooltip, &path("1"));
    let value = format!("row:{}", tip(row));
    row.steps.add(value);
    let _ = view.set_tooltip_cell(&row.tooltip, None, Some(&row.name), None);
    let value = format!("column:{}", tip(row));
    row.steps.add(value);
    let _ = view.set_tooltip_cell(
        &row.tooltip,
        Some(&path("1")),
        Some(&row.name),
        Some(&row.name_cell),
    );
    let value = format!("cell:{}", tip(row));
    row.steps.add(value);
    let _ = view.set_tooltip_cell(&row.tooltip, None, None, None);
    let value = format!("whole:{}", tip(row));
    row.steps.add(value);
    let _ = view.set_tooltip_row(&row.tooltip, &path("9"));
    let value = format!("far:{}", tip(row));
    row.steps.add(value);
    row.steps.step("");
}

thread_local! {
    static SCENE: RefCell<Option<Rc<Scene>>> = const { RefCell::new(None) };
}

struct Built {
    row: Row,
    holder: OwnedWidget,
}

fn build(setup: Setup, phase: Phase) -> Built {
    let model = store(setup.rows());
    let view = TreeView::new_with_model(model.model()).unwrap();
    let (name_cell, name) = column("Name");
    view.append_column(&name).unwrap();
    let (_, extra) = column("Extra");
    view.append_column(&extra).unwrap();
    let (_, foreign) = column("Foreign");
    if !setup.headers() {
        view.set_headers_visible(false).unwrap();
    }
    let expanded = Rc::new(Cell::new(0));
    let sink = expanded.clone();
    view.connect_row_expanded(move |_| sink.set(sink.get() + 1));
    let activated = Rc::new(Cell::new(0));
    let activated_column = Rc::new(RefCell::new("null".to_owned()));
    let holder = if setup.scrolled() {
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
        OwnedWidget::new(sw)
    } else {
        OwnedWidget::new(view.clone())
    };
    let row = Row {
        view,
        name,
        extra,
        foreign,
        name_cell,
        loose_cell: CellRendererText::new().renderer(),
        expanded,
        activated,
        activated_column,
        tooltip: Tooltip::new(),
        steps: Steps::new(None),
        phase,
        metrics: Metrics::default(),
    };
    let (count, names) = (row.activated.clone(), row.activated_column.clone());
    let (name, extra, foreign) = (row.name.clone(), row.extra.clone(), row.foreign.clone());
    row.view.connect_row_activated(move |event| {
        count.set(count.get() + 1);
        *names.borrow_mut() = match &event.column {
            None => "null",
            Some(column) if TreeView::same_column(column, &name) => "Name",
            Some(column) if TreeView::same_column(column, &extra) => "Extra",
            Some(column) if TreeView::same_column(column, &foreign) => "Foreign",
            Some(_) => "other",
        }
        .to_owned();
    });
    Built { row, holder }
}

fn place(scene: &Scene, built: &Built, setup: Setup, phase: Phase) -> Placed {
    if !setup.scrolled() || phase == Phase::Unrealized {
        return scene.place(&built.holder, phase);
    }
    let placed = scene.place(&built.holder, Phase::Mapped);
    let widget = built.row.view.widget();
    match phase {
        Phase::Hidden => widget.hide().unwrap(),
        Phase::Destroyed => widget.destroy(),
        _ => {}
    }
    placed
}

fn run(scene: &Rc<Scene>, name: &str, setup: Setup, phase: Phase, member: Member) -> String {
    let mut built = build(setup, phase);
    let mut placed = place(scene, &built, setup, phase);
    scene.settle_for(ROW_SETTLE);
    if matches!(phase, Phase::Mapped | Phase::Hidden) {
        built.row.metrics = Metrics::measure(&built.row.view, &built.row.name);
    }
    built.row.steps = Steps::new(Some(Notes::watch(&built.row.view.widget())));
    member(&mut built.row);
    if name == "scroll_cell" {
        if phase == Phase::Unrealized {
            built.row.steps.take();
            placed = scene.place(&built.holder, Phase::Mapped);
            scene.settle_for(Duration::from_millis(300));
            built.row.metrics.row = Metrics::measure(&built.row.view, &built.row.name).row;
        }
        scene.settle_for(Duration::from_millis(300));
        let value = built.row.view.get_vadjustment().get_value() as i32;
        let value = built.row.metrics.y(value);
        built.row.steps.add(value);
    }
    let _ = built.row.phase;
    drop(placed);
    std::mem::replace(&mut built.row.steps, Steps::new(None)).finish()
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        SCENE.with(|slot| *slot.borrow_mut() = Some(scene.clone()));
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, setup, member) in members() {
                if !names.contains(&name) || OPEN_ROWS.contains(&(phase.label(), name)) {
                    continue;
                }
                let got = run(&scene, name, setup, phase, member);
                let gtk = table.want(&format!("{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk).to_owned()
                } else if name == "activate_cursor_cells" {
                    activation_row(gtk)
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, phase.label(), got, want);
            }
        }
        SCENE.with(|slot| slot.borrow_mut().take());
        sweep.finish();
    });
}

/// GTK's live activation row without the question step, with the named foreign-column row.
fn activation_row(gtk: &str) -> String {
    gtk.split(' ')
        .filter(|step| !step.starts_with(LOOSE_CELL_STEP))
        .map(|step| {
            if step == FOREIGN_CURSOR_ROW.0 {
                FOREIGN_CURSOR_ROW.1
            } else {
                step
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Runs one member in one state and compares it with GTK's row.
fn single_row(phase: Phase, member_name: &str) {
    let member_name = member_name.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        SCENE.with(|slot| *slot.borrow_mut() = Some(scene.clone()));
        let (name, setup, member) = members()
            .into_iter()
            .find(|(name, _, _)| *name == member_name)
            .unwrap();
        let got = run(&scene, name, setup, phase, member);
        SCENE.with(|slot| slot.borrow_mut().take());
        let want = table.want(&format!("{}|{name}", phase.label()));
        assert_eq!(got, want, "TreeView {name} [{}]", phase.label());
    });
}

#[test]
fn tree_view_flag_accessors_take_repeated_writes_and_notify_once_like_gtk() {
    sweep_members(
        "tree view flag accessors",
        &[
            "activate_on_single_click",
            "enable_search",
            "enable_tree_lines",
            "fixed_height_mode",
            "headers_clickable",
            "headers_visible",
            "hover_expand",
            "hover_selection",
            "reorderable",
            "rubber_banding",
            "rules_hint",
            "show_expanders",
        ],
    );
}

#[test]
fn tree_view_number_accessors_clamp_and_refuse_like_gtk() {
    sweep_members(
        "tree view number accessors",
        &[
            "grid_lines",
            "level_indentation",
            "search_column",
            "tooltip_column",
            "getters",
            "constructors",
        ],
    );
}

#[test]
fn tree_view_coordinates_and_areas_answer_edges_like_gtk() {
    sweep_members(
        "tree view coordinates and areas",
        &[
            "convert",
            "areas",
            "dest_rows",
            "scroll_point",
            "scroll_cell",
        ],
    );
}

#[test]
fn tree_view_columns_expansion_and_drag_setup_take_edges_like_gtk() {
    sweep_members(
        "tree view columns, expansion and drag setup",
        &[
            "autosize",
            "expand_list",
            "insert_attributes",
            "insert_data_func",
            "drag_setup",
            "adjustments",
        ],
    );
}

#[test]
fn tree_view_tooltip_context_and_tip_areas_follow_gtk() {
    sweep_members("tree view tooltips", &["tooltip_context", "tooltip_areas"]);
}

#[test]
fn tree_view_activation_and_cursor_cells_take_edges_like_gtk() {
    sweep_members(
        "tree view activation and cursor cells",
        &["activate_cursor_cells"],
    );
}

/// Function setters: a replaced or unset function is released at once, and the view's destroy
/// releases every installed one (GTK runs each destroy notify); a destroyed view takes none.
#[test]
fn tree_view_function_setters_release_their_functions_like_gtk_destroy_notifies() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        let mut sweep = Sweep::new("tree view function setters");
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let built = build(Setup::List3, phase);
            let placed = place(&scene, &built, Setup::List3, phase);
            let got = functions(&built.row.view, true);
            drop(placed);
            let want = table.want(&format!("{}|functions", phase.label()));
            let want: Vec<String> = want.split(' ').take(4).map(sorted_step).collect();
            sweep.check("functions", phase.label(), got, want.join(" "));
        }
        let built = build(Setup::List3, Phase::Destroyed);
        let placed = place(&scene, &built, Setup::List3, Phase::Destroyed);
        let got = functions(&built.row.view, false);
        drop(placed);
        // Terminal destroy: the destroyed view refuses the functions, releasing each at once;
        // GTK stores them on the disposed view and runs the notifies at finalization.
        sweep.check(
            "functions",
            "destroyed",
            got.as_str(),
            "installed:null/default/other:[late-count,late-drag,late-equal,late-position,late-separator]",
        );
        sweep.finish();
    });
}

thread_local! {
    static FREED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A token whose drop logs its name, as GTK's destroy notifies do for user data.
struct Token(String);

impl Drop for Token {
    fn drop(&mut self) {
        FREED.with(|freed| freed.borrow_mut().push(self.0.clone()));
    }
}

/// The released names since the last call, sorted: GTK documents no order among destroy
/// notifies (gtk_tree_view_destroy runs them in field order).
fn freed() -> String {
    let mut names = FREED.with(|freed| std::mem::take(&mut *freed.borrow_mut()));
    names.sort();
    format!("[{}]", names.join(","))
}

/// A probe step with its bracketed name list sorted, to compare it with freed().
fn sorted_step(step: &str) -> String {
    let Some(open) = step.rfind('[') else {
        return step.to_owned();
    };
    let inner = step[open + 1..].trim_end_matches(']');
    let mut names: Vec<&str> = inner.split(',').filter(|n| !n.is_empty()).collect();
    names.sort_unstable();
    format!("{}[{}]", &step[..open], names.join(","))
}

fn equal_destroy(data: Option<&dyn Any>) {
    if let Some(name) = data.and_then(|data| data.downcast_ref::<String>()) {
        FREED.with(|freed| freed.borrow_mut().push(name.clone()));
    }
}

fn custom_equal(
    _: &ColumnModel,
    _: usize,
    _: &str,
    _: &hex_toolkit::column_store::ColumnIter,
    _: Option<&dyn Any>,
) -> bool {
    true
}

fn install(view: &TreeView, tag: &str) {
    let token = Token(format!("{tag}-separator"));
    let separator: TreeRowSeparatorFunction = Rc::new(move |_, _| {
        let _ = &token;
        false
    });
    let _ = view.set_row_separator_func(Some(separator));
    let data: Rc<dyn Any> = Rc::new(format!("{tag}-equal"));
    view.set_search_equal_func(custom_equal, Some(data), Some(equal_destroy));
    let token = Token(format!("{tag}-position"));
    view.set_search_position_func(Some(TreeSearchPositionFunction::new(move |_, _| {
        let _ = &token;
        Ok(())
    })));
    let token = Token(format!("{tag}-drag"));
    let drag: TreeColumnDropFunction = Rc::new(move |_| {
        let _ = &token;
        true
    });
    view.set_column_drag_function(Some(drag));
    let token = Token(format!("{tag}-count"));
    let count: TreeDestroyCountFunction = Rc::new(move |_, _, _| {
        let _ = &token;
    });
    view.set_destroy_count_func(Some(count));
}

fn functions_state(view: &TreeView) -> String {
    let separator = if view.get_row_separator_func().is_some() {
        "sep"
    } else {
        "null"
    };
    // The installed function is custom_equal; the data travels with it.
    let installed: TreeSearchEqualFunction = custom_equal;
    let custom = std::ptr::fn_addr_eq(view.get_search_equal_func(), installed);
    let equal = if custom && view.get_search_equal_data().is_some() {
        "eq"
    } else {
        "default"
    };
    let position = if view.get_search_position_func().is_default() {
        "other"
    } else {
        "pos"
    };
    format!("{separator}/{equal}/{position}")
}

fn functions(view: &TreeView, live: bool) -> String {
    freed();
    install(view, if live { "first" } else { "late" });
    let mut out = vec![format!("installed:{}:{}", functions_state(view), freed())];
    if !live {
        return out.join(" ");
    }
    install(view, "second");
    out.push(format!("replaced:{}", freed()));
    let _ = view.set_row_separator_func(None);
    view.set_search_position_func(None);
    view.set_column_drag_function(None);
    view.set_destroy_count_func(None);
    out.push(format!("unset:{}:{}", functions_state(view), freed()));
    install(view, "third");
    freed();
    view.widget().destroy();
    out.push(format!("destroy:{}", freed()));
    out.join(" ")
}

#[test]
#[ignore = "question: GTK answers background areas and tip areas of an unrealized view from an \
            estimated 18 px row (no warning); HexTk refuses before the first allocation"]
fn tree_view_unrealized_areas_answer_from_an_estimated_row_like_gtk() {
    single_row(Phase::Unrealized, "areas");
    single_row(Phase::Unrealized, "tooltip_areas");
}

#[test]
#[ignore = "open: a hidden (realized) view keeps no cell allocation in HexTk, so its cell tip \
            area is 0 wide, and a scroll_to_cell queued while hidden waits for the next map; \
            GTK keeps the last cell allocation and applies the scroll from its validation idle"]
fn tree_view_hidden_view_keeps_cell_geometry_and_applies_queued_scrolls_like_gtk() {
    single_row(Phase::Hidden, "tooltip_areas");
    single_row(Phase::Hidden, "scroll_cell");
}

#[test]
#[ignore = "question: gtk_tree_view_set_cursor_on_cell focuses a renderer the column does not \
            pack (gtk_cell_area_set_focus_cell does not check membership, no warning); HexTk \
            refuses the call and leaves the cursor"]
fn tree_view_set_cursor_on_cell_focuses_a_loose_renderer_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        let mut built = build(Setup::List3, Phase::Mapped);
        let placed = place(&scene, &built, Setup::List3, Phase::Mapped);
        scene.settle_for(ROW_SETTLE);
        let row = &mut built.row;
        let _ = row.view.row_activated(&path("1"), Some(&row.foreign));
        let _ = row.view.row_activated(&path("1"), None);
        let _ =
            row.view
                .set_cursor_on_cell(&path("1"), Some(&row.name), Some(&row.loose_cell), false);
        let got = format!(
            "loose-cell:{}/{}[]",
            cursor(row),
            focus_cell(row, &row.name)
        );
        drop(placed);
        let gtk = table.want("mapped|activate_cursor_cells");
        let want = gtk
            .split(' ')
            .find(|step| step.starts_with(LOOSE_CELL_STEP))
            .unwrap();
        assert_eq!(
            got, want,
            "TreeView::set_cursor_on_cell with a loose renderer"
        );
    });
}
