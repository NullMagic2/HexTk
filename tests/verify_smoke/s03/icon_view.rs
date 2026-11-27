//! Module: hex_toolkit.tests.verify_smoke.s03.icon_view
//! Purpose: Smoke IconView: defaults, property round trips, selection and the item lifecycle.
//! Created: 2026-11-16
//! Architecture: The view shows a three-row one-column list store as text items in the shared
//! offscreen host, without a ScrolledWindow (whose scrollbar has no CSS size request yet);
//! notify names come from the view's property-changed signal.

use crate::fixture::{OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::icon_view::{
    IconView, IconViewDropPosition, IconViewError, IconViewProperty, IconViewValue,
};
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags};
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DEFAULT_SPACING: u32 = 6;
const SPACING: i32 = 3;
const ROW_SPACING: u32 = 8;
const COLUMNS: i32 = 2;
const ITEM_WIDTH: i32 = 40;
const ITEMS: [&str; 3] = ["alpha", "beta", "gamma"];
const DRAG_TARGET: &str = "smoke/row";
const DRAG_INFO: u32 = 1;

fn store() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for text in ITEMS {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(text.to_owned())))
            .unwrap();
    }
    store.model().clone()
}

fn path(index: i32) -> TreePath {
    TreePath::from_indices(&[index]).unwrap()
}

fn property_log(view: &IconView) -> Rc<RefCell<Vec<IconViewProperty>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    view.connect_property_changed(move |change| sink.borrow_mut().push(change.property));
    log
}

#[test]
fn icon_view_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let view = IconView::new().unwrap();
        assert!(view.get_model().is_none());
        assert!(view.cell_area().is_some());
        assert_eq!(view.get_selection_mode(), ListSelectionMode::Single);
        assert_eq!(view.get_item_orientation(), BoxOrientation::Vertical);
        assert_eq!(view.get_spacing(), 0);
        assert_eq!(view.get_row_spacing(), DEFAULT_SPACING);
        assert_eq!(view.get_column_spacing(), DEFAULT_SPACING);
        assert_eq!(view.get_margin(), DEFAULT_SPACING);
        assert_eq!(view.get_item_padding(), DEFAULT_SPACING);
        assert_eq!(view.get_columns(), -1);
        assert_eq!(view.get_item_width(), -1);
        assert_eq!(view.get_text_column(), -1);
        assert_eq!(view.get_markup_column(), -1);
        assert_eq!(view.get_pixbuf_column(), -1);
        assert_eq!(view.get_tooltip_column(), -1);
        assert!(!view.get_reorderable());
        assert!(!view.get_activate_on_single_click());

        let log = property_log(&view);
        for _ in 0..2 {
            view.set_selection_mode(ListSelectionMode::Multiple)
                .unwrap();
            view.set_item_orientation(BoxOrientation::Horizontal)
                .unwrap();
            view.set_spacing(SPACING).unwrap();
            view.set_row_spacing(ROW_SPACING).unwrap();
            view.set_column_spacing(ROW_SPACING).unwrap();
            view.set_margin(ROW_SPACING).unwrap();
            view.set_item_padding(ROW_SPACING).unwrap();
            view.set_columns(COLUMNS).unwrap();
            view.set_item_width(ITEM_WIDTH).unwrap();
            view.set_reorderable(true).unwrap();
            view.set_activate_on_single_click(true);
        }
        for property in [
            IconViewProperty::SelectionMode,
            IconViewProperty::ItemOrientation,
            IconViewProperty::Spacing,
            IconViewProperty::RowSpacing,
            IconViewProperty::ColumnSpacing,
            IconViewProperty::Margin,
            IconViewProperty::ItemPadding,
            IconViewProperty::Columns,
            IconViewProperty::ItemWidth,
            IconViewProperty::Reorderable,
            IconViewProperty::ActivateOnSingleClick,
        ] {
            let seen = log
                .borrow()
                .iter()
                .filter(|seen| **seen == property)
                .count();
            assert_eq!(seen, 1, "{property:?}");
        }
        assert_eq!(view.get_selection_mode(), ListSelectionMode::Multiple);
        assert_eq!(view.get_item_orientation(), BoxOrientation::Horizontal);
        assert_eq!(view.get_spacing(), SPACING);
        assert_eq!(view.get_row_spacing(), ROW_SPACING);
        assert_eq!(view.get_column_spacing(), ROW_SPACING);
        assert_eq!(view.get_margin(), ROW_SPACING);
        assert_eq!(view.get_item_padding(), ROW_SPACING);
        assert_eq!(view.get_columns(), COLUMNS);
        assert_eq!(view.get_item_width(), ITEM_WIDTH);
        assert!(view.get_reorderable() && view.get_activate_on_single_click());
        // The paramspec refuses -2; GTK's direct setter stores it (V/probes/gtk-k05/boundary.out).
        let refused = view.set_property(IconViewProperty::Columns, IconViewValue::I32(-2));
        assert!(refused.is_err());
        assert!(view.set_text_column(-2).is_err());
        assert!(matches!(
            view.get_property(IconViewProperty::Columns),
            IconViewValue::I32(COLUMNS)
        ));
        view.set_property(IconViewProperty::Columns, IconViewValue::I32(-1))
            .unwrap();
        assert_eq!(view.get_columns(), -1);
        assert!(
            view.set_property(IconViewProperty::Margin, IconViewValue::I32(-1))
                .is_err()
        );

        log.borrow_mut().clear();
        let model = store();
        view.set_model(Some(&model)).unwrap();
        assert!(view.get_model().is_some());
        view.set_text_column(0).unwrap();
        view.set_tooltip_column(0).unwrap();
        assert_eq!(view.get_text_column(), 0);
        assert_eq!(view.get_tooltip_column(), 0);
        assert_eq!(
            view.tooltip_text(&path(1)).unwrap().as_deref(),
            Some(ITEMS[1])
        );
        view.set_markup_column(0).unwrap();
        assert_eq!(view.get_markup_column(), 0);
        assert!(
            view.set_pixbuf_column(0).is_err(),
            "a text column holds no pixbuf"
        );
        for property in [
            IconViewProperty::Model,
            IconViewProperty::TextColumn,
            IconViewProperty::TooltipColumn,
            IconViewProperty::MarkupColumn,
        ] {
            assert!(log.borrow().contains(&property), "{property:?}");
        }
        view.set_model(None).unwrap();
        assert!(view.get_model().is_none());

        let area = CellAreaBox::new().unwrap().area();
        let with_area = IconView::new_with_area(&area).unwrap();
        assert!(with_area.cell_area().is_some_and(|got| got == area));
        let with_model = IconView::new_with_model(&store()).unwrap();
        assert!(with_model.get_model().is_some());
    });
}

#[test]
fn icon_view_selection_cursor_and_drag_sites() {
    on_scenario_stack(|| {
        let view = IconView::new_with_model(&store()).unwrap();
        view.set_text_column(0).unwrap();
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        view.connect_selection_changed(move |_| counter.set(counter.get() + 1));

        view.select_path(&path(1)).unwrap();
        assert!(view.path_is_selected(&path(1)).unwrap());
        assert_eq!(view.get_selected_items().unwrap(), [path(1)]);
        view.select_path(&path(2)).unwrap();
        assert_eq!(
            view.get_selected_items().unwrap(),
            [path(2)],
            "single mode keeps one item"
        );
        assert!(view.select_path(&path(9)).is_err());
        assert!(!view.path_is_selected(&path(9)).unwrap());
        view.unselect_path(&path(2)).unwrap();
        assert!(view.get_selected_items().unwrap().is_empty());
        assert_eq!(changes.get(), 3);
        view.select_all().unwrap();
        assert!(
            view.get_selected_items().unwrap().is_empty(),
            "select_all needs multiple mode"
        );
        view.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        view.select_all().unwrap();
        let mut visited = Vec::new();
        view.selected_foreach(|_, path| visited.push(path.clone()))
            .unwrap();
        assert_eq!(visited.len(), ITEMS.len());
        view.unselect_all().unwrap();
        assert!(view.get_selected_items().unwrap().is_empty());

        let activated = Rc::new(RefCell::new(Vec::new()));
        let sink = activated.clone();
        view.connect_item_activated(move |event| sink.borrow_mut().push(event.path.clone()));
        view.item_activated(&path(0)).unwrap();
        assert_eq!(*activated.borrow(), [path(0)]);
        assert_eq!(view.get_cursor().unwrap().0, None);
        view.set_cursor(&path(2), None, false).unwrap();
        assert_eq!(view.get_cursor().unwrap().0, Some(path(2)));

        let targets =
            [
                SelectionTargetEntry::new(DRAG_TARGET, SelectionTargetFlags::default(), DRAG_INFO)
                    .unwrap(),
            ];
        view.set_reorderable(true).unwrap();
        view.enable_model_drag_source(0, &targets, GdkDragActions::new([GdkDragAction::Move]))
            .unwrap();
        assert!(
            !view.get_reorderable(),
            "an explicit drag site ends reorderable"
        );
        assert!(view.model_drag_source().is_some());
        view.enable_model_drag_dest(&targets, GdkDragActions::new([GdkDragAction::Move]))
            .unwrap();
        assert!(view.model_drag_dest().is_some());
        view.unset_model_drag_source().unwrap();
        view.unset_model_drag_dest().unwrap();
        assert!(view.model_drag_source().is_none() && view.model_drag_dest().is_none());
        view.set_drag_dest_item(Some(&path(1)), IconViewDropPosition::Into)
            .unwrap();
        assert_eq!(
            view.get_drag_dest_item().unwrap(),
            (Some(path(1)), IconViewDropPosition::Into)
        );
        view.set_drag_dest_item(None, IconViewDropPosition::NoDrop)
            .unwrap();
        assert_eq!(view.get_drag_dest_item().unwrap().0, None);
    });
}

#[test]
fn icon_view_items_map_offscreen() {
    on_scenario_stack(|| {
        let view = IconView::new_with_model(&store()).unwrap();
        view.set_text_column(0).unwrap();
        assert_eq!(
            view.get_item_row(&path(0)).unwrap(),
            0,
            "GTK's zeroed item record"
        );
        assert_eq!(view.get_item_column(&path(9)).unwrap(), -1, "no such item");
        assert!(view.get_visible_range().unwrap().is_none());
        view.widget().show().unwrap();
        let owned = OwnedWidget::new(view.clone());
        let host = OffscreenHost::new();
        host.map(&owned);

        assert_eq!(view.get_item_row(&path(0)).unwrap(), 0);
        assert!(view.get_item_column(&path(1)).unwrap() >= 0);
        let rect = view
            .get_cell_rect(&path(0), None)
            .unwrap()
            .expect("laid out item has a rectangle");
        let (x, y) = view
            .convert_widget_to_bin_window_coords(rect.x(), rect.y())
            .unwrap();
        assert_eq!((x, y), (rect.x(), rect.y()), "no scroll offset");
        let centre = (
            rect.x() + i64::from(rect.width()) / 2,
            rect.y() + i64::from(rect.height()) / 2,
        );
        assert_eq!(
            view.get_path_at_pos(centre.0, centre.1).unwrap(),
            Some(path(0))
        );
        assert!(view.get_item_at_pos(centre.0, centre.1).unwrap().is_some());
        assert!(view.get_path_at_pos(-1, -1).unwrap().is_none());
        view.scroll_to_path(&path(2), true, 0.5, 0.5).unwrap();
        assert!(matches!(
            view.scroll_to_path(&path(2), true, 2.0, 0.0),
            Err(IconViewError::InvalidValue)
        ));
        assert!(view.get_dest_item_at_pos(-1, 0).is_err());

        host.unmap_and_destroy(&owned);
        assert_eq!(view.get_text_column(), 0, "getters after destroy");
    });
}

#[test]
fn icon_view_requests_its_item_grid_size() {
    on_scenario_stack(|| {
        let view = IconView::new_with_model(&store()).unwrap();
        view.set_text_column(0).unwrap();
        view.widget().show().unwrap();
        let owned = OwnedWidget::new(view.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let rect = view.get_cell_rect(&path(0), None).unwrap().unwrap();
        let width = view.widget().get_preferred_width().unwrap();
        let margins = 2 * i64::from(view.get_margin());
        assert!(
            i64::from(width.minimum) >= i64::from(rect.width()) + margins,
            "GTK requests at least one item plus both margins"
        );
        assert!(view.get_visible_range().unwrap().is_some());
        host.unmap_and_destroy(&owned);
    });
}
