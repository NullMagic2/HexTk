//! Module: hex_toolkit.tests.verify_smoke.fixes.trees
//! Purpose: Regression tests for the trees group: a TreeView requests its column widths and
//! header plus rows, lays its rows out in the normal widget allocation and is mapped only once
//! its native windows are shown; an IconView requests its own item grid.
//! Created: 2026-11-17
//! Architecture: Views run in the shared offscreen host or on an Xvfb toplevel with the fixture
//! text services. Cells have fixed sizes, so expected requests follow GTK's formulas
//! (validate_row, gtk_icon_view_get_preferred_*) from the view's own style properties.

use crate::fixes::Request;
use crate::fixture::{
    NATIVE_TIMEOUT, NativeFixture, OffscreenHost, bind_text_services, on_scenario_stack,
};
use hex_toolkit::cell_renderer::{CellRenderContext, CellRenderer, CellRendererText};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::icon_view::IconView;
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{TreeColumnSizing, TreeViewColumn};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::WidgetAxisSize;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;

const TEXT_COLUMN: usize = 0;
const ROWS: [&str; 5] = ["one", "two", "three", "four", "five"];
/// Fixed cell size of every renderer and the fixed widths of the two tree columns.
const CELL_SIZE: (i32, i32) = (30, 18);
const COLUMN_WIDTHS: [i32; 2] = [70, 90];
/// Icon grid settings, all different so a misplaced term changes the request.
const ITEM_WIDTH: i32 = 60;
const ICON_COLUMNS: i32 = 2;
const COLUMN_SPACING: u32 = 4;
const ROW_SPACING: u32 = 7;
const MARGIN: u32 = 5;
const ITEM_PADDING: u32 = 3;
const WINDOW_SIZE: (i32, i32) = (320, 240);

fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

fn path(index: usize) -> TreePath {
    TreePath::from_indices(&[index as i32]).unwrap()
}

fn list_store() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for row in ROWS {
        store
            .insert_with_values(-1, &[(TEXT_COLUMN, text(row))])
            .unwrap();
    }
    store
}

fn store() -> ColumnModel {
    list_store().model().clone()
}

fn fixed_renderer() -> CellRenderer {
    let renderer = CellRendererText::new().renderer();
    renderer.set_fixed_size(CELL_SIZE.0, CELL_SIZE.1).unwrap();
    renderer
}

fn fixed_column(title: &str, width: i32) -> TreeViewColumn {
    let column =
        TreeViewColumn::new_with_attributes(title, &fixed_renderer(), &[("text", TEXT_COLUMN)])
            .unwrap();
    column.set_sizing(TreeColumnSizing::Fixed).unwrap();
    column.set_fixed_width(width).unwrap();
    column
}

/// Five rows in two fixed-width columns of fixed-size cells.
fn tree_view(store: &ColumnListStore) -> (TreeView, Vec<TreeViewColumn>) {
    let view = TreeView::new_with_model(store.model()).unwrap();
    let columns: Vec<_> = COLUMN_WIDTHS
        .iter()
        .enumerate()
        .map(|(index, width)| fixed_column(&format!("Column {index}"), *width))
        .collect();
    for column in &columns {
        view.append_column(column).unwrap();
    }
    view.widget().show().unwrap();
    (view, columns)
}

fn style_integer(widget: &WidgetState, name: &str) -> i32 {
    match widget.style_get_property(name).unwrap() {
        StyleValue::Number(value) => value as i32,
        other => panic!("{name} is a number: {other:?}"),
    }
}

/// GTK's validate_row height for fixed-size cells: the cell height plus the vertical
/// separator, at least the expander size plus half the horizontal separator.
fn expected_row_height(view: &TreeView) -> i32 {
    let widget = view.widget();
    let vertical = style_integer(&widget, "vertical-separator");
    let horizontal = style_integer(&widget, "horizontal-separator");
    let expander = style_integer(&widget, "expander-size") + horizontal / 2;
    (CELL_SIZE.1 + vertical).max(expander)
}

/// gtk_tree_view_size_request_columns: the tallest header button minimum height.
fn header_height(columns: &[TreeViewColumn]) -> i32 {
    columns
        .iter()
        .map(|column| {
            let (minimum, _) = column.get_button().widget().get_preferred_size().unwrap();
            minimum.height
        })
        .max()
        .unwrap()
}

fn exact(size: i32) -> WidgetAxisSize {
    WidgetAxisSize {
        minimum: size,
        natural: size,
    }
}

/// The fixed column widths, the last widened by the spare view width as no column expands.
fn allocated_column_widths(view: &TreeView) -> [i32; 2] {
    let spare = view.widget().allocation().width - COLUMN_WIDTHS.iter().sum::<i32>();
    assert!(spare >= 0, "the view gets at least its request");
    [COLUMN_WIDTHS[0], COLUMN_WIDTHS[1] + spare]
}

/// Every row has its background and cell areas in bin coordinates and is hit at its centre.
fn assert_rows_laid_out(view: &TreeView, columns: &[TreeViewColumn]) {
    let row_height = expected_row_height(view);
    let vertical = style_integer(&view.widget(), "vertical-separator");
    let allocation = view
        .allocation()
        .expect("the widget allocation laid out the rows");
    assert_eq!(allocation.row_height as i32, row_height);
    assert_eq!(
        allocation.content_height as i32,
        row_height * ROWS.len() as i32
    );
    assert_eq!(
        allocation.content_width as i32,
        view.widget().allocation().width
    );
    let mut x = 0;
    for (column, width) in columns.iter().zip(allocated_column_widths(view)) {
        assert_eq!(column.get_width(), width, "allocated column width");
        assert_eq!(column.get_x_offset(), x);
        x += width;
    }
    for index in 0..ROWS.len() {
        let top = index as i32 * row_height;
        for column in columns {
            let background = view
                .get_background_area(Some(&path(index)), Some(column))
                .unwrap();
            assert_eq!((background.y, background.height), (top, row_height));
            let cell = view
                .get_cell_area(Some(&path(index)), Some(column))
                .unwrap();
            assert_eq!(
                (cell.y, cell.height),
                (top + vertical / 2, row_height - vertical),
                "GTK cell area of row {index}"
            );
            let (hit, hit_column, cell_x, cell_y) = view
                .get_path_at_pos(
                    i64::from(background.x + background.width / 2),
                    i64::from(top + row_height / 2),
                )
                .unwrap()
                .expect("a row under the centre");
            assert_eq!(hit, path(index));
            assert!(TreeView::same_column(&hit_column, column));
            assert_eq!(
                (cell_x, cell_y),
                (i64::from(background.width / 2), i64::from(row_height / 2))
            );
        }
    }
    let below = i64::from(row_height) * ROWS.len() as i64 + 1;
    assert!(view.get_path_at_pos(1, below).unwrap().is_none());
    assert_eq!(
        view.get_visible_range().unwrap(),
        Some((path(0), path(ROWS.len() - 1)))
    );
}

#[test]
fn tree_view_requests_header_rows_and_column_widths() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let store = list_store();
        let (view, columns) = tree_view(&store);
        let owned = OwnedWidget::new(view.clone());
        host.map(&owned);
        let rows = ROWS.len() as i32;
        let row_height = expected_row_height(&view);
        let header = header_height(&columns);
        assert!(header > 0, "visible headers have a height");
        let width = COLUMN_WIDTHS.iter().sum::<i32>();
        let request = Request::of(&view.widget());
        assert_eq!(request.width, exact(width), "summed fixed column widths");
        assert_eq!(request.height, exact(header + rows * row_height));
        assert_eq!(
            view.widget().get_preferred_height_for_width(width).unwrap(),
            exact(header + rows * row_height),
            "constant-size request"
        );
        assert!(view.take_measurement_error().is_none());

        view.set_headers_visible(false).unwrap();
        let hidden = Request::of(&view.widget());
        assert_eq!(hidden.width, exact(width));
        assert_eq!(hidden.height, exact(rows * row_height), "no header height");
        view.set_headers_visible(true).unwrap();

        // GTK requests every validated row: a removed row shrinks the request by one row.
        let mut last = ColumnIter::invalid();
        assert!(
            store
                .model()
                .get_iter(&mut last, &path(ROWS.len() - 1))
                .unwrap()
        );
        store.remove(&mut last).unwrap();
        let shorter = Request::of(&view.widget());
        assert_eq!(shorter.height, exact(header + (rows - 1) * row_height));
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn tree_view_lays_out_rows_in_the_host_allocation() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let (view, columns) = tree_view(&list_store());
        let owned = OwnedWidget::new(view.clone());
        host.map(&owned);
        let request = Request::of(&view.widget());
        let allocation = view.widget().allocation();
        assert_eq!(
            (allocation.width, allocation.height),
            (request.width.natural, request.height.natural),
            "the host gives the view its request"
        );
        let layout = view.allocation().expect("no explicit allocate call needed");
        assert_eq!(layout.header_height as i32, header_height(&columns));
        assert_rows_laid_out(&view, &columns);
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn tree_view_is_mapped_with_shown_windows_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = fixture.window();
        bind_text_services(&window.widget());
        let (view, columns) = tree_view(&list_store());
        window
            .set_child(Some(&OwnedWidget::new(view.clone())))
            .unwrap();
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        window.widget().show().unwrap();
        assert!(
            fixture.pump_until(|| view.widget().get_mapped()),
            "view maps"
        );
        // Checked right after the mapped flag is observed, without waiting for the toplevel.
        let bin = view.get_bin_window().expect("realized bin window");
        let main = view.widget().get_window().expect("realized main window");
        for window in [&bin, &main] {
            let shown = fixture
                .context
                .wait_future(window.is_visible(), NATIVE_TIMEOUT)
                .unwrap()
                .unwrap();
            assert!(shown, "gtk_tree_view_map showed the window");
        }
        let size = view.widget().allocation();
        let bounds = PixelRect::new(
            size.x.into(),
            size.y.into(),
            size.width as u32,
            size.height as u32,
        )
        .unwrap();
        let context = CellRenderContext::for_widget(&view.widget()).unwrap();
        let row_height = expected_row_height(&view) as u32;
        let header = header_height(&columns) as u32;
        view.allocate(&context, bounds, row_height, header)
            .expect("native geometry work succeeds once mapped");
        assert!(view.take_native_failure().is_none());
        assert_rows_laid_out(&view, &columns);

        let toplevel = window.widget().get_window().expect("toplevel window");
        assert!(
            fixture.pump_until(|| toplevel.is_logically_viewable().unwrap_or(false)),
            "the toplevel window shows"
        );
        assert!(
            bin.is_logically_viewable().unwrap(),
            "bin window is viewable"
        );
        assert!(view.take_native_failure().is_none());
        window.widget().destroy();
        assert!(view.get_bin_window().is_none());
    });
}

/// Five text items; adjust_wrap_width gives the text cell a fixed width below ITEM_WIDTH.
fn icon_view(columns: i32) -> IconView {
    let view = IconView::new_with_model(&store()).unwrap();
    view.set_text_column(TEXT_COLUMN as i32).unwrap();
    view.set_item_width(ITEM_WIDTH).unwrap();
    view.set_columns(columns).unwrap();
    view.set_column_spacing(COLUMN_SPACING).unwrap();
    view.set_row_spacing(ROW_SPACING).unwrap();
    view.set_margin(MARGIN).unwrap();
    view.set_item_padding(ITEM_PADDING).unwrap();
    view.widget().show().unwrap();
    view
}

/// The padded item extents GTK lays out: the fixed item width and the laid-out item height.
fn padded_item_size(view: &IconView) -> (i32, i32) {
    let rect = view.get_cell_rect(&path(0), None).unwrap().unwrap();
    for index in 1..ROWS.len() {
        let other = view.get_cell_rect(&path(index), None).unwrap().unwrap();
        assert_eq!(
            other.height(),
            rect.height(),
            "one-line items share a height"
        );
    }
    (rect.width() as i32, rect.height() as i32)
}

/// Every item lies inside the allocation, in model order on the expected grid.
fn assert_items_visible(view: &IconView, per_row: usize) {
    let allocation = view.widget().allocation();
    for index in 0..ROWS.len() {
        let rect = view.get_cell_rect(&path(index), None).unwrap().unwrap();
        assert!(
            rect.x() >= 0
                && rect.y() >= 0
                && rect.x() + i64::from(rect.width()) <= i64::from(allocation.width)
                && rect.y() + i64::from(rect.height()) <= i64::from(allocation.height),
            "item {index} {rect:?} inside {allocation:?}"
        );
        assert_eq!(
            view.get_item_row(&path(index)).unwrap(),
            (index / per_row) as i32
        );
        assert_eq!(
            view.get_item_column(&path(index)).unwrap(),
            (index % per_row) as i32
        );
    }
    assert_eq!(
        view.get_visible_range().unwrap(),
        Some((path(0), path(ROWS.len() - 1)))
    );
}

#[test]
fn icon_view_requests_a_fixed_column_grid() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let view = icon_view(ICON_COLUMNS);
        let owned = OwnedWidget::new(view.clone());
        host.map(&owned);
        let (item_width, item_height) = padded_item_size(&view);
        let padding = 2 * ITEM_PADDING as i32;
        assert_eq!(
            item_width,
            ITEM_WIDTH + padding,
            "item-width plus both paddings"
        );
        let margins = 2 * MARGIN as i32;
        let columns = ICON_COLUMNS;
        let rows = (ROWS.len() as i32 + columns - 1) / columns;
        let width = columns * item_width + (columns - 1) * COLUMN_SPACING as i32 + margins;
        let height = rows * item_height + (rows - 1) * ROW_SPACING as i32 + margins;
        let request = Request::of(&view.widget());
        assert_eq!(
            request.width,
            exact(width),
            "fixed columns, spacing and margins"
        );
        assert_eq!(request.height, exact(height), "rows, spacing and margins");
        assert_eq!(
            view.widget().get_preferred_height_for_width(width).unwrap(),
            exact(height)
        );
        assert_items_visible(&view, columns as usize);
        host.unmap_and_destroy(&owned);
    });
}

/// Allocates the view at width by its height-for-width minimum, as a toplevel of that width
/// does; the offscreen host alone renders at the plain minimum height.
fn render_at_width(host: &OffscreenWindow, view: &IconView, width: i32) -> i32 {
    let height = view
        .widget()
        .get_preferred_height_for_width(width)
        .unwrap()
        .minimum;
    let size = PixelDimensions::new(width as u32, height as u32).unwrap();
    host.render_at_size(size).unwrap();
    assert!(view.widget().get_mapped(), "view maps in the host");
    let allocation = view.widget().allocation();
    assert_eq!((allocation.width, allocation.height), (width, height));
    height
}

/// A view with fitting columns in an unrendered offscreen host, and its request there.
fn hosted_icon_view() -> (OffscreenWindow, IconView, Request) {
    let host = OffscreenWindow::new().unwrap();
    bind_text_services(&host.widget());
    let view = icon_view(-1);
    host.set_child(Some(&OwnedWidget::new(view.clone())))
        .unwrap();
    let request = Request::of(&view.widget());
    (host, view, request)
}

fn destroy_hosted(host: &OffscreenWindow, view: &IconView) {
    view.widget().destroy();
    host.widget().destroy();
}

#[test]
fn icon_view_requests_one_item_minimum_and_one_row_natural() {
    on_scenario_stack(|| {
        let (host, view, request) = hosted_icon_view();
        let one_row = render_at_width(&host, &view, request.width.natural);
        let (item_width, item_height) = padded_item_size(&view);
        let margins = 2 * MARGIN as i32;
        let n_items = ROWS.len() as i32;
        assert_eq!(
            request.width,
            WidgetAxisSize {
                minimum: item_width + margins,
                natural: n_items * item_width + (n_items - 1) * COLUMN_SPACING as i32 + margins,
            }
        );
        assert_eq!(
            request.height,
            WidgetAxisSize {
                minimum: item_height + margins,
                natural: n_items * item_height + (n_items - 1) * ROW_SPACING as i32 + margins,
            }
        );
        // At the natural width every item fits in one row; at the minimum, one item per row.
        assert_eq!(one_row, item_height + margins);
        assert_items_visible(&view, ROWS.len());
        destroy_hosted(&host, &view);

        let (host, view, again) = hosted_icon_view();
        assert_eq!(again, request);
        let one_column = render_at_width(&host, &view, request.width.minimum);
        assert_eq!(one_column, request.height.natural);
        assert_items_visible(&view, 1);
        destroy_hosted(&host, &view);
    });
}

#[test]
fn empty_icon_view_requests_both_margins() {
    on_scenario_stack(|| {
        let view = IconView::new().unwrap();
        view.set_margin(MARGIN).unwrap();
        view.widget().show().unwrap();
        let owned = OwnedWidget::new(view.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let request = Request::of(&view.widget());
        let margins = exact(2 * MARGIN as i32);
        assert_eq!((request.width, request.height), (margins, margins));
        let allocation = view.widget().allocation();
        assert_eq!(
            (allocation.width, allocation.height),
            (2 * MARGIN as i32, 2 * MARGIN as i32)
        );
        host.unmap_and_destroy(&owned);
    });
}
