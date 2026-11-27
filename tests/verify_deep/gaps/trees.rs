//! Module: hex_toolkit.tests.verify_deep.gaps.trees
//! Purpose: Verify that many-row scenes map quickly under Xvfb and that TreeView lays rows out
//! as GTK 3.24 does: expander indentation, separators, per-row heights, the bin-window editor,
//! offset headers, IconView mapping and lazy filter levels.
//! Created: 2026-11-18
//! Architecture: Timing scenes open the xvfb-run display through gtk_init (the fixture) and
//! iterate the runtime context until the toplevel is mapped, active and laid out, bounded by
//! named limits far below the pre-fix times. Layout scenes run offscreen (OffscreenHost follows
//! the request) with fixed-size renderers so every expected pixel derives from GTK's defaults;
//! editor and header scenes use the d01 Scene with the view offset inside its toplevel.

use crate::deep_d01_harness::Scene;
use crate::deep_d06_harness::{
    FLAG_COLUMN, NAME_COLUMN, NUMBER_COLUMN, iter_at, kind_name, name_view, named_list, path,
    path_text, schema, text,
};
use crate::fixture::{
    NameLog, OffscreenHost, bind_text_services, on_scenario_stack, open_runtime_display,
    presented_active, same_widget,
};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText};
use hex_toolkit::column_store::{
    ColumnIter, ColumnModel, ColumnModelFilter, ColumnSignalKind, ColumnTreeStore, ColumnValue,
};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::icon_view::IconView;
use hex_toolkit::list_box::ListBox;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{TreeColumnSizing, TreeViewColumn};
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window::Window;
use std::time::{Duration, Instant};

/// Rows of the ListBox timing scene; before the style memo they took about 68 ms each
/// (200 rows: about 14 s), now about 23 ms.
const LIST_ROWS: usize = 200;
const LIST_MAP_LIMIT: Duration = Duration::from_secs(10);
/// Rows of the TreeView timing scene; with one widget row per model row they took 126 s.
const TREE_ROWS: usize = 1000;
const TREE_MAP_LIMIT: Duration = Duration::from_secs(10);
/// Header columns of the header timing scene; each header button took about 1 s to map.
const HEADER_COLUMNS: usize = 5;
const HEADER_MAP_LIMIT: Duration = Duration::from_secs(3);
/// Items of the IconView timing scene (it never mapped under Xvfb before).
const ICON_ITEMS: usize = 100;
const ICON_MAP_LIMIT: Duration = Duration::from_secs(10);
/// TreeView internals that do not depend on the row count: the header and row boxes and one
/// header button per column with its label, far fewer than one widget per row.
const TREE_INTERNAL_LIMIT: usize = 12;
const SCROLLED_SIZE: (i32, i32) = (300, 200);
const PROGRAM_NAME: &str = "verify_deep";
/// GTK 3.24 TreeView style defaults: expander-size 14, horizontal-separator 4,
/// vertical-separator 2; gtk_tree_view_get_expander_size adds half the horizontal separator.
const EXPANDER_SIZE: i32 = 14;
const HORIZONTAL_SEPARATOR: i32 = 4;
const VERTICAL_SEPARATOR: i32 = 2;
const EXPANDER_EXTENT: i32 = EXPANDER_SIZE + HORIZONTAL_SEPARATOR / 2;
/// Fixed renderer sizes and the level indentation the layout scenes use.
const CELL_WIDTH: i32 = 40;
const WIDE_CELL_WIDTH: i32 = 50;
const CELL_HEIGHT: i32 = 12;
const LEVEL_INDENTATION: u32 = 10;
/// Fixed heights of the variable-height rows; each row is the height plus the vertical
/// separator, at least the expander extent (validate_row).
const ROW_CELL_HEIGHTS: [i32; 3] = [10, 30, 50];
/// Offsets that move a view away from its toplevel window origin.
const VIEW_MARGIN: i16 = 20;
const PAD_HEIGHT: i32 = 30;
const EDIT_COLUMN_WIDTH: i32 = 200;
pub(crate) const EDITED_ROW: &str = "2";

pub(crate) fn owned<T: WidgetObject + Clone + 'static>(widget: &T) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

pub(crate) fn names(count: usize) -> Vec<String> {
    (0..count).map(|row| format!("row {row}")).collect()
}

/// A settled timing scene; dropping it destroys the toplevel.
pub(crate) struct TimedScene {
    _runtime: ApplicationRuntime,
    _init: GtkInitialization,
    pub(crate) window: Window,
    pub(crate) elapsed: Duration,
}

impl Drop for TimedScene {
    fn drop(&mut self) {
        self.window.widget().destroy();
    }
}

/// Shows the content in a fresh toplevel and iterates until it is mapped, active and laid out
/// at its natural size; panics past the limit.
pub(crate) fn timed_toplevel(content: &OwnedWidget, limit: Duration) -> TimedScene {
    let (runtime, init) = open_runtime_display(PROGRAM_NAME);
    let window = Window::with_environment(&runtime.window_environment()).unwrap();
    let toplevel = window.widget();
    bind_text_services(&toplevel);
    window.set_child(Some(content)).unwrap();
    let started = Instant::now();
    toplevel.show_all().unwrap();
    let context = runtime.context();
    let presented = std::cell::Cell::new(false);
    let settled = || {
        let (_, natural) = toplevel.get_preferred_size().unwrap();
        let allocation = toplevel.allocation();
        toplevel.get_mapped()
            && presented_active(&context, &window, &presented)
            && content.widget_state().get_mapped()
            && (allocation.width, allocation.height) == (natural.width, natural.height)
    };
    while !settled() && started.elapsed() < limit {
        let _ = context.iteration();
    }
    let elapsed = started.elapsed();
    assert!(settled(), "the scene did not settle within {limit:?}");
    eprintln!("timing scene settled in {elapsed:?}");
    TimedScene {
        _runtime: runtime,
        _init: init,
        window,
        elapsed,
    }
}

pub(crate) fn scrolled(child: &OwnedWidget) -> ScrolledWindow {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.add(child.clone()).unwrap();
    scrolled
        .widget()
        .set_size_request(SCROLLED_SIZE.0, SCROLLED_SIZE.1)
        .unwrap();
    scrolled
}

#[test]
fn two_hundred_list_box_rows_map_within_the_bound() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        for name in names(LIST_ROWS) {
            list.insert(owned(&Label::new(&name)), -1).unwrap();
        }
        let scene = timed_toplevel(&owned(&list), LIST_MAP_LIMIT);
        assert!(
            scene.elapsed < LIST_MAP_LIMIT,
            "{LIST_ROWS} rows took {:?}",
            scene.elapsed
        );
        let last = list.row_at_index(LIST_ROWS as i32 - 1).expect("last row");
        assert!(last.widget().get_mapped(), "every row maps with the list");
    });
}

#[test]
fn a_thousand_row_tree_view_maps_without_a_widget_per_row() {
    on_scenario_stack(|| {
        let names = names(TREE_ROWS);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let store = named_list(&names);
        let (view, _) = name_view(&store);
        let scrolled = scrolled(&owned(&view));
        let scene = timed_toplevel(&owned(&scrolled), TREE_MAP_LIMIT);
        assert!(
            scene.elapsed < TREE_MAP_LIMIT,
            "{TREE_ROWS} rows took {:?}",
            scene.elapsed
        );
        assert!(view.widget().get_mapped());
        let layout = view.allocation().expect("the view is laid out");
        assert_eq!(
            layout.content_height,
            layout.row_height * TREE_ROWS as u32,
            "every row is laid out"
        );
        let internals = view.forall_children().unwrap().len();
        assert!(
            internals <= TREE_INTERNAL_LIMIT,
            "GTK draws rows; the view holds {internals} internal widgets"
        );
    });
}

#[test]
fn five_header_buttons_map_within_the_bound() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "b", "c"]);
        let view = TreeView::new_with_model(&store).unwrap();
        let mut columns = Vec::new();
        for index in 0..HEADER_COLUMNS {
            let cell = CellRendererText::new().renderer();
            let title = format!("Column {index}");
            let column =
                TreeViewColumn::new_with_attributes(&title, &cell, &[("text", NAME_COLUMN)])
                    .unwrap();
            view.append_column(&column).unwrap();
            columns.push(column);
        }
        let scene = timed_toplevel(&owned(&view), HEADER_MAP_LIMIT);
        assert!(
            scene.elapsed < HEADER_MAP_LIMIT,
            "{HEADER_COLUMNS} headers took {:?}",
            scene.elapsed
        );
        for column in &columns {
            let button = column.get_button();
            assert!(button.widget().get_mapped(), "every header button maps");
        }
    });
}

#[test]
fn an_icon_view_maps_under_xvfb_within_the_bound() {
    on_scenario_stack(|| {
        let names = names(ICON_ITEMS);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let store = named_list(&names);
        let view = IconView::new_with_model(&store).unwrap();
        view.set_text_column(NAME_COLUMN as i32).unwrap();
        let scrolled = scrolled(&owned(&view));
        let scene = timed_toplevel(&owned(&scrolled), ICON_MAP_LIMIT);
        assert!(
            scene.elapsed < ICON_MAP_LIMIT,
            "{ICON_ITEMS} items took {:?}",
            scene.elapsed
        );
        let flow = view.widget();
        assert!(flow.get_realized() && flow.get_mapped());
        let own = flow.get_window().expect("the view has its own window");
        let parent = scrolled.widget().get_window().expect("realized parent");
        assert!(
            own.native_window().id() != parent.native_window().id(),
            "GtkIconView realizes its own GdkWindow"
        );
    });
}

/// A text renderer of a fixed size showing the name column.
fn fixed_cell(width: i32) -> (CellRenderer, TreeViewColumn) {
    let cell = CellRendererText::new().renderer();
    cell.set_fixed_size(width, CELL_HEIGHT).unwrap();
    let column = TreeViewColumn::new_with_attributes("", &cell, &[("text", NAME_COLUMN)]).unwrap();
    (cell, column)
}

/// A headerless view with the given columns, mapped offscreen at its natural size.
fn mapped_view(model: &ColumnModel, columns: &[TreeViewColumn]) -> (OffscreenHost, TreeView) {
    let view = TreeView::new_with_model(model).unwrap();
    view.set_headers_visible(false).unwrap();
    for column in columns {
        view.append_column(column).unwrap();
    }
    let host = OffscreenHost::new();
    host.map(&owned(&view));
    (host, view)
}

pub(crate) fn tree_row(name: &str) -> [(usize, ColumnValue); 3] {
    [
        (NAME_COLUMN, text(name)),
        (NUMBER_COLUMN, ColumnValue::I32(0)),
        (FLAG_COLUMN, ColumnValue::Bool(true)),
    ]
}

/// Three levels: a, a0 below it and a00 below that.
pub(crate) fn deep_tree() -> ColumnTreeStore {
    let store = ColumnTreeStore::new(&schema()).unwrap();
    let mut parent: Option<ColumnIter> = None;
    for name in ["a", "a0", "a00"] {
        parent = Some(
            store
                .insert_with_values(parent.as_ref(), -1, &tree_row(name))
                .unwrap(),
        );
    }
    store
}

/// Lays the view out again at its current natural size and returns the column width.
fn relaid_width(view: &TreeView, column: &TreeViewColumn) -> i32 {
    let widget = view.widget();
    let (_, natural) = widget.get_preferred_size().unwrap();
    widget
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: natural.width,
            height: natural.height,
        })
        .unwrap();
    column.get_width()
}

#[test]
fn the_expander_column_requests_depth_indentation_and_expanders() {
    on_scenario_stack(|| {
        let list = named_list(&["a"]);
        let (_, list_column) = fixed_cell(CELL_WIDTH);
        let (_list_host, _list_view) = mapped_view(&list, &[list_column.clone()]);
        assert_eq!(
            list_column.get_width(),
            CELL_WIDTH + HORIZONTAL_SEPARATOR,
            "a list model has no expander column: only the horizontal separator"
        );
        let tree = deep_tree();
        let (_, column) = fixed_cell(CELL_WIDTH);
        let (_host, view) = mapped_view(&tree, &[column.clone()]);
        view.set_level_indentation(LEVEL_INDENTATION).unwrap();
        assert_eq!(
            relaid_width(&view, &column),
            CELL_WIDTH + HORIZONTAL_SEPARATOR + EXPANDER_EXTENT,
            "collapsed: one expander at depth 1"
        );
        view.expand_all().unwrap();
        let indentation = 2 * LEVEL_INDENTATION as i32;
        assert_eq!(
            relaid_width(&view, &column),
            CELL_WIDTH + HORIZONTAL_SEPARATOR + indentation + 3 * EXPANDER_EXTENT,
            "depth 3: two level indentations and three expanders"
        );
        let deepest = view
            .get_cell_area(Some(&path("0:0:0")), Some(&column))
            .unwrap();
        assert_eq!(
            (deepest.x, deepest.width),
            (
                HORIZONTAL_SEPARATOR / 2 + indentation + 3 * EXPANDER_EXTENT,
                CELL_WIDTH
            ),
            "the deepest cell keeps its full width (no clipping)"
        );
        let deepest_iter = iter_at(&tree, "0:0:0");
        let layout = view.allocation().unwrap();
        let painted = layout
            .cells
            .iter()
            .find(|cell| cell.iter == deepest_iter)
            .expect("the deepest row is laid out");
        assert_eq!(
            (painted.cell.x(), painted.cell.width() as i32),
            (i64::from(deepest.x), deepest.width),
            "drawing uses the same cell area"
        );
        view.set_show_expanders(false).unwrap();
        assert_eq!(
            relaid_width(&view, &column),
            CELL_WIDTH + HORIZONTAL_SEPARATOR + indentation,
            "without expanders only the level indentation remains"
        );
    });
}

#[test]
fn every_column_requests_and_insets_the_horizontal_separator() {
    on_scenario_stack(|| {
        let list = named_list(&["a", "b"]);
        let (_, first) = fixed_cell(CELL_WIDTH);
        let (_, second) = fixed_cell(WIDE_CELL_WIDTH);
        let (_host, view) = mapped_view(&list, &[first.clone(), second.clone()]);
        assert_eq!(first.get_width(), CELL_WIDTH + HORIZONTAL_SEPARATOR);
        assert_eq!(second.get_width(), WIDE_CELL_WIDTH + HORIZONTAL_SEPARATOR);
        let row = path("1");
        let area = view.get_cell_area(Some(&row), Some(&second)).unwrap();
        let background = view.get_background_area(Some(&row), Some(&second)).unwrap();
        assert_eq!(
            (area.x, area.width),
            (
                background.x + HORIZONTAL_SEPARATOR / 2,
                background.width - HORIZONTAL_SEPARATOR
            )
        );
        assert_eq!(
            (area.y, area.height),
            (
                background.y + VERTICAL_SEPARATOR / 2,
                background.height - VERTICAL_SEPARATOR
            )
        );
    });
}

/// A list whose name cells take the fixed heights of ROW_CELL_HEIGHTS through the "height"
/// attribute on the number column; fixed adds fixed sizing and fixed-height mode.
fn variable_height_view(fixed: bool) -> (OffscreenHost, TreeView) {
    let store = named_list(&["short", "middle", "tall"]);
    for (index, height) in ROW_CELL_HEIGHTS.iter().enumerate() {
        let row = iter_at(&store, &index.to_string());
        store
            .set_value(&row, NUMBER_COLUMN, ColumnValue::I32(*height))
            .unwrap();
    }
    let cell = CellRendererText::new().renderer();
    let column = TreeViewColumn::new_with_attributes(
        "",
        &cell,
        &[("text", NAME_COLUMN), ("height", NUMBER_COLUMN)],
    )
    .unwrap();
    if fixed {
        column.set_sizing(TreeColumnSizing::Fixed).unwrap();
        column.set_fixed_width(EDIT_COLUMN_WIDTH).unwrap();
    }
    let view = TreeView::new_with_model(&store).unwrap();
    view.set_headers_visible(false).unwrap();
    view.append_column(&column).unwrap();
    if fixed {
        view.set_fixed_height_mode(true).unwrap();
    }
    let host = OffscreenHost::new();
    host.map(&owned(&view));
    (host, view)
}

fn row_extents(view: &TreeView) -> Vec<(i32, i32)> {
    (0..ROW_CELL_HEIGHTS.len())
        .map(|index| {
            let area = view
                .get_background_area(Some(&path(&index.to_string())), None)
                .unwrap();
            (area.y, area.height)
        })
        .collect()
}

#[test]
fn rows_take_their_own_heights_from_their_cells() {
    on_scenario_stack(|| {
        let (_host, view) = variable_height_view(false);
        let mut expected = Vec::new();
        let mut y = 0;
        for height in ROW_CELL_HEIGHTS {
            let height = (height + VERTICAL_SEPARATOR).max(EXPANDER_EXTENT);
            expected.push((y, height));
            y += height;
        }
        assert_eq!(row_extents(&view), expected);
        let (_, natural) = view.widget().get_preferred_size().unwrap();
        assert_eq!(natural.height, y, "the request sums the row heights");
        let (tall_y, tall_height) = expected[2];
        let hit = view
            .get_path_at_pos(1, i64::from(tall_y + tall_height - 1))
            .unwrap()
            .expect("the last pixel row of the tall row");
        assert_eq!(path_text(&hit.0), "2");
    });
}

#[test]
fn fixed_height_mode_gives_every_row_the_first_row_height() {
    on_scenario_stack(|| {
        let (_host, view) = variable_height_view(true);
        let first = (ROW_CELL_HEIGHTS[0] + VERTICAL_SEPARATOR).max(EXPANDER_EXTENT);
        let expected: Vec<(i32, i32)> = (0..ROW_CELL_HEIGHTS.len() as i32)
            .map(|index| (index * first, first))
            .collect();
        assert_eq!(row_extents(&view), expected);
    });
}

pub(crate) fn record_filter(filter: &ColumnModelFilter, log: &NameLog) {
    for kind in [
        ColumnSignalKind::RowInserted,
        ColumnSignalKind::RowHasChildToggled,
        ColumnSignalKind::RowDeleted,
    ] {
        let sink = log.clone();
        filter.connect(kind, move |event| {
            sink.push(&format!("{}:{}", kind_name(kind), path_text(&event.path)));
        });
    }
}

#[test]
fn a_filter_announces_inserted_rows_only_in_referenced_levels() {
    let store = deep_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let log = NameLog::default();
    record_filter(&filter, &log);
    let a = iter_at(&store, "0");
    store
        .insert_with_values(Some(&a), -1, &tree_row("a1"))
        .unwrap();
    assert!(
        log.names().is_empty(),
        "the level below a was never built: GTK emits nothing ({:?})",
        log.names()
    );
    let mut parent = ColumnIter::invalid();
    let mut child = ColumnIter::invalid();
    assert!(filter.get_iter(&mut parent, &path("0")).unwrap());
    assert!(filter.iter_children(&mut child, Some(&parent)).unwrap());
    store
        .insert_with_values(Some(&a), -1, &tree_row("a2"))
        .unwrap();
    assert_eq!(
        log.names(),
        ["inserted:0:2"],
        "the referenced level reports the row"
    );
}

/// An editable view (its column wide enough for an entry) below a fixed pad and indented by a
/// margin, so it does not sit at its toplevel window origin.
pub(crate) fn offset_editable_view() -> (WidgetBox, TreeView, TreeViewColumn) {
    let store = named_list(&["a", "b", "c", "d", "e"]);
    let text_cell = CellRendererText::new();
    text_cell.set_editable(true).unwrap();
    let cell = text_cell.renderer();
    let column =
        TreeViewColumn::new_with_attributes("Name", &cell, &[("text", NAME_COLUMN)]).unwrap();
    column.set_min_width(EDIT_COLUMN_WIDTH).unwrap();
    let view = TreeView::new_with_model(&store).unwrap();
    view.append_column(&column).unwrap();
    view.widget().set_margin_start(VIEW_MARGIN).unwrap();
    let pad = Label::new("pad");
    pad.widget().set_size_request(-1, PAD_HEIGHT).unwrap();
    let column_box = WidgetBox::new(BoxOrientation::Vertical, 0);
    column_box.add(owned(&pad)).unwrap();
    column_box.add(owned(&view)).unwrap();
    (column_box, view, column)
}

fn translate(widget: &WidgetState, target: &WidgetState, x: i32, y: i32) -> (i32, i32) {
    widget
        .translate_coordinates(target, x, y)
        .unwrap()
        .expect("both widgets are realized in one toplevel")
}

#[test]
fn the_editor_is_a_bin_window_child_over_its_cell_area() {
    on_scenario_stack(|| {
        let (content, view, column) = offset_editable_view();
        let scene = Scene::open(&owned(&content));
        let widget = view.widget();
        assert_eq!(
            translate(&widget, &scene.toplevel(), 0, 0),
            (i32::from(VIEW_MARGIN), PAD_HEIGHT),
            "the view sits away from its window origin"
        );
        let row = path(EDITED_ROW);
        view.set_cursor(&row, Some(&column), true).unwrap();
        assert!(scene.settle_until(|| view.get_edit_widget().is_some()));
        let editor = view.get_edit_widget().unwrap().widget();
        let parent = editor.container_parent().expect("the editor has a parent");
        assert!(
            same_widget(&parent, &widget),
            "gtk_tree_view_put parents it to the view"
        );
        let bin = view.get_bin_window().expect("realized bin window");
        assert!(
            editor
                .get_parent_window()
                .unwrap()
                .is_some_and(|window| window.native_window().id() == bin.native_window().id()),
            "its parent window is the bin window"
        );
        let area = view.get_cell_area(Some(&row), Some(&column)).unwrap();
        let allocation = editor.allocation();
        assert_eq!(allocation.x, area.x, "the editor starts at the cell area");
        assert!(allocation.width >= area.width);
        assert!(
            allocation.y <= area.y && allocation.y + allocation.height >= area.y + area.height,
            "the editor covers the cell vertically: {allocation:?} over {area:?}"
        );
        let (x, y) = view
            .convert_bin_window_to_widget_coords(i64::from(allocation.x), i64::from(allocation.y))
            .unwrap();
        assert_eq!(
            translate(&editor, &widget, 0, 0),
            (x as i32, y as i32),
            "bin-window allocations translate through the bin window"
        );
        view.stop_cell_editing(true);
        assert!(view.get_edit_widget().is_none());
        assert!(
            editor.container_parent().is_none(),
            "the editor leaves the view"
        );
    });
}

#[test]
fn headers_and_rows_translate_when_the_view_is_offset_in_its_window() {
    on_scenario_stack(|| {
        let (content, view, column) = offset_editable_view();
        let scene = Scene::open(&owned(&content));
        let widget = view.widget();
        let button = column.get_button();
        let button = button.widget();
        assert_eq!(
            translate(&button, &widget, 0, 0),
            (column.get_x_offset(), 0),
            "the header button sits at its column offset on the header window"
        );
        let row = path(EDITED_ROW);
        let area = view.get_background_area(Some(&row), Some(&column)).unwrap();
        let hit = view
            .get_path_at_pos(i64::from(area.x + 1), i64::from(area.y + 1))
            .unwrap()
            .expect("a row under the background area");
        assert_eq!(path_text(&hit.0), EDITED_ROW);
        let (x, y) = view
            .convert_bin_window_to_widget_coords(i64::from(area.x), i64::from(area.y))
            .unwrap();
        assert_eq!(
            translate(&widget, &scene.toplevel(), x as i32, y as i32),
            (x as i32 + i32::from(VIEW_MARGIN), y as i32 + PAD_HEIGHT),
            "row positions follow the view's offset inside its window"
        );
    });
}

/// Extra width a padded leaf adds in its own adjust_size_request.
const ADJUST_PADDING: i32 = 7;
const LEAF_WIDTH: i32 = 30;
const LEAF_HEIGHT: i32 = 20;
const LEAF_MARGIN: i16 = 3;

// A constant-size leaf counting width measurements whose class adjust_size_request widens the
// request after GTK's default adjustment (margins and border).
struct PaddedLeaf(std::rc::Rc<std::cell::Cell<usize>>);

impl hex_toolkit::widget::WidgetClass for PaddedLeaf {
    fn get_preferred_width(
        &self,
        _widget: &WidgetState,
    ) -> hex_toolkit::widget_layout::WidgetAxisSize {
        self.0.set(self.0.get() + 1);
        hex_toolkit::widget_layout::WidgetAxisSize {
            minimum: LEAF_WIDTH,
            natural: LEAF_WIDTH,
        }
    }

    fn get_preferred_height(
        &self,
        _widget: &WidgetState,
    ) -> hex_toolkit::widget_layout::WidgetAxisSize {
        hex_toolkit::widget_layout::WidgetAxisSize {
            minimum: LEAF_HEIGHT,
            natural: LEAF_HEIGHT,
        }
    }

    fn adjust_size_request(
        &self,
        widget: &WidgetState,
        axis: hex_toolkit::widget_layout::WidgetLayoutAxis,
        request: hex_toolkit::widget_layout::WidgetAxisSize,
    ) -> Result<
        hex_toolkit::widget_layout::WidgetAxisSize,
        hex_toolkit::widget_layout::WidgetLayoutError,
    > {
        let adjusted = widget
            .layout_properties()
            .adjust_size_request(axis, request)?;
        let extra = match axis {
            hex_toolkit::widget_layout::WidgetLayoutAxis::Horizontal => ADJUST_PADDING,
            hex_toolkit::widget_layout::WidgetLayoutAxis::Vertical => 0,
        };
        Ok(hex_toolkit::widget_layout::WidgetAxisSize {
            minimum: adjusted.minimum + extra,
            natural: adjusted.natural + extra,
        })
    }
}

#[test]
fn box_grid_and_paned_measure_children_through_the_request_cache() {
    on_scenario_stack(|| {
        let leaf = |calls: &std::rc::Rc<std::cell::Cell<usize>>| {
            let widget = WidgetState::with_class(std::rc::Rc::new(PaddedLeaf(calls.clone())));
            widget.set_margin_start(LEAF_MARGIN).unwrap();
            widget.show().unwrap();
            widget
        };
        let expected = LEAF_WIDTH + i32::from(LEAF_MARGIN) + ADJUST_PADDING;
        let box_calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let column = WidgetBox::new(BoxOrientation::Horizontal, 0);
        column.add(OwnedWidget::new(leaf(&box_calls))).unwrap();
        let grid_calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let grid = hex_toolkit::grid::Grid::new();
        let attachment = hex_toolkit::grid::GridAttachment::new(0, 0, 1, 1).unwrap();
        grid.attach(leaf(&grid_calls), attachment).unwrap();
        let paned_calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let paned =
            hex_toolkit::paned::Paned::new(hex_toolkit::widget_layout::WidgetLayoutAxis::Vertical);
        paned
            .pack_first(OwnedWidget::new(leaf(&paned_calls)), true, true)
            .unwrap();
        for (name, parent, calls) in [
            ("box", column.widget(), &box_calls),
            ("grid", grid.widget(), &grid_calls),
            ("paned", paned.widget(), &paned_calls),
        ] {
            parent.show().unwrap();
            let width = parent.get_preferred_width().unwrap();
            assert_eq!(
                width.natural, expected,
                "{name}: the child's class adjust_size_request counts"
            );
            parent.queue_resize().unwrap();
            let again = parent.get_preferred_width().unwrap();
            assert_eq!(again.natural, expected);
            assert_eq!(
                calls.get(),
                1,
                "{name}: the parent's second layout reuses the child's cached request"
            );
        }
    });
}
