//! Module: hex_toolkit.tests.verify_deep.d06.view
//! Purpose: Verify TreeView model swaps, expansion signals, activation, cursor and column
//! signals, header sorting, search, hit testing and handler re-entrancy.
//! Created: 2026-11-17
//! Architecture: Views over d06 fixture stores record their signals into one NameLog. State
//! scenarios run without a display; activation, keys, header clicks and geometry run in a
//! d06 TreeScene on Xvfb with real XTEST input.

use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::column_store::{ColumnIter, ColumnModel, ColumnSortColumn};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use std::cell::Cell;
use std::rc::Rc;

/// A fixed column width that holds three tree levels of indentation and expanders.
const WIDE_COLUMN: i32 = 200;

/// Records row signals of a view as "signal:path".
fn record_rows(view: &TreeView, log: &NameLog) {
    let sink = log.clone();
    view.connect_test_expand_row(move |event| {
        sink.push(&format!("test-expand-row:{}", path_text(&event.path)));
        false
    });
    let sink = log.clone();
    view.connect_row_expanded(move |event| {
        sink.push(&format!("row-expanded:{}", path_text(&event.path)));
    });
    let sink = log.clone();
    view.connect_test_collapse_row(move |event| {
        sink.push(&format!("test-collapse-row:{}", path_text(&event.path)));
        false
    });
    let sink = log.clone();
    view.connect_row_collapsed(move |event| {
        sink.push(&format!("row-collapsed:{}", path_text(&event.path)));
    });
    let sink = log.clone();
    view.connect_row_activated(move |event| {
        let title = event.column.as_ref().map(TreeViewColumn::get_title);
        sink.push(&format!(
            "row-activated:{}:{}",
            path_text(&event.path),
            title.unwrap_or_default()
        ));
    });
    let sink = log.clone();
    view.connect_cursor_changed(move |view| {
        sink.push(&format!(
            "cursor-changed:{}",
            cursor(view).unwrap_or_default()
        ));
    });
    let sink = log.clone();
    view.get_selection().connect_changed(move |change| {
        let rows: Vec<String> = change.selected.iter().map(path_text).collect();
        sink.push(&format!("changed:{}", rows.join(",")));
    });
}

#[test]
fn set_model_notifies_once_then_reports_the_cleared_selection() {
    on_scenario_stack(|| {
        let first = fruit_list();
        let second = named_list(&["x", "y"]);
        let (view, column) = name_view(&first);
        view.set_cursor(&path("1"), Some(&column), false).unwrap();
        view.expand_all().unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        view.connect_property_changed(move |change| {
            sink.push(&format!("notify:{:?}", change.property));
        });
        record_rows(&view, &log);
        view.set_model(Some(&second)).unwrap();
        // GTK drops the old model's cursor with a cursor-changed first
        // (V/probes/gtk-k05/extra.out).
        assert_eq!(
            take(&log),
            ["cursor-changed:", "notify:Model", "changed:"],
            "cursor-changed, notify::model, then the selection's changed"
        );
        assert_eq!(cursor(&view), None);
        assert!(selected(&view).is_empty());
        view.set_model(Some(&second)).unwrap();
        assert!(log.names().is_empty(), "the same model is ignored");
        view.set_model(None).unwrap();
        assert_eq!(take(&log), ["cursor-changed:", "notify:Model", "changed:"]);
        assert!(view.get_model().is_none());
        assert!(
            view.expand_all().is_err(),
            "nothing to expand without a model"
        );
    });
}

#[test]
fn test_expand_row_can_veto_and_the_first_true_handler_stops_the_others() {
    on_scenario_stack(|| {
        let store = fruit_tree();
        let (view, _) = name_view(&store);
        let log = NameLog::default();
        record_rows(&view, &log);
        let sink = log.clone();
        view.connect_test_expand_row(move |event| {
            sink.push("veto");
            event.path == path("1")
        });
        let sink = log.clone();
        view.connect_test_expand_row(move |_| {
            sink.push("late");
            false
        });
        assert!(!view.expand_row(&path("1"), false).unwrap());
        assert_eq!(take(&log), ["test-expand-row:1", "veto"]);
        assert!(!view.row_expanded(&path("1")).unwrap());
        assert!(view.expand_row(&path("0"), false).unwrap());
        assert_eq!(
            take(&log),
            ["test-expand-row:0", "veto", "late", "row-expanded:0"]
        );
        assert!(
            !view.expand_row(&path("0"), false).unwrap(),
            "an expanded row does not expand again"
        );
        assert!(log.names().is_empty(), "nor is it tested again");
        assert!(view.collapse_row(&path("0")).unwrap());
        assert_eq!(take(&log), ["test-collapse-row:0", "row-collapsed:0"]);
        assert!(
            !view.collapse_row(&path("0:0")).unwrap(),
            "a leaf never collapses"
        );
        assert!(log.names().is_empty());
        assert!(view.expand_row(&path("0"), true).unwrap());
        assert!(
            view.row_expanded(&path("0:1")).unwrap(),
            "open_all expands descendants"
        );
    });
}

#[test]
fn collapsing_the_cursor_parent_moves_the_cursor_before_row_collapsed() {
    on_scenario_stack(|| {
        let store = fruit_tree();
        let (view, column) = name_view(&store);
        // GTK's set_cursor does not expand: a row under a collapsed parent clears the cursor
        // (V/probes/gtk-k05/view_methods.out), so the parent is expanded first.
        view.expand_to_path(&path("0:1")).unwrap();
        view.set_cursor(&path("0:1"), Some(&column), false).unwrap();
        assert!(
            view.row_expanded(&path("0")).unwrap(),
            "expand_to_path expands to the row"
        );
        let log = NameLog::default();
        record_rows(&view, &log);
        assert!(view.collapse_row(&path("0")).unwrap());
        assert_eq!(
            take(&log),
            [
                "test-collapse-row:0",
                "changed:",
                "changed:0",
                "cursor-changed:0",
                "row-collapsed:0"
            ],
            "the hidden row is unselected, the cursor lands on the parent, then row-collapsed"
        );
        assert_eq!(cursor(&view).as_deref(), Some("0"));
    });
}

#[test]
fn a_row_expanded_handler_that_collapses_again_nests_cleanly() {
    on_scenario_stack(|| {
        let store = fruit_tree();
        let (view, _) = name_view(&store);
        let log = NameLog::default();
        record_rows(&view, &log);
        let inner = view.clone();
        view.connect_row_expanded(move |event| {
            inner.collapse_row(&event.path).unwrap();
        });
        assert!(view.expand_row(&path("1"), false).unwrap());
        assert_eq!(
            take(&log),
            [
                "test-expand-row:1",
                "row-expanded:1",
                "test-collapse-row:1",
                "row-collapsed:1"
            ]
        );
        assert!(!view.row_expanded(&path("1")).unwrap());
    });
}

#[test]
fn columns_changed_fires_once_per_real_column_change() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let view = TreeView::new_with_model(&store).unwrap();
        let count = Rc::new(Cell::new(0));
        let counter = count.clone();
        view.connect_columns_changed(move |_| counter.set(counter.get() + 1));
        let (first, _) = name_column("First");
        let (second, _) = name_column("Second");
        view.append_column(&first).unwrap();
        view.append_column(&second).unwrap();
        assert_eq!(count.get(), 2);
        view.move_column_after(&second, Some(&first)).unwrap();
        assert_eq!(count.get(), 2, "a move to the same place changes nothing");
        view.move_column_after(&second, None).unwrap();
        assert_eq!(count.get(), 3);
        assert!(TreeView::same_column(&view.get_column(0).unwrap(), &second));
        assert!(view.append_column(&second).is_err());
        assert_eq!(count.get(), 3, "a refused append emits nothing");
        view.remove_column(&first).unwrap();
        assert_eq!(count.get(), 4);
        assert!(first.get_tree_view().is_none());
        view.set_model(None).unwrap();
        assert_eq!(count.get(), 4, "model changes are not column changes");
    });
}

#[test]
fn a_double_click_activates_the_row_once() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        let log = NameLog::default();
        record_rows(&view, &log);
        tree.double_click_row("2", &column);
        assert!(
            tree.scene
                .settle_until(|| log.names().iter().any(|name| name.starts_with("row-act")))
        );
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(
            take(&log),
            [
                "changed:2",
                "cursor-changed:2",
                "cursor-changed:2",
                "row-activated:2:Name"
            ],
            "each press sets the cursor; the second one also activates the row"
        );
    });
}

#[test]
fn enter_activates_the_cursor_row_after_the_move_cursor_handlers() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("1"), Some(&column), false).unwrap();
        tree.focus_view();
        let log = NameLog::default();
        record_rows(&view, &log);
        let sink = log.clone();
        view.connect_move_cursor(move |request| {
            sink.push(&format!("move-cursor:{}", request.arguments.count));
            false
        });
        tree.scene.key("Down");
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("2"))
        );
        assert_eq!(
            take(&log),
            ["move-cursor:1", "changed:2", "cursor-changed:2"],
            "the action handler runs before the class moves the cursor"
        );
        tree.scene.key("Return");
        assert!(
            tree.scene
                .settle_until(|| log.names().iter().any(|name| name.starts_with("row-act")))
        );
        assert_eq!(take(&log), ["row-activated:2:Name"]);
    });
}

#[test]
fn a_header_click_cycles_the_sort_order_and_the_indicator() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        column.set_sort_column_id(NUMBER_COLUMN as i32).unwrap();
        assert!(
            column.get_clickable(),
            "a sort column id makes the header clickable"
        );
        let tree = TreeScene::open(&view);
        let log = NameLog::default();
        let sink = log.clone();
        store.connect_sort_column_changed(move |selection| {
            sink.push(&format!(
                "sort:{:?}:{:?}",
                selection.column, selection.order
            ));
        });
        let sink = log.clone();
        column.connect_clicked(move |_| sink.push("clicked"));
        tree.scene.click(&column.get_button().widget());
        assert!(tree.scene.settle_until(|| log.len() >= 2));
        assert_eq!(
            take(&log),
            ["sort:Column(1):Ascending", "clicked"],
            "the column's own sort handler was connected first"
        );
        assert!(column.get_sort_indicator());
        assert_eq!(column.get_sort_order(), TreeSortOrder::Ascending);
        assert_eq!(
            top_names(&store),
            ["apple", "banana", "cherry", "date", "elderberry"]
        );
        tree.scene.click(&column.get_button().widget());
        assert!(tree.scene.settle_until(|| log.len() >= 2));
        assert_eq!(take(&log), ["sort:Column(1):Descending", "clicked"]);
        assert_eq!(column.get_sort_order(), TreeSortOrder::Descending);
        store
            .set_sort_column_id(
                ColumnSortColumn::Column(NAME_COLUMN),
                TreeSortOrder::Ascending,
            )
            .unwrap();
        assert!(
            !column.get_sort_indicator(),
            "another sort column turns the indicator off"
        );
        tree.scene.settle_for(INPUT_SETTLE);
    });
}

#[test]
fn typing_starts_the_interactive_search_only_while_enabled() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("0"), Some(&column), false).unwrap();
        tree.focus_view();
        assert_eq!(view.get_search_column(), NAME_COLUMN as i32);
        tree.scene.key("b");
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("3")),
            "the first row starting with b is banana"
        );
        assert!(
            view.search_popup_window()
                .is_some_and(|popup| popup.widget().is_visible()),
            "the search popup shows the typed text"
        );
        tree.scene.key("Escape");
        assert!(tree.scene.settle_until(|| {
            view.search_popup_window()
                .is_none_or(|popup| !popup.widget().is_visible())
        }));
        view.set_enable_search(false);
        view.set_cursor(&path("0"), Some(&column), false).unwrap();
        tree.focus_view();
        tree.scene.key("d");
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(
            cursor(&view).as_deref(),
            Some("0"),
            "no search while disabled"
        );
        assert!(
            view.search("d").unwrap() == Some(path("4")),
            "the programmatic search still works"
        );
    });
}

#[test]
fn hit_testing_reports_rows_cells_and_blank_space() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "b", "c"]);
        let (view, column) = name_view(&store);
        let (second, _) = name_column("Second");
        view.append_column(&second).unwrap();
        let _tree = TreeScene::open(&view);
        let area = view
            .get_background_area(Some(&path("1")), Some(&second))
            .unwrap();
        let (hit, hit_column, cell_x, cell_y) = view
            .get_path_at_pos(i64::from(area.x + 3), i64::from(area.y + 2))
            .unwrap()
            .expect("a row under the point");
        assert_eq!(hit, path("1"));
        assert!(TreeView::same_column(&hit_column, &second));
        assert_eq!(
            (cell_x, cell_y),
            (3, 2),
            "cell coordinates are background relative"
        );
        let rows_height = area.height * 3;
        assert!(
            view.get_path_at_pos(i64::from(area.x + 1), i64::from(rows_height + 1))
                .unwrap()
                .is_none(),
            "nothing below the last row"
        );
        assert!(view.get_path_at_pos(-1, 0).unwrap().is_none());
        let (blank, _) = view
            .is_blank_at_pos(i64::from(area.x + 1), i64::from(rows_height + 1))
            .unwrap();
        assert!(blank, "below the rows is blank");
        let first = view
            .get_background_area(Some(&path("0")), Some(&column))
            .unwrap();
        assert_eq!(
            first.y + first.height,
            area.y,
            "rows are stacked without gaps"
        );
        assert_eq!(area.x, first.x + first.width, "columns are side by side");
    });
}

#[test]
fn separator_rows_are_skipped_by_selection_clicks_and_keys() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "-", "c"]);
        let (view, column) = name_view(&store);
        view.set_row_separator_func(Some(Rc::new(|model: &ColumnModel, iter: &ColumnIter| {
            name_of(model, iter) == "-"
        })))
        .unwrap();
        let tree = TreeScene::open(&view);
        let selection = view.get_selection();
        // The view's initial focus selects its first row (gtk_tree_view_focus_to_cursor,
        // V/probes/gtk-k05/selection.out), so the selection starts empty only after this.
        selection.unselect_all().unwrap();
        selection.select_path(&path("1")).unwrap();
        assert!(selected(&view).is_empty(), "a separator cannot be selected");
        tree.click_row("0", &column, &[]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["0"]));
        tree.click_row("1", &column, &[]);
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(
            selected(&view),
            ["0"],
            "a click on a separator selects nothing"
        );
        assert_eq!(cursor(&view).as_deref(), Some("0"));
        tree.focus_view();
        tree.scene.key("Down");
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("2")),
            "the cursor jumps over the separator"
        );
        let log = NameLog::default();
        record_rows(&view, &log);
        view.row_activated(&path("1"), None).unwrap();
        assert!(log.names().is_empty(), "separators are never activated");
    });
}

#[test]
fn a_realized_view_survives_losing_and_regaining_its_model() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("2"), Some(&column), false).unwrap();
        view.set_model(None).unwrap();
        assert!(tree.scene.settle_until(|| view.allocation().is_ok()));
        assert!(view.get_path_at_pos(5, 5).unwrap().is_none());
        assert_eq!(view.allocation().unwrap().content_height, 0);
        let other = named_list(&["x", "y"]);
        view.set_model(Some(&other)).unwrap();
        assert!(tree.scene.settle_until(|| {
            view.allocation()
                .is_ok_and(|layout| layout.content_height == layout.row_height * 2)
        }));
        assert!(view.get_bin_window().is_some(), "the bin window stays");
        store
            .insert_with_values(0, &[(NAME_COLUMN, text("ignored"))])
            .unwrap();
        assert_eq!(top_names(view.get_model().as_ref().unwrap()), ["x", "y"]);
        assert!(view.take_forwarding_error().is_none());
    });
}

#[test]
fn destroying_the_view_in_row_activated_skips_the_later_handlers() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        let log = NameLog::default();
        let sink = log.clone();
        view.connect_row_activated(move |event| {
            sink.push("first");
            event
                .column
                .as_ref()
                .unwrap()
                .get_tree_view()
                .unwrap()
                .widget()
                .destroy();
        });
        let sink = log.clone();
        view.connect_row_activated(move |_| sink.push("second"));
        view.row_activated(&path("1"), Some(&column)).unwrap();
        assert_eq!(
            log.names(),
            ["first"],
            "dispose disconnects the remaining handlers"
        );
        assert!(view.widget().is_destroyed());
        assert!(view.get_bin_window().is_none());
        assert!(view.row_activated(&path("1"), None).is_err());
        assert_eq!(log.len(), 1);
        tree.scene.settle_for(INPUT_SETTLE);
    });
}

#[test]
fn fixed_height_mode_measures_only_the_first_row() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "tall\nrow\nhere", "c"]);
        let (view, column) = name_view(&store);
        let tree = TreeScene::open(&view);
        let natural = view.allocation().unwrap().row_height;
        column
            .set_sizing(hex_toolkit::tree_view_column::TreeColumnSizing::Fixed)
            .unwrap();
        column.set_fixed_width(60).unwrap();
        view.set_fixed_height_mode(true).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        view.connect_property_changed(move |change| {
            sink.push(&format!("{:?}", change.property));
        });
        view.set_fixed_height_mode(true).unwrap();
        assert!(log.names().is_empty(), "an unchanged mode does not notify");
        assert!(tree.scene.settle_until(|| {
            view.allocation()
                .is_ok_and(|layout| layout.row_height < natural)
        }));
        let fixed = view.allocation().unwrap();
        let first = view.get_background_area(Some(&path("0")), None).unwrap();
        let tall = view.get_background_area(Some(&path("1")), None).unwrap();
        assert_eq!(
            first.height, tall.height,
            "every row takes the first row's height"
        );
        assert_eq!(fixed.content_height, fixed.row_height * 3);
    });
}

#[test]
fn child_rows_shift_by_indentation_and_expander_size() {
    on_scenario_stack(|| {
        let store = fruit_tree();
        let (view, column) = name_view(&store);
        // A wide fixed column keeps the deepest cell from being clipped to zero width.
        column
            .set_sizing(hex_toolkit::tree_view_column::TreeColumnSizing::Fixed)
            .unwrap();
        column.set_fixed_width(WIDE_COLUMN).unwrap();
        view.set_level_indentation(10).unwrap();
        view.expand_all().unwrap();
        let tree = TreeScene::open(&view);
        let style = |name: &str| match view.widget().style_get_property(name).unwrap() {
            hex_toolkit::style_values::StyleValue::Number(value) => value as i32,
            other => panic!("{name}: {other:?}"),
        };
        let expander = style("expander-size") + style("horizontal-separator") / 2;
        let top = view.get_cell_area(Some(&path("0")), Some(&column)).unwrap();
        let child = view
            .get_cell_area(Some(&path("0:1")), Some(&column))
            .unwrap();
        let grandchild = view
            .get_cell_area(Some(&path("0:1:0")), Some(&column))
            .unwrap();
        assert_eq!(
            child.x - top.x,
            10 + expander,
            "one level adds indentation and expander"
        );
        assert_eq!(grandchild.x - child.x, 10 + expander);
        assert_eq!(top.width - child.width, 10 + expander);
        view.set_show_expanders(false).unwrap();
        assert!(tree.scene.settle_until(|| view.allocation().is_ok()));
        let top = view.get_cell_area(Some(&path("0")), Some(&column)).unwrap();
        let child = view
            .get_cell_area(Some(&path("0:1")), Some(&column))
            .unwrap();
        assert_eq!(
            child.x - top.x,
            10,
            "without expanders only the indentation remains"
        );
    });
}

#[test]
fn the_tooltip_column_owns_has_tooltip_and_reads_the_row_text() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        assert!(!view.widget().get_has_tooltip());
        view.set_tooltip_column(NAME_COLUMN as i32).unwrap();
        assert!(
            view.widget().get_has_tooltip(),
            "a tooltip column turns has-tooltip on"
        );
        assert_eq!(
            view.tooltip_text(&path("2")).unwrap().as_deref(),
            Some("elderberry")
        );
        view.set_tooltip_column(-1).unwrap();
        assert!(!view.widget().get_has_tooltip());
        assert_eq!(view.tooltip_text(&path("2")).unwrap(), None);
    });
}
