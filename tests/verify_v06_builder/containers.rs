//! Module: hex_toolkit.tests.verify_v06_builder.containers
//! Purpose: Load a Glade-style editor window with a toolbar, notebook, grid and attributed
//! label and assert the widget tree, container properties, packing and accessibility data.
//! Created: 2026-11-13
//! Architecture: External scenarios over Builder and the concrete container widget APIs.

use hex_toolkit::accessibility::AccessibleRelationType;
use hex_toolkit::grid::Grid;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{
    BoxOrientation, Builder, BuilderCallback, BuilderSignalEvent, Label, OwnedWidget,
    SeparatorToolItem, ToggleToolButton, ToolButton, ToolItemKind, Toolbar, ToolbarStyle,
    WidgetBoxPack, Window,
};
use std::cell::Cell;
use std::rc::Rc;

const CONTAINERS_UI: &str = include_str!("ui/containers.ui");
const OUTER_BORDER: u16 = 4;
const OUTER_SPACING: i16 = 3;
const STATUS_PADDING: u16 = 2;
const GRID_ROW_SPACING: u32 = 4;
const BOLD_WEIGHT: i32 = 700;
const STATUS_SCALE: f64 = 1.2;

fn load() -> Builder {
    Builder::from_string(CONTAINERS_UI).expect("containers.ui loads")
}

fn widget(builder: &Builder, id: &str) -> OwnedWidget {
    builder.get_widget(id).expect("named widget")
}

fn same(left: &OwnedWidget, builder: &Builder, id: &str) -> bool {
    left.shares_object_with(&widget(builder, id))
}

mod v06_containers {
    use super::*;

    #[test]
    fn outer_box_orders_children_with_packing_and_border_width() {
        let builder = load();
        let window = widget(&builder, "editor_window");
        let window = window.downcast_ref::<Window>().expect("GtkWindow");
        assert!(same(&window.child().unwrap(), &builder, "outer_box"));

        let outer = widget(&builder, "outer_box");
        let outer = outer.downcast_ref::<WidgetBox>().expect("GtkBox");
        assert_eq!(outer.border_width(), OUTER_BORDER);
        assert_eq!(outer.orientation(), BoxOrientation::Vertical);
        assert_eq!(outer.spacing(), OUTER_SPACING);
        let snapshot = outer.snapshot();
        let order: Vec<bool> = ["toolbar", "notebook", "status_label"]
            .iter()
            .zip(&snapshot.children)
            .map(|(id, child)| same(&child.object, &builder, id))
            .collect();
        assert_eq!(snapshot.children.len(), 3);
        assert_eq!(order, [true, true, true]);
        let toolbar = snapshot.children[0].packing;
        assert!(!toolbar.expand && toolbar.fill);
        assert_eq!(toolbar.pack, WidgetBoxPack::Start);
        let notebook = snapshot.children[1].packing;
        assert!(notebook.expand && notebook.fill);
        let status = snapshot.children[2].packing;
        assert_eq!(status.pack, WidgetBoxPack::End);
        assert_eq!(status.padding, STATUS_PADDING);
        assert!(!status.expand && status.fill);
    }

    #[test]
    fn toolbar_style_items_and_child_packing() {
        let builder = load();
        let owned = widget(&builder, "toolbar");
        let toolbar = owned.downcast_ref::<Toolbar>().expect("GtkToolbar");
        assert_eq!(toolbar.get_style(), ToolbarStyle::Icons);
        assert_eq!(toolbar.get_n_items(), 3);

        let new_owned = widget(&builder, "new_tool");
        let new = new_owned
            .downcast_ref::<ToolButton>()
            .expect("GtkToolButton");
        assert_eq!(new.get_label().as_deref(), Some("New"));
        assert_eq!(new.get_icon_name().as_deref(), Some("document-new"));
        assert_eq!(toolbar.get_item_index(new.item()), Some(0));
        assert!(!new.item().get_expand());
        assert!(new.item().get_homogeneous());

        let separator = widget(&builder, "tool_sep");
        let separator = separator
            .downcast_ref::<SeparatorToolItem>()
            .expect("separator");
        let separator_item = toolbar.get_nth_item(1).expect("second item");
        assert_eq!(separator_item.kind(), ToolItemKind::Separator);
        assert!(!separator_item.get_homogeneous());
        assert!(separator.get_draw());

        let bold = widget(&builder, "bold_tool");
        let bold = bold
            .downcast_ref::<ToggleToolButton>()
            .expect("toggle tool button");
        assert!(bold.get_active());
        assert_eq!(toolbar.get_item_index(bold.item()), Some(2));
        assert_eq!(bold.item().kind(), ToolItemKind::Toggle);
    }

    #[test]
    fn toolbar_style_rejects_unknown_nick_without_publishing() {
        let builder = Builder::new();
        let bad = CONTAINERS_UI.replace(
            "<property name=\"toolbar_style\">icons</property>",
            "<property name=\"toolbar_style\">sideways</property>",
        );
        assert!(builder.add_from_string(&bad).is_err());
        assert!(builder.get_objects().is_empty());
        let numeric = CONTAINERS_UI.replace(
            "<property name=\"toolbar_style\">icons</property>",
            "<property name=\"toolbar_style\">GTK_TOOLBAR_BOTH_HORIZ</property>",
        );
        builder.add_from_string(&numeric).unwrap();
        let toolbar = widget(&builder, "toolbar");
        let toolbar = toolbar.downcast_ref::<Toolbar>().unwrap();
        assert_eq!(toolbar.get_style(), ToolbarStyle::BothHorizontal);
    }

    #[test]
    fn notebook_pages_tabs_and_grid_page() {
        let builder = load();
        let owned = widget(&builder, "notebook");
        let notebook = owned.downcast_ref::<Notebook>().expect("GtkNotebook");
        assert!(notebook.get_scrollable());
        assert_eq!(notebook.n_pages(), 2);
        let first = notebook.nth_page(0).expect("first page");
        let second = notebook.nth_page(1).expect("second page");
        assert!(same(&first.content.object, &builder, "page1"));
        assert!(same(&first.tab.object, &builder, "tab1"));
        assert!(same(&second.content.object, &builder, "page2_grid"));
        assert!(same(&second.tab.object, &builder, "tab2"));
        assert_eq!(
            notebook.tab_label_text(first.id).unwrap().as_deref(),
            Some("General")
        );
        assert_eq!(
            notebook.tab_label_text(second.id).unwrap().as_deref(),
            Some("Advanced")
        );
        // GTK: packing on a type="tab" child finds no page and is a silent no-op, so the
        // Glade tab_fill/position values there leave the page defaults in place.
        assert!(first.tab_fill && second.tab_fill);

        let grid = widget(&builder, "page2_grid");
        let grid = grid.downcast_ref::<Grid>().expect("GtkGrid");
        assert_eq!(grid.row_spacing(), GRID_ROW_SPACING);
        assert!(grid.column_homogeneous());
        let a = grid.get_child_at(0, 0).expect("cell 0,0");
        assert!(same(&a.object, &builder, "grid_a"));
        let b = grid.get_child_at(1, 1).expect("b spans two rows");
        assert!(same(&b.object, &builder, "grid_b"));
        let span = b.attachment;
        assert_eq!((span.left(), span.top(), span.width()), (1, 0, 1));
        assert!(grid.get_child_at(0, 1).is_none());
    }

    #[test]
    fn label_attributes_style_class_and_accessibility() {
        let builder = load();
        let owned = widget(&builder, "status_label");
        let label = owned.downcast_ref::<Label>().expect("GtkLabel");
        assert_eq!(label.label(), "Ready");
        assert_eq!(label.xalign(), 0.0);
        let attributes = label.attributes().expect("attributes element");
        let entries = attributes.entries();
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().all(|entry| entry.start_byte == 0));
        assert!(matches!(
            entries[0].style.get_property("weight").unwrap(),
            TextTagValue::I32(BOLD_WEIGHT)
        ));
        assert!(matches!(
            entries[1].style.get_property("scale").unwrap(),
            TextTagValue::F64(scale) if scale == STATUS_SCALE
        ));
        assert!(matches!(
            entries[2].style.get_property("foreground-set").unwrap(),
            TextTagValue::Bool(true)
        ));

        let state = owned.widget_state();
        let style = state.get_style_context().expect("style context");
        assert!(style.has_class("dim-label"));
        let accessible = state.get_accessible().expect("accessible");
        assert_eq!(accessible.get_name().as_deref(), Some("Status"));
        assert_eq!(
            accessible.get_description().as_deref(),
            Some("Current editor status")
        );
        let target = widget(&builder, "notebook")
            .widget_state()
            .get_accessible()
            .unwrap();
        let targets = accessible.relation_targets(AccessibleRelationType::LabelFor);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].same_object(&target));
    }

    #[test]
    fn tool_button_clicked_handler_and_placeholder_children() {
        let builder = load();
        let clicks = Rc::new(Cell::new(0));
        let counter = clicks.clone();
        let hook: BuilderCallback = Rc::new(move |event: &BuilderSignalEvent| {
            assert_eq!(event.object_id.as_deref(), Some("new_tool"));
            counter.set(counter.get() + 1);
        });
        builder.add_callback_symbol("on_new_clicked", hook).unwrap();
        let connections = builder.connect_signals().unwrap();
        assert_eq!(connections.len(), 1);
        let owned = widget(&builder, "new_tool");
        let tool = owned.downcast_ref::<ToolButton>().unwrap();
        tool.clicked().unwrap();
        assert_eq!(clicks.get(), 1);
        drop(connections);
        tool.clicked().unwrap();
        assert_eq!(clicks.get(), 2);

        let grid = widget(&builder, "page2_grid");
        assert_eq!(grid.children().unwrap().len(), 2);
    }
}
