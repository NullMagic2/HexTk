//! Module: hex_toolkit.tests.verify_smoke.s06.tree_view
//! Purpose: Smoke TreeView, TreeViewColumn and TreeSelection.
//! Created: 2026-11-16
//! Architecture: Views run on column stores of fruit names; property notifications come from
//! the view's property-changed signal and the column's changed signal. Geometry, the bin
//! window and column clicks run on an Xvfb toplevel with the fixture text services.

use crate::fixture::{NameLog, NativeFixture, bind_text_services, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::cell_renderer::{CellRenderContext, CellRenderer, CellRendererText};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnTreeStore, ColumnType, ColumnValue,
};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::{
    TreeView, TreeViewDropPosition, TreeViewError, TreeViewGridLines, TreeViewProperty,
    TreeViewValue,
};
use hex_toolkit::tree_view_column::{
    TreeColumnProperty, TreeColumnSizing, TreeColumnValue, TreeViewColumn,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{ListSelectionMode, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NAME_COLUMN: usize = 0;
const FRUITS: [&str; 4] = ["apple", "banana", "cherry", "date"];
const LEVEL_INDENTATION: u32 = 12;
const COLUMN_WIDTH: i32 = 80;
const COLUMN_MIN_WIDTH: i32 = 20;
const COLUMN_MAX_WIDTH: i32 = 200;
const COLUMN_SPACING: i32 = 4;
const SORT_COLUMN: i32 = 0;
const DRAG_TARGET: &str = "smoke/row";
const PRIMARY_BUTTON_MASK: u32 = 1 << 8;
const SCROLL_UPPER: f64 = 500.0;
const SCROLL_PAGE: f64 = 50.0;
const WINDOW_SIZE: (i32, i32) = (240, 200);

fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

fn path(text: &str) -> TreePath {
    TreePath::from_string(text).unwrap()
}

fn renderer() -> CellRenderer {
    CellRendererText::new().renderer()
}

fn fruit_list() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for fruit in FRUITS {
        store
            .insert_with_values(-1, &[(NAME_COLUMN, text(fruit))])
            .unwrap();
    }
    store
}

/// Parents "a" (children a0 and a1, a1 with child a1x) and "b".
fn fruit_tree() -> ColumnTreeStore {
    let store = ColumnTreeStore::new(&[ColumnType::String]).unwrap();
    let row = |parent: Option<&ColumnIter>, name: &str| {
        store
            .insert_with_values(parent, -1, &[(NAME_COLUMN, text(name))])
            .unwrap()
    };
    let a = row(None, "a");
    row(Some(&a), "a0");
    let a1 = row(Some(&a), "a1");
    row(Some(&a1), "a1x");
    row(None, "b");
    store
}

fn view_log(view: &TreeView) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    view.connect_property_changed(move |change| sink.push(&format!("{:?}", change.property)));
    log
}

fn column_log(column: &TreeViewColumn) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    column.connect_changed(move |property| sink.push(&format!("{property:?}")));
    log
}

fn name_column(title: &str) -> (TreeViewColumn, CellRenderer) {
    let cell = renderer();
    let column =
        TreeViewColumn::new_with_attributes(title, &cell, &[("text", NAME_COLUMN)]).unwrap();
    (column, cell)
}

#[test]
fn tree_view_defaults_and_property_round_trips() {
    on_scenario_stack(|| {
        let view = TreeView::new().unwrap();
        assert!(view.get_model().is_none());
        assert_eq!(view.get_n_columns(), 0);
        assert!(view.get_columns().is_empty() && view.get_column(0).is_none());
        assert!(!view.get_activate_on_single_click());
        assert_eq!(view.get_grid_lines(), TreeViewGridLines::None);
        assert!(view.get_enable_search() && !view.get_enable_tree_lines());
        assert!(view.get_expander_column().is_none());
        assert!(!view.get_fixed_height_mode() && !view.get_ubuntu_almost_fixed_height_mode());
        assert!(view.get_headers_clickable() && view.get_headers_visible());
        assert!(!view.get_hover_expand() && !view.get_hover_selection());
        assert_eq!(view.get_level_indentation(), 0);
        assert!(!view.get_reorderable() && !view.get_rubber_banding() && !view.get_rules_hint());
        assert!(!view.is_rubber_banding_active());
        assert_eq!(view.get_search_column(), -1);
        assert!(view.get_show_expanders());
        assert_eq!(view.get_tooltip_column(), -1);
        assert!(view.get_search_entry().is_none());
        assert!(view.get_row_separator_func().is_none());
        assert!(
            view.get_bin_window().is_none(),
            "no bin window before realize"
        );
        assert!(view.get_selection().get_tree_view().is_some());
        assert_eq!(&*view.widget().get_name(), "GtkTreeView");

        let store = fruit_list();
        let (column, _) = name_column("Name");
        view.append_column(&column).unwrap();
        assert!(
            view.set_fixed_height_mode(true).is_err(),
            "fixed height mode needs fixed-size columns"
        );
        column.set_sizing(TreeColumnSizing::Fixed).unwrap();
        let log = view_log(&view);
        for _ in 0..2 {
            view.set_activate_on_single_click(true);
            view.set_headers_visible(false).unwrap();
            view.set_show_expanders(false).unwrap();
            view.set_enable_search(false);
            view.set_search_column(0).unwrap();
            view.set_grid_lines(TreeViewGridLines::Both).unwrap();
            view.set_enable_tree_lines(true).unwrap();
            view.set_fixed_height_mode(true).unwrap();
            view.set_hover_selection(true);
            view.set_hover_expand(true);
            view.set_rules_hint(true).unwrap();
            view.set_rubber_banding(true);
            view.set_reorderable(true).unwrap();
            view.set_tooltip_column(0).unwrap();
            view.set_model(Some(store.model())).unwrap();
            view.set_expander_column(Some(&column)).unwrap();
        }
        assert!(view.get_activate_on_single_click() && !view.get_headers_visible());
        assert!(!view.get_show_expanders() && !view.get_enable_search());
        assert_eq!(view.get_search_column(), 0);
        assert_eq!(view.get_grid_lines(), TreeViewGridLines::Both);
        assert!(view.get_enable_tree_lines() && view.get_fixed_height_mode());
        assert!(view.get_hover_selection() && view.get_hover_expand());
        assert!(view.get_rules_hint() && view.get_rubber_banding() && view.get_reorderable());
        assert_eq!(view.get_tooltip_column(), 0);
        assert!(view.get_model().unwrap().same_model(store.model()));
        assert!(
            view.get_expander_column().is_none(),
            "a list model has no expander column"
        );
        for property in [
            TreeViewProperty::ActivateOnSingleClick,
            TreeViewProperty::HeadersVisible,
            TreeViewProperty::ShowExpanders,
            TreeViewProperty::EnableSearch,
            TreeViewProperty::SearchColumn,
            TreeViewProperty::GridLines,
            TreeViewProperty::EnableTreeLines,
            TreeViewProperty::FixedHeightMode,
            TreeViewProperty::HoverSelection,
            TreeViewProperty::HoverExpand,
            TreeViewProperty::RulesHint,
            TreeViewProperty::RubberBanding,
            TreeViewProperty::Reorderable,
            TreeViewProperty::TooltipColumn,
            TreeViewProperty::Model,
            TreeViewProperty::ExpanderColumn,
        ] {
            assert_eq!(log.count(&format!("{property:?}")), 1, "{property:?}");
        }

        view.set_level_indentation(LEVEL_INDENTATION).unwrap();
        assert_eq!(view.get_level_indentation(), LEVEL_INDENTATION);
        view.set_ubuntu_almost_fixed_height_mode(true).unwrap();
        assert!(view.get_ubuntu_almost_fixed_height_mode());
        view.set_headers_clickable(false).unwrap();
        assert!(!view.get_headers_clickable() && !column.get_clickable());
        assert!(
            view.set_search_column(-2).is_err(),
            "search columns start at -1"
        );
        assert_eq!(view.get_search_column(), 0);
        assert!(matches!(
            view.get_property(TreeViewProperty::LevelIndentation),
            TreeViewValue::I32(value) if value == LEVEL_INDENTATION as i32
        ));
        view.set_property(TreeViewProperty::RulesHint, TreeViewValue::Bool(false))
            .unwrap();
        assert!(!view.get_rules_hint());
        assert!(
            view.set_property(TreeViewProperty::RulesHint, TreeViewValue::I32(1))
                .is_err()
        );
        let horizontal =
            Adjustment::new(0.0, 0.0, SCROLL_UPPER, 1.0, SCROLL_PAGE, SCROLL_PAGE).unwrap();
        view.set_hadjustment(Some(horizontal.clone())).unwrap();
        assert!(view.get_hadjustment().same_owner(&horizontal));
        view.set_vadjustment(None).unwrap();
        let _ = view.get_vadjustment();
        view.set_model(None).unwrap();
        assert!(view.get_model().is_none());
        view.widget().destroy();
        let _ = (
            view.get_model(),
            view.get_n_columns(),
            view.get_search_column(),
        );
    });
}

#[test]
fn tree_view_columns_rows_cursor_and_callbacks() {
    on_scenario_stack(|| {
        let store = fruit_tree();
        let view = TreeView::new_with_model(store.model()).unwrap();
        assert!(view.get_model().unwrap().same_model(store.model()));
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        view.connect_columns_changed(move |_| counter.set(counter.get() + 1));
        let (name, cell) = name_column("Name");
        let (other, _) = name_column("Other");
        assert_eq!(view.append_column(&name).unwrap(), 1);
        assert_eq!(view.insert_column(&other, 0).unwrap(), 2);
        assert!(TreeView::same_column(&view.get_column(0).unwrap(), &other));
        assert!(matches!(
            view.append_column(&other),
            Err(TreeViewError::AlreadyAttached)
        ));
        assert!(name.get_tree_view().is_some());
        view.move_column_after(&other, Some(&name)).unwrap();
        assert!(TreeView::same_column(&view.get_column(1).unwrap(), &other));
        view.move_column_after(&other, None).unwrap();
        assert!(TreeView::same_column(&view.get_column(0).unwrap(), &other));
        assert_eq!(
            view.insert_column_with_attributes(-1, "Third", &renderer(), &[("text", 0)])
                .unwrap(),
            3
        );
        let calls = Rc::new(Cell::new(0));
        let counter = calls.clone();
        assert_eq!(
            view.insert_column_with_data_func(
                -1,
                "Fourth",
                &renderer(),
                Some(Rc::new(move |_, _, _, _| counter.set(counter.get() + 1))),
            )
            .unwrap(),
            4
        );
        assert_eq!(view.remove_column(&other).unwrap(), 3);
        assert!(other.get_tree_view().is_none());
        assert!(view.remove_column(&other).is_err());
        assert!(
            changes.get() >= 5,
            "every column edit emits columns-changed"
        );
        view.columns_autosize().unwrap();

        let expanded = Rc::new(RefCell::new(Vec::new()));
        let sink = expanded.clone();
        view.connect_row_expanded(move |event| sink.borrow_mut().push(event.path.clone()));
        assert!(!view.row_expanded(&path("0")).unwrap());
        assert!(view.expand_row(&path("0"), false).unwrap());
        assert!(view.row_expanded(&path("0")).unwrap());
        assert!(!view.row_expanded(&path("0:1")).unwrap(), "open_all false");
        assert_eq!(expanded.borrow().as_slice(), &[path("0")]);
        assert!(
            !view.expand_row(&path("1"), false).unwrap(),
            "a leaf does not expand"
        );
        assert!(view.collapse_row(&path("0")).unwrap());
        assert!(!view.collapse_row(&path("0")).unwrap());
        view.expand_to_path(&path("0:1:0")).unwrap();
        assert!(view.row_expanded(&path("0:1")).unwrap());
        let mut mapped = Vec::new();
        assert_eq!(
            view.map_expanded_rows(|_, row| mapped.push(row.clone()))
                .unwrap(),
            2
        );
        assert_eq!(mapped, [path("0"), path("0:1")]);
        view.collapse_all().unwrap();
        assert!(!view.row_expanded(&path("0")).unwrap());
        view.expand_all().unwrap();
        assert!(view.row_expanded(&path("0:1")).unwrap());
        assert!(view.expand_row(&path("9"), false).is_err());

        let cursor_changes = Rc::new(Cell::new(0));
        let counter = cursor_changes.clone();
        view.connect_cursor_changed(move |_| counter.set(counter.get() + 1));
        assert_eq!(view.get_cursor().unwrap().0, None);
        view.set_cursor(&path("1"), Some(&name), false).unwrap();
        let (cursor, focus) = view.get_cursor().unwrap();
        assert_eq!(cursor, Some(path("1")));
        assert!(TreeView::same_column(&focus.expect("focus column"), &name));
        assert!(cursor_changes.get() >= 1);
        view.set_cursor_on_cell(&path("0"), Some(&name), Some(&cell), false)
            .unwrap();
        assert_eq!(view.get_cursor().unwrap().0, Some(path("0")));
        let activated = Rc::new(Cell::new(0));
        let counter = activated.clone();
        view.connect_row_activated(move |_| counter.set(counter.get() + 1));
        view.row_activated(&path("1"), Some(&name)).unwrap();
        assert_eq!(activated.get(), 1);

        view.set_row_separator_func(Some(Rc::new(|_: &ColumnModel, _: &ColumnIter| false)))
            .unwrap();
        assert!(view.get_row_separator_func().is_some());
        view.set_row_separator_func(None).unwrap();
        fn exact(
            model: &ColumnModel,
            column: usize,
            key: &str,
            iter: &ColumnIter,
            _: Option<&dyn std::any::Any>,
        ) -> bool {
            !matches!(model.get_value(iter, column), Ok(ColumnValue::String(Some(value))) if value == key)
        }
        let data: Rc<dyn std::any::Any> = Rc::new(0_u8);
        view.set_search_equal_func(exact, Some(data), None);
        let equal = view.get_search_equal_func();
        let mut first = ColumnIter::invalid();
        assert!(store.model().get_iter(&mut first, &path("0")).unwrap());
        assert!(
            !equal(store.model(), NAME_COLUMN, "a", &first, None),
            "a matches row a"
        );
        assert!(view.get_search_position_func().is_default());
        view.set_search_position_func(None);
        let entry = hex_toolkit::entry::Entry::new("").unwrap();
        view.set_search_entry(Some(&entry));
        assert!(view.get_search_entry().is_some());
        view.set_search_entry(None);
        assert!(view.get_search_entry().is_none());

        assert!(
            view.set_tooltip_row(&Tooltip::new(), &path("0")).is_err(),
            "tooltip areas need an allocation"
        );
        let entries = [SelectionTargetEntry::new(
            DRAG_TARGET,
            SelectionTargetFlags::new(SelectionTargetFlags::SAME_WIDGET).unwrap(),
            0,
        )
        .unwrap()];
        let actions = GdkDragActions::new([GdkDragAction::Move]);
        view.enable_model_drag_source(PRIMARY_BUTTON_MASK, &entries, actions)
            .unwrap();
        view.enable_model_drag_dest(&entries, actions).unwrap();
        assert!(!view.get_reorderable());
        view.set_drag_dest_row(Some(&path("1")), TreeViewDropPosition::After)
            .unwrap();
        assert_eq!(
            view.get_drag_dest_row().unwrap(),
            (Some(path("1")), TreeViewDropPosition::After)
        );
        view.set_drag_dest_row(None, TreeViewDropPosition::Before)
            .unwrap();
        assert_eq!(view.get_drag_dest_row().unwrap().0, None);
        view.unset_rows_drag_source().unwrap();
        view.unset_rows_drag_dest().unwrap();
        view.set_destroy_count_func(Some(Rc::new(|_, _, _| {})));
        view.set_destroy_count_func(None);
        view.set_column_drag_function(Some(Rc::new(|_| true)));
        view.set_column_drag_function(None);
        view.widget().destroy();
        let _ = (view.get_model(), view.get_n_columns());
    });
}

#[test]
fn tree_view_geometry_and_column_clicks_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window: Window = fixture.window();
        bind_text_services(&window.widget());
        let store = fruit_list();
        let view = TreeView::new_with_model(store.model()).unwrap();
        let (column, cell) = name_column("Name");
        column.set_clickable(true);
        view.append_column(&column).unwrap();
        view.widget().show().unwrap();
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
        // gtk_tree_view_size_allocate laid the rows out: GTK's validate_row height for the
        // text cells and the tallest header button.
        let context = CellRenderContext::for_widget(&view.widget()).unwrap();
        let layout = view
            .allocation()
            .expect("the widget allocation laid out the rows");
        let mut first_row = ColumnIter::invalid();
        assert!(store.model().get_iter(&mut first_row, &path("0")).unwrap());
        column
            .cell_set_cell_data(store.model(), &first_row, false, false)
            .unwrap();
        let style = |name: &str| match view.widget().style_get_property(name).unwrap() {
            hex_toolkit::style_values::StyleValue::Number(value) => value as i32,
            other => panic!("{name}: {other:?}"),
        };
        let vertical = style("vertical-separator");
        let expander = style("expander-size") + style("horizontal-separator") / 2;
        let cell_height = column.cell_get_size(&context).unwrap().1 as i32;
        let row_height = (cell_height + vertical).max(expander);
        assert_eq!(layout.row_height as i32, row_height);
        let (button, _) = column.get_button().widget().get_preferred_size().unwrap();
        assert_eq!(layout.header_height as i32, button.height);
        assert_eq!(
            layout.content_height as i32,
            row_height * FRUITS.len() as i32
        );
        let bin = view.get_bin_window().expect("realized bin window");
        assert!(!bin.is_destroyed());

        let (bx, by) = view.convert_tree_to_bin_window_coords(1, 2).unwrap();
        assert_eq!(
            view.convert_bin_window_to_tree_coords(bx, by).unwrap(),
            (1, 2)
        );
        let (wx, wy) = view.convert_tree_to_widget_coords(1, 2).unwrap();
        assert_eq!(view.convert_widget_to_tree_coords(wx, wy).unwrap(), (1, 2));
        let (cx, cy) = view.convert_widget_to_bin_window_coords(wx, wy).unwrap();
        assert_eq!((cx, cy), (bx, by));
        assert_eq!(
            view.convert_bin_window_to_widget_coords(bx, by).unwrap(),
            (wx, wy)
        );
        let visible = view.get_visible_rect().unwrap();
        assert!(visible.width > 0 && visible.height > 0);
        let (first, last) = view.get_visible_range().unwrap().expect("visible rows");
        assert_eq!(first, path("0"));
        assert!(last.indices()[0] >= 0);

        let area = view.get_cell_area(Some(&path("0")), Some(&column)).unwrap();
        let background = view
            .get_background_area(Some(&path("0")), Some(&column))
            .unwrap();
        assert_eq!((background.y, background.height), (0, row_height));
        assert_eq!((area.y, area.height), (vertical / 2, row_height - vertical));
        let empty = view.get_cell_area(None, None).unwrap();
        assert_eq!((empty.width, empty.height), (0, 0));
        let (hit_path, hit_column, _, _) = view
            .get_path_at_pos(i64::from(background.x + 1), i64::from(background.y + 1))
            .unwrap()
            .expect("a row at the first cell");
        assert_eq!(hit_path, path("0"));
        assert!(TreeView::same_column(&hit_column, &column));
        let (blank, _) = view
            .is_blank_at_pos(i64::from(background.x + 1), i64::from(background.y + 1))
            .unwrap();
        let _ = blank;
        assert!(
            view.get_path_at_pos(-1, -1).unwrap().is_none(),
            "nothing outside the bin window"
        );
        let _ = view.get_dest_row_at_pos(i64::from(background.x + 1), i64::from(background.y + 1));
        let _ = view.get_tooltip_context(1, 1, false).unwrap();
        let tooltip = Tooltip::new();
        view.set_tooltip_row(&tooltip, &path("0")).unwrap();
        assert!(tooltip.tip_area().is_some());
        view.set_tooltip_cell(&tooltip, Some(&path("1")), Some(&column), None)
            .unwrap();
        view.scroll_to_point(0, 0).unwrap();
        view.scroll_to_cell(Some(&path("3")), Some(&column), Some((0.5, 0.5)))
            .unwrap();

        assert_eq!(
            column.get_width(),
            view.widget().allocation().width,
            "the only column takes the spare width"
        );
        assert_eq!(column.get_x_offset(), 0);
        let mut first = ColumnIter::invalid();
        assert!(store.model().get_iter(&mut first, &path("0")).unwrap());
        column
            .cell_set_cell_data(store.model(), &first, false, false)
            .unwrap();
        let cell_bounds = PixelRect::new(
            i64::from(area.x),
            i64::from(area.y),
            area.width as u32,
            area.height as u32,
        )
        .unwrap();
        column.allocate(&context, cell_bounds).unwrap();
        let (offset, width) = column.cell_get_position(&cell).unwrap().expect("own cell");
        assert!(offset >= 0 && width > 0);
        assert!(column.cell_get_position(&renderer()).unwrap().is_none());
        let clicks = Rc::new(Cell::new(0));
        let counter = clicks.clone();
        column.connect_clicked(move |_| counter.set(counter.get() + 1));
        column.clicked().unwrap();
        assert_eq!(clicks.get(), 1);

        window.widget().destroy();
        assert!(view.get_bin_window().is_none());
    });
}

#[test]
fn tree_selection_modes_paths_ranges_and_functions() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let view = TreeView::new_with_model(store.model()).unwrap();
        let selection = view.get_selection();
        assert_eq!(selection.get_mode(), ListSelectionMode::Single);
        assert_eq!(selection.count_selected_rows(), 0);
        assert!(selection.get_selected().unwrap().is_none());
        assert!(selection.get_select_function().is_none() && selection.get_user_data().is_none());
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        selection.connect_changed(move |_| counter.set(counter.get() + 1));

        selection.select_path(&path("1")).unwrap();
        assert!(selection.path_is_selected(&path("1")).unwrap());
        let (_, iter) = selection.get_selected().unwrap().expect("selected row");
        assert!(selection.iter_is_selected(&iter));
        selection.select_path(&path("2")).unwrap();
        assert_eq!(
            selection.count_selected_rows(),
            1,
            "single mode keeps one row"
        );
        assert!(changes.get() >= 2);
        selection.unselect_iter(&iter).unwrap();
        selection.unselect_path(&path("2")).unwrap();
        assert_eq!(selection.count_selected_rows(), 0);
        selection.select_iter(&iter).unwrap();
        assert!(selection.iter_is_selected(&iter));

        selection.set_mode(ListSelectionMode::Multiple).unwrap();
        assert_eq!(selection.get_mode(), ListSelectionMode::Multiple);
        selection.select_all().unwrap();
        assert_eq!(selection.count_selected_rows(), FRUITS.len());
        assert!(matches!(
            selection.get_selected(),
            Err(TreeViewError::MultipleRequired) | Err(_)
        ));
        selection.unselect_range(&path("1"), &path("2")).unwrap();
        let (_, rows) = selection.get_selected_rows().unwrap();
        assert_eq!(rows, [path("0"), path("3")]);
        selection.unselect_all().unwrap();
        selection.select_range(&path("0"), &path("2")).unwrap();
        let mut visited = Vec::new();
        selection
            .selected_foreach(|_, row, _| visited.push(row.clone()))
            .unwrap();
        assert_eq!(visited, [path("0"), path("1"), path("2")]);
        selection.unselect_all().unwrap();

        let data: Rc<dyn std::any::Any> = Rc::new(1_u8);
        selection.set_select_function(
            Some(Rc::new(|_, _, row, _, _| row.indices() != [0])),
            Some(data),
        );
        assert!(selection.get_select_function().is_some());
        assert!(selection.get_user_data().is_some());
        selection.select_path(&path("0")).unwrap();
        assert!(
            !selection.path_is_selected(&path("0")).unwrap(),
            "the function vetoes"
        );
        selection.select_path(&path("3")).unwrap();
        assert!(selection.path_is_selected(&path("3")).unwrap());
        selection.set_select_function(None, None);

        selection.set_mode(ListSelectionMode::None).unwrap();
        assert_eq!(
            selection.count_selected_rows(),
            0,
            "mode None clears the selection"
        );
        selection.select_path(&path("1")).unwrap();
        assert_eq!(selection.count_selected_rows(), 0);
        view.widget().destroy();
        let _ = (selection.get_mode(), selection.count_selected_rows());
    });
}

#[test]
fn tree_view_column_defaults_round_trips_and_notify() {
    let column = TreeViewColumn::new().unwrap();
    assert_eq!(column.get_alignment(), 0.0);
    assert!(!column.get_clickable() && !column.get_expand());
    assert_eq!(column.get_fixed_width(), -1);
    assert_eq!((column.get_min_width(), column.get_max_width()), (-1, -1));
    assert!(!column.get_reorderable() && !column.get_resizable());
    assert_eq!(column.get_sizing(), TreeColumnSizing::GrowOnly);
    assert_eq!(column.get_sort_column_id(), -1);
    assert!(!column.get_sort_indicator());
    assert_eq!(column.get_sort_order(), TreeSortOrder::Ascending);
    assert_eq!(column.get_spacing(), 0);
    assert_eq!(column.get_title(), "");
    assert!(column.get_visible());
    assert!(column.get_widget().is_none() && column.get_tree_view().is_none());
    assert_eq!((column.get_width(), column.get_x_offset()), (0, 0));
    let _ = column.get_button();

    let log = column_log(&column);
    for _ in 0..2 {
        column.set_alignment(1.0).unwrap();
        column.set_clickable(true);
        column.set_expand(true);
        column.set_fixed_width(COLUMN_WIDTH).unwrap();
        column.set_min_width(COLUMN_MIN_WIDTH).unwrap();
        column.set_max_width(COLUMN_MAX_WIDTH).unwrap();
        column.set_reorderable(true);
        column.set_sizing(TreeColumnSizing::Fixed).unwrap();
        column.set_resizable(true);
        column.set_sort_column_id(SORT_COLUMN).unwrap();
        column.set_sort_indicator(true);
        column.set_sort_order(TreeSortOrder::Descending);
        column.set_spacing(COLUMN_SPACING).unwrap();
        column.set_visible(false);
        column.set_title("Title").unwrap();
    }
    assert_eq!(column.get_alignment(), 1.0);
    assert!(column.get_clickable() && column.get_expand() && column.get_reorderable());
    assert_eq!(column.get_fixed_width(), COLUMN_WIDTH);
    assert_eq!(column.get_min_width(), COLUMN_MIN_WIDTH);
    assert_eq!(column.get_max_width(), COLUMN_MAX_WIDTH);
    assert_eq!(column.get_sizing(), TreeColumnSizing::Fixed);
    assert!(column.get_resizable());
    assert_eq!(column.get_sort_column_id(), SORT_COLUMN);
    assert!(column.get_sort_indicator());
    assert_eq!(column.get_sort_order(), TreeSortOrder::Descending);
    assert_eq!(column.get_spacing(), COLUMN_SPACING);
    assert!(!column.get_visible());
    assert_eq!(column.get_title(), "Title");
    for property in [
        TreeColumnProperty::Alignment,
        TreeColumnProperty::Expand,
        TreeColumnProperty::FixedWidth,
        TreeColumnProperty::MinWidth,
        TreeColumnProperty::MaxWidth,
        TreeColumnProperty::Reorderable,
        TreeColumnProperty::Sizing,
        TreeColumnProperty::Resizable,
        TreeColumnProperty::SortColumnId,
        TreeColumnProperty::SortIndicator,
        TreeColumnProperty::SortOrder,
        TreeColumnProperty::Spacing,
        TreeColumnProperty::Visible,
    ] {
        assert_eq!(log.count(&format!("{property:?}")), 1, "{property:?}");
    }
    assert_eq!(log.count("Title"), 2, "GTK notifies title on every set");

    assert!(column.set_alignment(f32::NAN).is_err());
    column.set_alignment(-3.0).unwrap();
    assert_eq!(column.get_alignment(), 0.0, "alignment clamps into [0, 1]");
    assert!(column.set_spacing(-1).is_err());
    column.set_min_width(COLUMN_MAX_WIDTH + 1).unwrap();
    assert_eq!(
        column.get_max_width(),
        COLUMN_MAX_WIDTH + 1,
        "max follows a larger min"
    );
    column.set_min_width(-1).unwrap();
    column.set_max_width(-1).unwrap();
    assert_eq!((column.get_min_width(), column.get_max_width()), (-1, -1));
    column.set_sizing(TreeColumnSizing::Autosize).unwrap();
    assert!(!column.get_resizable(), "autosize turns resizing off");

    let header = OwnedWidget::new(Label::new("Header"));
    log.clear();
    column.set_widget(Some(&header));
    assert!(column.get_widget().unwrap().shares_object_with(&header));
    assert_eq!(log.count("Widget"), 1);
    column.set_widget(None);
    assert!(column.get_widget().is_none());
    assert!(matches!(
        column.get_property(TreeColumnProperty::Spacing),
        TreeColumnValue::I32(value) if value == COLUMN_SPACING
    ));
    column
        .set_property(TreeColumnProperty::Spacing, TreeColumnValue::I32(0))
        .unwrap();
    assert_eq!(column.get_spacing(), 0);
    assert!(
        column
            .set_property(TreeColumnProperty::Spacing, TreeColumnValue::Bool(true))
            .is_err()
    );
}

#[test]
fn tree_view_column_cells_attributes_and_areas() {
    let area = CellAreaBox::new().unwrap().area();
    let with_area = TreeViewColumn::new_with_cell_area(&area).unwrap();
    assert!(matches!(
        with_area.get_property(TreeColumnProperty::CellArea),
        TreeColumnValue::CellArea(_)
    ));
    let _ = with_area.get_cell_area();
    let layout_column =
        TreeViewColumn::new_with_area(CellAreaBox::new().unwrap().area().layout()).unwrap();
    let _ = layout_column.layout();

    let (column, cell) = name_column("Cells");
    assert_eq!(column.get_title(), "Cells");
    let second = renderer();
    column.pack_end(&second, false).unwrap();
    column.add_attribute(&second, "text", NAME_COLUMN).unwrap();
    column.clear_attributes(&second).unwrap();
    column
        .set_attributes(&second, &[("text", NAME_COLUMN)])
        .unwrap();
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    column
        .set_cell_data_func(
            &second,
            Some(Rc::new(move |_, _, _, _| counter.set(counter.get() + 1))),
        )
        .unwrap();
    let store = fruit_list();
    let mut iter = ColumnIter::invalid();
    assert!(store.model().get_iter(&mut iter, &path("0")).unwrap());
    column
        .cell_set_cell_data(store.model(), &iter, false, false)
        .unwrap();
    assert_eq!(calls.get(), 1, "the data function runs for the row");
    assert!(column.cell_is_visible());
    column.focus_cell(&cell).unwrap();
    assert!(
        column.focus_cell(&renderer()).is_err(),
        "a foreign cell cannot focus"
    );
    column.queue_resize().unwrap();
    column.clear().unwrap();
    assert!(
        !column.cell_is_visible(),
        "a cleared column has no visible cell"
    );
    assert!(column.focus_cell(&cell).is_err());
}
