//! Module: hex_toolkit.tests.verify_deep.d06.selection
//! Purpose: Verify TreeSelection modes, changed emission counts, vetoes and real input.
//! Created: 2026-11-17
//! Architecture: Views over d06 fixture lists record "changed" and "cursor-changed" into one
//! NameLog. Programmatic scenarios need no display; click and key scenarios run in a d06
//! TreeScene on Xvfb so presses take GDK's path into the view's bin window.

use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::column_store::{
    ColumnModelFilter, ColumnModelSort, ColumnSortColumn, ColumnValue,
};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Records "changed:<selected rows>" and "cursor-changed:<cursor>" of a view.
fn record_view(view: &TreeView, log: &NameLog) {
    let sink = log.clone();
    view.get_selection().connect_changed(move |change| {
        let rows: Vec<String> = change.selected.iter().map(path_text).collect();
        sink.push(&format!("changed:{}", rows.join(",")));
    });
    let sink = log.clone();
    view.connect_cursor_changed(move |view| {
        sink.push(&format!(
            "cursor-changed:{}",
            cursor(view).unwrap_or_default()
        ));
    });
}

#[test]
fn single_mode_replaces_with_one_changed_and_ignores_a_reselect() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        let selection = view.get_selection();
        let log = NameLog::default();
        record_view(&view, &log);
        selection.select_path(&path("1")).unwrap();
        selection.select_path(&path("3")).unwrap();
        assert_eq!(take(&log), ["changed:1", "changed:3"]);
        selection.select_path(&path("3")).unwrap();
        assert!(
            log.names().is_empty(),
            "selecting the selected row is quiet"
        );
        selection.unselect_path(&path("1")).unwrap();
        assert!(
            log.names().is_empty(),
            "unselecting an unselected row is quiet"
        );
        assert!(selection.select_range(&path("0"), &path("2")).is_err());
        assert!(log.names().is_empty(), "single mode refuses ranges");
        selection.unselect_all().unwrap();
        assert_eq!(take(&log), ["changed:"]);
        selection.unselect_all().unwrap();
        assert!(log.names().is_empty(), "nothing to unselect, no changed");
    });
}

#[test]
fn multiple_mode_bulk_changes_emit_one_changed_each() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        let log = NameLog::default();
        record_view(&view, &log);
        selection.select_range(&path("3"), &path("1")).unwrap();
        assert_eq!(
            take(&log),
            ["changed:1,2,3"],
            "a reversed range is inclusive"
        );
        selection.select_all().unwrap();
        assert_eq!(take(&log), ["changed:0,1,2,3,4"]);
        selection.select_all().unwrap();
        assert!(log.names().is_empty(), "everything was already selected");
        selection.unselect_range(&path("0"), &path("1")).unwrap();
        assert_eq!(take(&log), ["changed:2,3,4"]);
        selection.unselect_all().unwrap();
        assert_eq!(take(&log), ["changed:"]);
        let mut visited = Vec::new();
        selection.select_path(&path("4")).unwrap();
        selection.select_path(&path("0")).unwrap();
        selection
            .selected_foreach(|_, row, _| visited.push(path_text(row)))
            .unwrap();
        assert_eq!(visited, ["0", "4"], "foreach walks in model order");
        assert!(
            selection.get_selected().is_err(),
            "get_selected is for single and browse modes"
        );
    });
}

#[test]
fn the_select_function_sees_the_current_state_and_vetoes_both_ways() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        let asked = Rc::new(RefCell::new(Vec::new()));
        let sink = asked.clone();
        selection.set_select_function(
            Some(Rc::new(move |_, _, row, currently_selected, data| {
                assert!(data.is_some(), "the user data reaches the function");
                sink.borrow_mut()
                    .push(format!("{}:{currently_selected}", path_text(row)));
                row.indices() != [2]
            })),
            Some(Rc::new(7_u8)),
        );
        let log = NameLog::default();
        record_view(&view, &log);
        selection.select_path(&path("2")).unwrap();
        assert!(log.names().is_empty(), "a vetoed select changes nothing");
        selection.select_path(&path("1")).unwrap();
        selection.unselect_path(&path("1")).unwrap();
        assert_eq!(take(&log), ["changed:1", "changed:"]);
        assert_eq!(asked.borrow().as_slice(), ["2:false", "1:false", "1:true"]);
        selection.set_select_function(None, None);
        selection.select_path(&path("2")).unwrap();
        selection.set_select_function(Some(Rc::new(|_, _, _, selected, _| !selected)), None);
        selection.unselect_path(&path("2")).unwrap();
        assert!(
            selection.path_is_selected(&path("2")).unwrap(),
            "the function vetoes the unselect too"
        );
    });
}

#[test]
fn leaving_multiple_mode_keeps_only_the_selected_anchor() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        selection.select_path(&path("0")).unwrap();
        selection.select_path(&path("3")).unwrap();
        let log = NameLog::default();
        record_view(&view, &log);
        let sink = log.clone();
        selection.connect_mode_changed(move |mode| sink.push(&format!("mode:{mode:?}")));
        selection.set_mode(ListSelectionMode::Single).unwrap();
        assert_eq!(
            take(&log),
            ["changed:", "changed:3", "mode:Single"],
            "unselect all, reselect the anchor, then notify::mode"
        );
        selection.set_mode(ListSelectionMode::Single).unwrap();
        assert!(log.names().is_empty(), "the same mode is quiet");
        selection.set_mode(ListSelectionMode::None).unwrap();
        assert_eq!(take(&log), ["changed:", "mode:None"]);
        selection.select_path(&path("1")).unwrap();
        assert!(log.names().is_empty(), "mode none selects nothing");
        assert_eq!(selection.count_selected_rows(), 0);
    });
}

#[test]
fn set_cursor_replaces_a_multiple_selection_with_one_changed() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        selection.select_range(&path("0"), &path("2")).unwrap();
        let log = NameLog::default();
        record_view(&view, &log);
        view.set_cursor(&path("4"), Some(&column), false).unwrap();
        assert_eq!(take(&log), ["changed:4", "cursor-changed:4"]);
        selection.set_mode(ListSelectionMode::Single).unwrap();
        take(&log);
        view.set_cursor(&path("4"), None, false).unwrap();
        assert_eq!(
            take(&log),
            ["cursor-changed:4"],
            "the cursor is reported even when the selection stays"
        );
    });
}

#[test]
fn deleting_the_cursor_row_moves_cursor_and_selection_to_the_next_row() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        view.set_cursor(&path("2"), Some(&column), false).unwrap();
        let log = NameLog::default();
        record_view(&view, &log);
        let mut doomed = iter_at(&store, "2");
        store.remove(&mut doomed).unwrap();
        let events = take(&log);
        assert_eq!(
            cursor(&view).as_deref(),
            Some("2"),
            "banana is the next row"
        );
        assert_eq!(selected(&view), ["2"]);
        assert_eq!(
            events
                .iter()
                .filter(|event| event.starts_with("cursor"))
                .count(),
            1,
            "{events:?}"
        );
        assert_eq!(
            events.last().map(String::as_str),
            Some("changed:2"),
            "{events:?}"
        );
        let mut last = iter_at(&store, "3");
        view.set_cursor(&path("3"), None, false).unwrap();
        take(&log);
        store.remove(&mut last).unwrap();
        assert_eq!(
            cursor(&view).as_deref(),
            Some("2"),
            "without a next row the previous one takes the cursor"
        );
        assert!(take(&log).contains(&"cursor-changed:2".to_owned()));
        store.clear().unwrap();
        assert_eq!(cursor(&view), None);
        assert!(selected(&view).is_empty());
    });
}

#[test]
fn a_changed_handler_that_unselects_nests_one_more_emission() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, _) = name_view(&store);
        let selection = view.get_selection();
        let log = NameLog::default();
        let (sink, inner) = (log.clone(), selection.clone());
        let depth = Rc::new(Cell::new(0));
        selection.connect_changed(move |change| {
            depth.set(depth.get() + 1);
            sink.push(&format!(
                "changed@{}:{}",
                depth.get(),
                change.selected.len()
            ));
            if !change.selected.is_empty() {
                inner.unselect_all().unwrap();
            }
            depth.set(depth.get() - 1);
        });
        let sink = log.clone();
        selection.connect_changed_after(move |change| {
            sink.push(&format!("after:{}", change.selected.len()));
        });
        selection.select_path(&path("1")).unwrap();
        assert_eq!(
            log.names(),
            ["changed@1:1", "changed@2:0", "after:0", "after:1"],
            "the nested emission runs to its end before the outer after-handler"
        );
        assert_eq!(selection.count_selected_rows(), 0);
    });
}

#[test]
fn selected_rows_of_proxy_views_are_proxy_paths() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let filter = ColumnModelFilter::new(&store, None).unwrap();
        filter.set_visible_column(FLAG_COLUMN).unwrap();
        let sort = ColumnModelSort::new_with_model(&filter).unwrap();
        sort.set_sort_column_id(
            ColumnSortColumn::Column(NAME_COLUMN),
            TreeSortOrder::Ascending,
        )
        .unwrap();
        assert_eq!(top_names(&sort), ["apple", "cherry", "elderberry"]);
        let (view, _) = name_view(&sort);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        selection.select_path(&path("0")).unwrap();
        selection.select_path(&path("2")).unwrap();
        let (model, rows) = selection.get_selected_rows().unwrap();
        assert!(model.expect("the view model").same_model(&sort));
        assert_eq!(rows, [path("0"), path("2")]);
        let children: Vec<String> = rows
            .iter()
            .map(|row| {
                let filtered = sort.convert_path_to_child_path(row).unwrap().unwrap();
                let child = filter
                    .convert_path_to_child_path(&filtered)
                    .unwrap()
                    .unwrap();
                path_text(&child)
            })
            .collect();
        assert_eq!(children, ["1", "2"], "apple and elderberry in the store");
        let log = NameLog::default();
        record_view(&view, &log);
        let apple = iter_at(&store, "1");
        store
            .set_value(&apple, FLAG_COLUMN, ColumnValue::Bool(false))
            .unwrap();
        assert_eq!(selected(&view), ["1"], "hiding a selected row unselects it");
        assert_eq!(take(&log), ["changed:1"]);
    });
}

#[test]
fn plain_control_and_shift_clicks_select_like_gtk() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "b", "c", "d", "e", "f"]);
        let (view, column) = name_view(&store);
        view.get_selection()
            .set_mode(ListSelectionMode::Multiple)
            .unwrap();
        let tree = TreeScene::open(&view);
        let log = NameLog::default();
        record_view(&view, &log);
        tree.click_row("1", &column, &[]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["1"]));
        assert_eq!(take(&log), ["changed:1", "cursor-changed:1"]);
        assert!(view.widget().has_focus(), "a press focuses the view");
        tree.click_row("3", &column, &["ctrl"]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["1", "3"]));
        assert_eq!(
            take(&log),
            ["cursor-changed:3", "changed:1,3"],
            "Control moves the cursor, then toggles the row"
        );
        tree.click_row("5", &column, &["shift"]);
        assert!(
            tree.scene
                .settle_until(|| selected(&view) == ["3", "4", "5"])
        );
        assert_eq!(take(&log), ["cursor-changed:5", "changed:3,4,5"]);
        tree.click_row("4", &column, &["ctrl"]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["3", "5"]));
        tree.click_row("0", &column, &[]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["0"]));
        assert_eq!(cursor(&view).as_deref(), Some("0"));
        tree.scene.settle_for(INPUT_SETTLE);
    });
}

#[test]
fn arrow_keys_move_the_cursor_and_extend_or_keep_the_selection() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "b", "c", "d", "e"]);
        let (view, column) = name_view(&store);
        view.get_selection()
            .set_mode(ListSelectionMode::Multiple)
            .unwrap();
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("1"), Some(&column), false).unwrap();
        tree.focus_view();
        let log = NameLog::default();
        record_view(&view, &log);
        tree.scene.key("Down");
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("2"))
        );
        assert_eq!(take(&log), ["changed:2", "cursor-changed:2"]);
        tree.scene.key("shift+Down");
        assert!(tree.scene.settle_until(|| selected(&view) == ["2", "3"]));
        assert_eq!(take(&log), ["changed:2,3", "cursor-changed:3"]);
        tree.scene.key("ctrl+Down");
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("4"))
        );
        assert_eq!(
            take(&log),
            ["cursor-changed:4"],
            "Control moves the cursor without selecting"
        );
        tree.scene.key("ctrl+space");
        assert!(
            tree.scene
                .settle_until(|| selected(&view) == ["2", "3", "4"])
        );
        tree.scene.key("ctrl+space");
        assert!(tree.scene.settle_until(|| selected(&view) == ["2", "3"]));
        tree.scene.key("ctrl+a");
        assert!(tree.scene.settle_until(|| selected(&view).len() == 5));
        tree.scene.settle_for(INPUT_SETTLE);
    });
}

#[test]
fn browse_mode_keeps_its_row_and_none_mode_ignores_clicks() {
    on_scenario_stack(|| {
        let store = named_list(&["a", "b", "c"]);
        let (view, column) = name_view(&store);
        let selection = view.get_selection();
        selection.set_mode(ListSelectionMode::Browse).unwrap();
        let tree = TreeScene::open(&view);
        let log = NameLog::default();
        record_view(&view, &log);
        tree.click_row("1", &column, &[]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["1"]));
        tree.scene.settle_for(INPUT_SETTLE);
        take(&log);
        tree.click_row("1", &column, &["ctrl"]);
        // Wait for the ctrl-click itself (it moves the cursor onto row 1 again) rather than a
        // fixed period, so a late click under load cannot leak into the None-mode log below.
        assert!(
            tree.scene
                .settle_until(|| log.names().contains(&"cursor-changed:1".to_owned()))
        );
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(
            selected(&view),
            ["1"],
            "browse mode cannot unselect by toggling"
        );
        selection.set_mode(ListSelectionMode::None).unwrap();
        take(&log);
        tree.click_row("2", &column, &[]);
        assert!(
            tree.scene
                .settle_until(|| cursor(&view).as_deref() == Some("2"))
        );
        tree.scene.settle_for(INPUT_SETTLE);
        assert!(selected(&view).is_empty());
        assert_eq!(take(&log), ["cursor-changed:2"], "the cursor still moves");
    });
}
