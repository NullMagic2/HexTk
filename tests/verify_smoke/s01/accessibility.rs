//! Module: hex_toolkit.tests.verify_smoke.s01.accessibility
//! Purpose: Smoke Accessible, the cell accessibles, NotebookPage, Plug, Socket and Toplevel
//! accessibles.
//! Created: 2026-11-13
//! Architecture: Accessibles bind real widgets: a Label, a TreeView over a one-row list store,
//! a Notebook page, unembedded XEmbed widgets and toplevels shown on the Xvfb fixture.

use crate::fixture::{NativeFixture, on_scenario_stack, same_widget};
use hex_toolkit::accessibility::{
    Accessible, AccessibleRole, CellAccessibleParent, ContainerCellAccessible,
    NotebookPageAccessible, PlugAccessible, RendererCellAccessible, SocketAccessible,
    ToplevelAccessible,
};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::notebook::{Notebook, NotebookTabLabel};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::xembed::{Plug, Socket};
use hex_toolkit::{ColumnListStore, ColumnType, ColumnValue, TreePath, WindowEnvironment};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NAME_COLUMN: usize = 0;
const UNEMBEDDED_SOCKET_ID: u32 = 0;
const MISSING_ROW: i32 = 5;
const PROGRAM_NAME: &str = "smoke-program";
const PLUG_PATH: &str = ":1.0/org/a11y/atspi/accessible/1";

#[test]
fn accessible_widget_binding_role_and_name() {
    let accessible = Accessible::default();
    assert!(accessible.get_widget().is_none());
    assert!(accessible.is_defunct());
    assert_eq!(accessible.get_role(), AccessibleRole::INVALID);
    assert!(accessible.get_name().is_none());

    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    accessible.connect_widget_changed(move |_| counter.set(counter.get() + 1));
    let label = Label::new("bound");
    accessible.set_widget(Some(&label.widget())).unwrap();
    accessible.set_widget(Some(&label.widget())).unwrap();
    assert_eq!(changes.get(), 1, "rebinding the same widget does nothing");
    let bound = accessible.get_widget().expect("widget");
    assert!(same_widget(&bound, &label.widget()));

    accessible.set_role(AccessibleRole::PANEL);
    assert_eq!(accessible.get_role(), AccessibleRole::PANEL);
    accessible.set_name(Some("Panel"));
    assert_eq!(accessible.get_name().as_deref(), Some("Panel"));

    accessible.connect_widget_destroyed().unwrap();
    label.widget().destroy();
    assert!(
        accessible.get_widget().is_none(),
        "destroy unsets the widget"
    );
    assert!(accessible.is_defunct());
    accessible.set_widget(None).unwrap();
    assert_eq!(changes.get(), 2);
}

#[test]
fn container_cell_accessible_children() {
    let container = ContainerCellAccessible::new();
    assert_eq!(
        container.accessible().get_role(),
        AccessibleRole::TABLE_CELL
    );
    assert!(container.get_children().is_empty());
    let child = ContainerCellAccessible::new();
    container.add_child(&child.as_node()).unwrap();
    assert_eq!(container.n_children(), 1);
    assert_eq!(container.get_children().len(), 1);
    assert!(child.as_node().parent().is_some());
    assert_eq!(child.as_node().index_in_parent(), Some(0));
    assert!(container.ref_child(0).is_some());
    assert!(container.ref_child(-1).is_none());
    assert!(
        child.add_child(&container.as_node()).is_err(),
        "a cycle is refused"
    );
    container.update_cache(false).unwrap();
    container.remove_child(&child.as_node()).unwrap();
    assert!(container.get_children().is_empty());
    assert!(child.as_node().parent().is_none());
    assert!(container.remove_child(&child.as_node()).is_err());
}

#[test]
fn renderer_cell_accessible_keeps_its_renderer() {
    let renderer = CellRendererText::new().renderer();
    let accessible = RendererCellAccessible::new(&renderer);
    assert_eq!(accessible.renderer().id(), renderer.id());
    assert_eq!(
        accessible.accessible().get_role(),
        AccessibleRole::TABLE_CELL
    );
}

#[test]
fn cell_accessible_parent_over_tree_view() {
    on_scenario_stack(|| {
        let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
        let row = store.append().unwrap();
        store
            .set_value(
                &row,
                NAME_COLUMN,
                ColumnValue::String(Some("row".to_owned())),
            )
            .unwrap();
        let view = TreeView::new_with_model(store.model()).unwrap();
        let renderer = CellRendererText::new().renderer();
        let column =
            TreeViewColumn::new_with_attributes("Name", &renderer, &[("text", NAME_COLUMN)])
                .unwrap();
        view.append_column(&column).unwrap();
        let parent = CellAccessibleParent::for_tree_view(&view).unwrap();
        let first = TreePath::from_indices(&[0]).unwrap();
        let cell = parent.cell(&first, &column, Some(&renderer)).unwrap();
        assert_eq!(cell.path().unwrap(), first);
        assert!(
            cell.renderer()
                .is_some_and(|cell| cell.id() == renderer.id())
        );
        assert!(cell.parent().is_some());
        assert_eq!(parent.get_cell_position(&cell).unwrap(), (0, 0));
        assert!(parent.get_child_index(&cell).is_ok());
        assert!(parent.get_renderer_state(&cell).is_ok());
        cell.update_cache(false).unwrap();
        assert!(parent.container_cell(&first, &column).is_ok());

        let missing = TreePath::from_indices(&[MISSING_ROW]).unwrap();
        assert!(parent.cell(&missing, &column, Some(&renderer)).is_err());
        let foreign = TreeViewColumn::new().unwrap();
        assert!(parent.cell(&first, &foreign, None).is_err());
    });
}

#[test]
fn notebook_page_accessible_name_state_and_invalidate() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        let content = OwnedWidget::new(Label::new("content"));
        let page = notebook
            .append_page(&content, NotebookTabLabel::Automatic)
            .unwrap();
        let accessible = NotebookPageAccessible::new(&notebook, page).unwrap();
        assert_eq!(accessible.accessible().get_role(), AccessibleRole::PAGE_TAB);
        assert!(accessible.get_parent().is_some());
        assert_eq!(accessible.n_children(), 1);
        assert!(accessible.ref_child(0).unwrap().is_some());
        let state = accessible.state().unwrap();
        assert!(state.selectable && !state.defunct);

        let renames = Rc::new(Cell::new(0));
        let counter = renames.clone();
        accessible.connect_name_changed(move |_| counter.set(counter.get() + 1));
        accessible.set_name(Some("Custom"));
        assert_eq!(accessible.get_name().unwrap().as_deref(), Some("Custom"));
        assert_eq!(renames.get(), 1);

        accessible.invalidate();
        accessible.invalidate();
        // GTK notifies the defunct change but its state set keeps SELECTABLE only (probe
        // gtk2-r04 page_accessible).
        let state = accessible.state().unwrap();
        assert!(state.selectable && !state.defunct && !state.visible);
        assert!(accessible.get_parent().is_none());
        assert_eq!(accessible.get_name().unwrap().as_deref(), Some("Custom"));
    });
}

#[test]
fn plug_and_socket_accessibles_follow_bridge_hooks() {
    on_scenario_stack(|| {
        let environment = WindowEnvironment::new();
        let plug = Plug::new(&environment, UNEMBEDDED_SOCKET_ID).unwrap();
        let plug_accessible = PlugAccessible::new(&plug).unwrap();
        assert_eq!(
            plug_accessible.accessible().get_role(),
            AccessibleRole::PANEL
        );
        assert!(plug_accessible.get_id().is_none(), "no bridge, no id");
        plug_accessible.set_plug_id_function(Some(Rc::new(|_| Some(PLUG_PATH.to_owned()))));
        assert_eq!(plug_accessible.get_id().as_deref(), Some(PLUG_PATH));
        assert_eq!(plug_accessible.atk_plug().n_children().unwrap(), 1);

        let socket = Socket::new();
        let socket_accessible = SocketAccessible::new(&socket).unwrap();
        socket_accessible.embed(PLUG_PATH);
        assert!(
            !socket_accessible.is_occupied(),
            "no bridge, nothing recorded"
        );
        let embedded = Rc::new(RefCell::new(None));
        let sink = embedded.clone();
        socket_accessible.set_embed_function(Some(Rc::new(move |_, path: &str| {
            sink.replace(Some(path.to_owned()));
        })));
        socket_accessible.embed(PLUG_PATH);
        assert!(socket_accessible.is_occupied());
        assert_eq!(
            socket_accessible.embedded_plug_id().as_deref(),
            Some(PLUG_PATH)
        );
        assert_eq!(embedded.borrow().as_deref(), Some(PLUG_PATH));
        assert_eq!(socket_accessible.accessible().n_children().unwrap(), 1);
        plug.widget().destroy();
        socket.widget().destroy();
    });
}

#[test]
fn toplevel_accessible_lists_shown_windows() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let toplevel = ToplevelAccessible::new(&fixture.environment, PROGRAM_NAME).unwrap();
        assert_eq!(&*toplevel.get_name(), PROGRAM_NAME);
        assert_eq!(
            toplevel.accessible().get_role(),
            AccessibleRole::APPLICATION
        );
        assert_eq!(toplevel.n_children(), 0);
        let window = fixture.window();
        window.widget().show().unwrap();
        assert!(fixture.pump_until(|| toplevel.n_children() == 1));
        assert!(toplevel.ref_child(0).unwrap().is_some());
        assert!(toplevel.ref_child(1).unwrap().is_none());
        window.widget().destroy();
        assert_eq!(toplevel.get_children().len(), 0);
    });
}
