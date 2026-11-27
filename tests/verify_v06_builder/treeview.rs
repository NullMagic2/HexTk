//! Module: hex_toolkit.tests.verify_v06_builder.treeview
//! Purpose: Load a Glade-style list store, filter, sort and tree view definition and assert
//! the model chain, columns, cell renderers, the selection internal child and signals.
//! Created: 2026-11-13
//! Architecture: External scenarios over Builder, ColumnModel and TreeView public APIs.

use hex_toolkit::cell_renderer::{CellRendererText, CellRendererToggle, CellValue};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModelFilter, ColumnModelSort, ColumnType, ColumnValue,
};
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::tree_view::{TreeSelection, TreeView};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::{
    Builder, BuilderCallback, BuilderSignalEvent, ListSelectionMode, TreePath, Window,
};
use std::cell::RefCell;
use std::rc::Rc;

const TREEVIEW_UI: &str = include_str!("ui/treeview.ui");
const CONTACT_ROWS: usize = 3;
const NAME_COLUMN: usize = 0;
const AGE_COLUMN: usize = 1;
const ACTIVE_COLUMN: usize = 2;
const DEFAULT_WIDTH: i32 = 480;
const DEFAULT_HEIGHT: i32 = 320;
const SECOND_ROW: i32 = 1;

fn load() -> Builder {
    Builder::from_string(TREEVIEW_UI).expect("treeview.ui loads")
}

fn store(builder: &Builder) -> ColumnListStore {
    builder
        .get_object("contacts_store")
        .and_then(|object| object.object_ref::<ColumnListStore>().cloned())
        .expect("contacts_store is a GtkListStore")
}

fn view(builder: &Builder) -> TreeView {
    builder
        .get_widget("contacts_view")
        .and_then(|widget| widget.downcast_ref::<TreeView>().cloned())
        .expect("contacts_view is a GtkTreeView")
}

fn column(builder: &Builder, id: &str) -> TreeViewColumn {
    builder
        .get_object(id)
        .and_then(|object| object.object_ref::<TreeViewColumn>().cloned())
        .expect("named GtkTreeViewColumn")
}

fn row_values(store: &ColumnListStore, row: i32) -> Vec<ColumnValue> {
    let path = TreePath::from_indices(&[row]).expect("row path");
    let mut iter = ColumnIter::invalid();
    assert!(store.model().get_iter(&mut iter, &path).expect("row iter"));
    store
        .model()
        .get(&iter, &[NAME_COLUMN, AGE_COLUMN, ACTIVE_COLUMN])
        .expect("row values")
}

fn recorder(log: &Rc<RefCell<Vec<String>>>, tag: &'static str) -> BuilderCallback {
    let log = log.clone();
    Rc::new(move |event: &BuilderSignalEvent| {
        log.borrow_mut().push(format!(
            "{tag}:{}:{}",
            event.object_id.as_deref().unwrap_or("-"),
            event.signal
        ));
    })
}

mod v06_treeview {
    use super::*;

    #[test]
    fn list_store_columns_and_rows_follow_the_definition() {
        let builder = load();
        let store = store(&builder);
        let model = store.model();
        assert_eq!(model.get_n_columns(), 3);
        assert_eq!(
            model.get_column_type(NAME_COLUMN).unwrap(),
            ColumnType::String
        );
        assert_eq!(model.get_column_type(AGE_COLUMN).unwrap(), ColumnType::I32);
        assert_eq!(
            model.get_column_type(ACTIVE_COLUMN).unwrap(),
            ColumnType::Bool
        );
        assert_eq!(model.iter_n_children(None).unwrap(), CONTACT_ROWS);
        let expected = [("Alice", 34, true), ("Bob", 27, false), ("Carol", 45, true)];
        for (row, (name, age, active)) in expected.into_iter().enumerate() {
            let values = row_values(&store, row as i32);
            assert!(matches!(&values[0], ColumnValue::String(Some(text)) if text == name));
            assert!(matches!(values[1], ColumnValue::I32(value) if value == age));
            assert!(matches!(values[2], ColumnValue::Bool(value) if value == active));
        }
    }

    #[test]
    fn filter_and_sort_models_wrap_their_construct_only_child_models() {
        let builder = load();
        let store = store(&builder);
        let filter = builder
            .get_object("contacts_filter")
            .and_then(|object| object.object_ref::<ColumnModelFilter>().cloned())
            .expect("GtkTreeModelFilter");
        let sort = builder
            .get_object("contacts_sort")
            .and_then(|object| object.object_ref::<ColumnModelSort>().cloned())
            .expect("GtkTreeModelSort");
        assert!(filter.get_model().same_model(store.model()));
        assert!(sort.get_model().same_model(filter.model()));
        assert_eq!(filter.model().iter_n_children(None).unwrap(), CONTACT_ROWS);
        assert_eq!(sort.model().iter_n_children(None).unwrap(), CONTACT_ROWS);
        let view = view(&builder);
        let model = view.get_model().expect("tree view model");
        assert!(model.same_model(sort.model()));
        // GTK stores no headers-clickable flag: the getter needs every column clickable, and
        // the later Active column has no sort column id, so it stays unclickable.
        assert!(!view.get_headers_clickable());
        let clickable: Vec<bool> = view
            .get_columns()
            .iter()
            .map(|c| c.get_clickable())
            .collect();
        assert_eq!(clickable, [true, true, false]);
        assert_eq!(view.get_search_column(), NAME_COLUMN as i32);
    }

    #[test]
    fn columns_renderers_and_attributes_are_packed_in_order() {
        let builder = load();
        let view = view(&builder);
        let titles: Vec<String> = view.get_columns().iter().map(|c| c.get_title()).collect();
        assert_eq!(titles, ["Name", "Age", "Active"]);
        let name = column(&builder, "name_column");
        assert!(name.get_resizable());
        assert_eq!(name.get_sort_column_id(), NAME_COLUMN as i32);
        assert_eq!(
            column(&builder, "age_column").get_sort_column_id(),
            AGE_COLUMN as i32
        );
        assert!(!column(&builder, "active_column").get_resizable());

        let name_renderer = builder
            .get_object("name_renderer")
            .and_then(|object| object.object_ref::<CellRendererText>().cloned())
            .expect("GtkCellRendererText")
            .renderer();
        let area = name.get_cell_area();
        assert!(area.has_renderer(&name_renderer));
        assert_eq!(
            area.attribute_get_column(&name_renderer, "text").unwrap(),
            Some(NAME_COLUMN)
        );
        assert!(matches!(
            name_renderer.get_property("editable").unwrap(),
            CellValue::Bool(true)
        ));

        let age_renderer = builder
            .get_object("age_renderer")
            .and_then(|object| object.object_ref::<CellRendererText>().cloned())
            .expect("age renderer")
            .renderer();
        assert_eq!(age_renderer.get_alignment().0, 1.0);
        let age_area = column(&builder, "age_column").get_cell_area();
        assert_eq!(
            age_area
                .attribute_get_column(&age_renderer, "text")
                .unwrap(),
            Some(AGE_COLUMN)
        );
        assert!(!area.has_renderer(&age_renderer));

        let toggle = builder
            .get_object("active_renderer")
            .and_then(|object| object.object_ref::<CellRendererToggle>().cloned())
            .expect("GtkCellRendererToggle")
            .renderer();
        let active_area = column(&builder, "active_column").get_cell_area();
        assert_eq!(
            active_area.attribute_get_column(&toggle, "active").unwrap(),
            Some(ACTIVE_COLUMN)
        );
    }

    #[test]
    fn selection_internal_child_is_the_view_selection() {
        let builder = load();
        let view = view(&builder);
        let selection = builder
            .get_object("contacts_selection")
            .and_then(|object| object.object_ref::<TreeSelection>().cloned())
            .expect("internal selection child published by id");
        assert_eq!(selection.get_mode(), ListSelectionMode::Multiple);
        assert_eq!(view.get_selection().get_mode(), ListSelectionMode::Multiple);
        let path = TreePath::from_indices(&[SECOND_ROW]).unwrap();
        selection.select_path(&path).unwrap();
        assert!(view.get_selection().path_is_selected(&path).unwrap());
        assert_eq!(view.get_selection().count_selected_rows(), 1);
    }

    #[test]
    fn window_and_scroller_own_the_view() {
        let builder = load();
        let window = builder
            .get_widget("main_window")
            .and_then(|widget| widget.downcast_ref::<Window>().cloned())
            .expect("GtkWindow");
        assert_eq!(window.title().as_deref(), Some("Contacts"));
        let size = window.default_size();
        assert_eq!((size.width, size.height), (DEFAULT_WIDTH, DEFAULT_HEIGHT));
        let scroller = builder.get_widget("scroller").expect("scroller");
        assert!(
            window
                .child()
                .expect("window child")
                .shares_object_with(&scroller)
        );
        let scrolled = scroller
            .downcast_ref::<ScrolledWindow>()
            .expect("ScrolledWindow");
        let child = scrolled.child().expect("scroller child");
        assert!(child.shares_object_with(&builder.get_widget("contacts_view").unwrap()));
        assert!(!window.widget().is_visible());
        assert!(scroller.widget_state().is_visible());
    }

    #[test]
    fn connect_signals_routes_selection_changed_to_its_handler() {
        let builder = load();
        let log = Rc::new(RefCell::new(Vec::new()));
        builder
            .add_callback_symbols(&[
                ("on_selection_changed", recorder(&log, "changed")),
                ("on_row_activated", recorder(&log, "activated")),
                ("on_active_toggled", recorder(&log, "toggled")),
                ("on_main_window_destroy", recorder(&log, "destroy")),
            ])
            .unwrap();
        let connections = builder.connect_signals().expect("all handlers connect");
        assert_eq!(connections.len(), 4);
        assert!(builder.connect_signals().unwrap().is_empty());

        let view = view(&builder);
        view.get_selection()
            .select_path(&TreePath::from_indices(&[SECOND_ROW]).unwrap())
            .unwrap();
        assert_eq!(*log.borrow(), ["changed:contacts_selection:changed"]);

        for connection in &connections {
            assert!(connection.disconnect());
        }
        view.get_selection().unselect_all().unwrap();
        assert_eq!(log.borrow().len(), 1);
    }

    #[test]
    fn missing_handlers_are_skipped_and_reload_replaces_published_ids() {
        let builder = load();
        assert!(builder.connect_signals().unwrap().is_empty());
        let before = builder.get_objects().len();
        // GTK accepts a second definition reusing published IDs and replaces those entries
        // (gtk-k13 probe add_duplicate_across), so the registry keeps one object per ID.
        builder.add_from_string(TREEVIEW_UI).unwrap();
        assert_eq!(builder.get_objects().len(), before);
        assert_eq!(row_values(&store(&builder), 0).len(), 3);
    }
}
