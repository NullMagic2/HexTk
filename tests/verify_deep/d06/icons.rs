//! Module: hex_toolkit.tests.verify_deep.d06.icons
//! Purpose: Verify IconView selection modes, activation, layout properties, hit testing,
//! model swaps and reorderable drag setup.
//! Created: 2026-11-17
//! Architecture: Icon views show the name column of d06 fixture lists as item text. State
//! scenarios run without a display; geometry and real clicks run on an Xvfb d01 Scene.

use crate::deep_d01_harness::Scene;
use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, bind_text_services, on_scenario_stack};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::flow_box::FlowBoxMovementStep;
use hex_toolkit::icon_view::{IconView, IconViewAction, IconViewProperty, IconViewValue};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;

/// Item width and column count of the grid scenarios.
const ITEM_WIDTH: i32 = 60;
const GRID_COLUMNS: i32 = 2;

fn icon_view(names: &[&str]) -> IconView {
    let store = named_list(names);
    let view = IconView::new_with_model(&store).unwrap();
    view.set_text_column(NAME_COLUMN as i32).unwrap();
    view
}

fn record_icons(view: &IconView, log: &NameLog) {
    let sink = log.clone();
    view.connect_selection_changed(move |view| {
        let rows: Vec<String> = view
            .get_selected_items()
            .unwrap()
            .iter()
            .map(path_text)
            .collect();
        sink.push(&format!("selection-changed:{}", rows.join(",")));
    });
    let sink = log.clone();
    view.connect_item_activated(move |event| {
        sink.push(&format!("item-activated:{}", path_text(&event.path)));
    });
    let sink = log.clone();
    view.connect_property_changed(move |change| {
        sink.push(&format!("notify:{:?}", change.property));
    });
}

#[test]
fn selection_modes_count_selection_changed_like_gtk() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c", "d"]);
        assert_eq!(view.get_selection_mode(), ListSelectionMode::Single);
        let log = NameLog::default();
        record_icons(&view, &log);
        view.select_path(&path("1")).unwrap();
        view.select_path(&path("2")).unwrap();
        assert_eq!(take(&log), ["selection-changed:1", "selection-changed:2"]);
        view.select_path(&path("2")).unwrap();
        assert!(log.names().is_empty(), "reselecting is quiet");
        view.select_all().unwrap();
        assert!(log.names().is_empty(), "select_all needs multiple mode");
        view.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        assert_eq!(take(&log), ["notify:SelectionMode"]);
        view.select_all().unwrap();
        assert_eq!(take(&log), ["selection-changed:0,1,2,3"]);
        view.select_all().unwrap();
        assert!(log.names().is_empty());
        view.unselect_path(&path("0")).unwrap();
        assert_eq!(take(&log), ["selection-changed:1,2,3"]);
        view.set_selection_mode(ListSelectionMode::Single).unwrap();
        assert_eq!(
            take(&log),
            ["selection-changed:", "notify:SelectionMode"],
            "leaving multiple mode unselects everything first"
        );
        view.select_path(&path("3")).unwrap();
        view.set_selection_mode(ListSelectionMode::Browse).unwrap();
        take(&log);
        view.set_selection_mode(ListSelectionMode::None).unwrap();
        assert_eq!(
            take(&log),
            ["notify:SelectionMode"],
            "unselect_all is a no-op in browse mode"
        );
    });
}

#[test]
fn item_activation_runs_from_the_api_and_the_cursor_action() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c"]);
        let log = NameLog::default();
        record_icons(&view, &log);
        let sink = log.clone();
        view.connect_activate_cursor_item(move |_| {
            sink.push("activate-cursor-item");
            false
        });
        view.item_activated(&path("2")).unwrap();
        assert_eq!(take(&log), ["item-activated:2"]);
        view.set_cursor(&path("1"), None, false).unwrap();
        assert_eq!(view.get_cursor().unwrap().0, Some(path("1")));
        take(&log);
        view.dispatch_action(
            IconViewAction::ActivateCursorItem,
            FlowBoxMovementStep::LogicalPositions,
            0,
        )
        .unwrap();
        assert_eq!(
            take(&log),
            ["activate-cursor-item", "item-activated:1"],
            "the handler runs before the class activates the cursor item"
        );
        assert!(view.item_activated(&path("7")).is_err());
        assert!(log.names().is_empty());
    });
}

#[test]
fn layout_properties_notify_once_per_change() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        let log = NameLog::default();
        record_icons(&view, &log);
        assert_eq!((view.get_columns(), view.get_item_width()), (-1, -1));
        view.set_columns(GRID_COLUMNS).unwrap();
        view.set_columns(GRID_COLUMNS).unwrap();
        view.set_item_width(ITEM_WIDTH).unwrap();
        view.set_item_width(ITEM_WIDTH).unwrap();
        view.set_spacing(3).unwrap();
        view.set_activate_on_single_click(true);
        assert_eq!(
            take(&log),
            [
                "notify:Columns",
                "notify:ItemWidth",
                "notify:Spacing",
                "notify:ActivateOnSingleClick"
            ]
        );
        assert_eq!(
            (
                view.get_columns(),
                view.get_item_width(),
                view.get_spacing()
            ),
            (GRID_COLUMNS, ITEM_WIDTH, 3)
        );
        // The columns paramspec starts at -1; GTK's direct setter stores any value
        // (V/probes/gtk-k05/boundary.out), so the refusal goes through the property.
        let refused = view.set_property(IconViewProperty::Columns, IconViewValue::I32(-2));
        assert!(refused.is_err(), "columns start at -1");
        assert_eq!(view.get_columns(), GRID_COLUMNS);
        assert!(log.names().is_empty(), "a refused value notifies nothing");
    });
}

#[test]
fn a_model_swap_notifies_and_drops_selection_and_cursor() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c"]);
        view.select_path(&path("1")).unwrap();
        view.set_cursor(&path("1"), None, false).unwrap();
        let log = NameLog::default();
        record_icons(&view, &log);
        let other = named_list(&["x"]);
        view.set_model(Some(&other)).unwrap();
        assert!(take(&log).contains(&"notify:Model".to_owned()));
        assert!(view.get_selected_items().unwrap().is_empty());
        assert_eq!(view.get_cursor().unwrap().0, None);
        view.set_model(Some(&other)).unwrap();
        assert!(log.names().is_empty(), "the same model is ignored");
        view.set_model(None).unwrap();
        assert_eq!(take(&log), ["notify:Model"]);
        assert!(
            view.select_path(&path("0")).is_err(),
            "no rows without a model"
        );
    });
}

#[test]
fn reorderable_installs_and_removes_the_model_drag_setup() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        let log = NameLog::default();
        record_icons(&view, &log);
        assert!(view.model_drag_source().is_none() && view.model_drag_dest().is_none());
        view.set_reorderable(true).unwrap();
        view.set_reorderable(true).unwrap();
        assert_eq!(take(&log), ["notify:Reorderable"]);
        assert!(view.model_drag_source().is_some() && view.model_drag_dest().is_some());
        view.set_reorderable(false).unwrap();
        assert_eq!(
            take(&log),
            ["notify:Reorderable", "notify:Reorderable"],
            "unset_model_drag_source unsets reorderable, then the setter notifies again"
        );
        assert!(view.model_drag_source().is_none() && view.model_drag_dest().is_none());
    });
}

#[test]
fn a_grid_places_items_by_columns_and_answers_hit_tests() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c", "d"]);
        view.set_columns(GRID_COLUMNS).unwrap();
        view.set_item_width(ITEM_WIDTH).unwrap();
        let host = OffscreenWindow::new().unwrap();
        bind_text_services(&host.widget());
        host.set_child(Some(&OwnedWidget::new(view.clone())))
            .unwrap();
        view.widget().show().unwrap();
        host.render().unwrap();
        assert!(view.allocation().is_ok());
        let placement: Vec<(i32, i32)> = ["0", "1", "2", "3"]
            .iter()
            .map(|at| {
                (
                    view.get_item_row(&path(at)).unwrap(),
                    view.get_item_column(&path(at)).unwrap(),
                )
            })
            .collect();
        assert_eq!(placement, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        let rect = view
            .get_cell_rect(&path("3"), None)
            .unwrap()
            .expect("laid out");
        let center_x = rect.x() + i64::from(rect.width()) / 2;
        let center_y = rect.y() + i64::from(rect.height()) / 2;
        let (bx, by) = view
            .convert_widget_to_bin_window_coords(center_x, center_y)
            .unwrap();
        assert_eq!(view.get_path_at_pos(bx, by).unwrap(), Some(path("3")));
        assert_eq!(view.get_path_at_pos(-5, -5).unwrap(), None);
        host.widget().destroy();
    });
}

#[test]
fn a_real_click_selects_an_icon_view_item() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let rect = view
            .get_cell_rect(&path("1"), None)
            .unwrap()
            .expect("laid out");
        let log = NameLog::default();
        record_icons(&view, &log);
        let center = scene.point_in(
            &view.widget(),
            (rect.x() + i64::from(rect.width()) / 2) as i32,
            (rect.y() + i64::from(rect.height()) / 2) as i32,
        );
        scene.click_at(center, crate::deep_d01_harness::PRIMARY_BUTTON);
        assert!(scene.settle_until(|| !log.names().is_empty()));
        assert_eq!(take(&log), ["selection-changed:1"]);
    });
}
