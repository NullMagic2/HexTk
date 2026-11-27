//! Module: hex_toolkit.tests.verify_deep.d06.columns
//! Purpose: Verify TreeViewColumn sizing modes, width limits, expansion, visibility, header
//! widgets, clickability and sort column ids.
//! Created: 2026-11-17
//! Architecture: Width scenarios lay out real views in a d06 TreeScene on Xvfb and read the
//! column widths the view allocated; property scenarios record the column's changed signal.

use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, bind_text_services, on_scenario_stack};
use hex_toolkit::column_store::ColumnListStore;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{TreeColumnProperty, TreeColumnSizing, TreeViewColumn};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;

const FIXED_WIDTH: i32 = 50;
const MIN_WIDTH: i32 = 90;
const MAX_WIDTH: i32 = 30;
/// Extra width given to a view beyond its natural size.
const EXTRA_WIDTH: i32 = 100;
const LONG_TEXT: &str = "a considerably long cell text";

fn record_column(column: &TreeViewColumn, label: &str, log: &NameLog) {
    let (sink, name) = (log.clone(), label.to_owned());
    column.connect_changed(move |property| sink.push(&format!("{name}:{property:?}")));
}

/// A view of named columns over one store; each column shows the name column.
fn view_with(store: &ColumnListStore, titles: &[&str]) -> (TreeView, Vec<TreeViewColumn>) {
    let view = TreeView::new_with_model(store).unwrap();
    let columns = titles
        .iter()
        .map(|title| {
            let (column, _) = name_column(title);
            view.append_column(&column).unwrap();
            column
        })
        .collect();
    (view, columns)
}

fn relaid(tree: &TreeScene) {
    tree.view.widget().queue_resize().unwrap();
    assert!(tree.scene.settle_until(|| tree.view.allocation().is_ok()));
    tree.scene.settle_for(INPUT_SETTLE);
}

#[test]
fn fixed_grow_only_and_autosize_columns_follow_their_sizing_rules() {
    on_scenario_stack(|| {
        let store = named_list(&[LONG_TEXT, "b"]);
        let (view, columns) = view_with(&store, &["Fixed", "Grow", "Auto"]);
        columns[0].set_sizing(TreeColumnSizing::Fixed).unwrap();
        columns[0].set_fixed_width(FIXED_WIDTH).unwrap();
        columns[2].set_sizing(TreeColumnSizing::Autosize).unwrap();
        // Offscreen the host follows the view's request, so no spare width hides a shrink.
        let host = OffscreenWindow::new().unwrap();
        bind_text_services(&host.widget());
        host.set_child(Some(&OwnedWidget::new(view.clone())))
            .unwrap();
        view.widget().show().unwrap();
        host.render().unwrap();
        assert_eq!(
            columns[0].get_width(),
            FIXED_WIDTH,
            "fixed ignores the content"
        );
        let (grow, auto) = (columns[1].get_width(), columns[2].get_width());
        assert!(grow > FIXED_WIDTH && auto > FIXED_WIDTH, "{grow} {auto}");
        let long = iter_at(&store, "0");
        store.set_value(&long, NAME_COLUMN, text("a")).unwrap();
        host.render().unwrap();
        assert_eq!(
            columns[1].get_width(),
            grow,
            "grow-only never shrinks by itself"
        );
        assert!(
            columns[2].get_width() < auto,
            "autosize follows the content"
        );
        view.columns_autosize().unwrap();
        host.render().unwrap();
        assert!(
            columns[1].get_width() < grow,
            "columns_autosize lets it shrink"
        );
        assert_eq!(columns[0].get_width(), FIXED_WIDTH);
        host.widget().destroy();
    });
}

#[test]
fn min_and_max_width_clamp_and_hidden_columns_take_no_space() {
    on_scenario_stack(|| {
        let store = named_list(&[LONG_TEXT, "b"]);
        let (view, columns) = view_with(&store, &["Min", "Max", "Last"]);
        let short = TreeViewColumn::new_with_attributes(
            "Min",
            &hex_toolkit::cell_renderer::CellRendererText::new().renderer(),
            &[("text", NUMBER_COLUMN)],
        )
        .unwrap();
        view.remove_column(&columns[0]).unwrap();
        view.insert_column(&short, 0).unwrap();
        short.set_min_width(MIN_WIDTH).unwrap();
        columns[1].set_max_width(MAX_WIDTH).unwrap();
        let tree = TreeScene::open(&view);
        assert_eq!(
            short.get_width(),
            MIN_WIDTH,
            "min-width widens a narrow column"
        );
        assert_eq!(
            columns[1].get_width(),
            MAX_WIDTH,
            "max-width narrows a wide one"
        );
        assert_eq!(columns[1].get_x_offset(), MIN_WIDTH);
        let log = NameLog::default();
        record_column(&columns[1], "max", &log);
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = changes.clone();
        view.connect_columns_changed(move |_| counter.set(counter.get() + 1));
        columns[1].set_visible(false);
        columns[1].set_visible(false);
        assert_eq!(take(&log), ["max:Visible"], "visible notifies once");
        assert_eq!(changes.get(), 0, "visibility is not a column list change");
        relaid(&tree);
        assert_eq!(
            columns[2].get_x_offset(),
            MIN_WIDTH,
            "the next column moves into the hidden column's place"
        );
    });
}

#[test]
fn expanding_columns_share_the_extra_width() {
    on_scenario_stack(|| {
        let store = named_list(&["x", "y"]);
        let (view, columns) = view_with(&store, &["One", "Two", "Three"]);
        columns[0].set_expand(true);
        columns[2].set_expand(true);
        let tree = TreeScene::open(&view);
        let natural: Vec<i32> = columns.iter().map(TreeViewColumn::get_width).collect();
        let width = view.widget().allocation().width;
        view.widget()
            .set_size_request(width + EXTRA_WIDTH, -1)
            .unwrap();
        assert!(tree.scene.settle_until(|| {
            view.widget().allocation().width == width + EXTRA_WIDTH
                && columns[0].get_width() > natural[0]
        }));
        let grown: Vec<i32> = columns
            .iter()
            .zip(&natural)
            .map(|(column, before)| column.get_width() - before)
            .collect();
        assert_eq!(grown[1], 0, "a column without expand keeps its width");
        assert_eq!(
            grown[0] + grown[2],
            EXTRA_WIDTH,
            "all extra width is handed out"
        );
        assert!(
            (grown[0] - grown[2]).abs() <= 1,
            "expanding columns share it: {grown:?}"
        );
    });
}

#[test]
fn a_header_widget_replaces_the_title_and_notifies_once() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, columns) = view_with(&store, &["Title"]);
        let column = &columns[0];
        let log = NameLog::default();
        record_column(column, "column", &log);
        let header = OwnedWidget::new(Label::new("Custom"));
        column.set_widget(Some(&header));
        assert_eq!(take(&log), ["column:Widget"]);
        assert!(column.get_widget().unwrap().shares_object_with(&header));
        assert_eq!(
            column.get_title(),
            "Title",
            "the title is kept under the widget"
        );
        column.set_title("Renamed").unwrap();
        assert_eq!(take(&log), ["column:Title"]);
        column.set_widget(None);
        assert_eq!(take(&log), ["column:Widget"]);
        assert!(!column.get_clickable(), "columns start unclickable");
        view.set_headers_clickable(false).unwrap();
        assert!(
            log.names().is_empty(),
            "an unchanged column does not notify"
        );
        view.set_headers_clickable(true).unwrap();
        assert!(column.get_clickable());
        assert_eq!(take(&log), ["column:Clickable"]);
        view.set_headers_clickable(false).unwrap();
        assert!(!column.get_clickable());
        assert_eq!(take(&log), ["column:Clickable"]);
        column.set_alignment(0.5).unwrap();
        column.set_alignment(0.5).unwrap();
        assert_eq!(take(&log), ["column:Alignment"]);
    });
}

#[test]
fn a_sort_column_id_makes_the_header_clickable_until_it_is_unset() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (_view, columns) = view_with(&store, &["Sort"]);
        let column = &columns[0];
        column.set_clickable(false);
        let log = NameLog::default();
        record_column(column, "column", &log);
        column.set_sort_column_id(NUMBER_COLUMN as i32).unwrap();
        assert!(column.get_clickable());
        let names = take(&log);
        assert!(names.contains(&"column:Clickable".to_owned()), "{names:?}");
        assert_eq!(
            names.last().map(String::as_str),
            Some("column:SortColumnId")
        );
        column.clicked().unwrap();
        assert!(column.get_sort_indicator());
        assert_eq!(
            store.get_sort_column_id().column,
            hex_toolkit::column_store::ColumnSortColumn::Column(NUMBER_COLUMN)
        );
        take(&log);
        column.set_sort_column_id(-1).unwrap();
        assert!(!column.get_clickable() && !column.get_sort_indicator());
        let names = take(&log);
        assert!(
            names.contains(&"column:SortIndicator".to_owned()),
            "{names:?}"
        );
        assert!(column.set_sort_column_id(-2).is_err());
        assert!(log.names().is_empty());
        let _ = TreeColumnProperty::SortColumnId;
    });
}
