//! Module: hex_toolkit.tests.verify_deep.d03.removal
//! Purpose: Verify gtk_container_add and gtk_container_remove on the layout containers that
//! hold their children in classes of their own (Paned, Frame, AspectFrame, Overlay, Notebook,
//! Revealer, Expander, Viewport, HeaderBar, ButtonBox, ListBox, FlowBox, Grid), and that their
//! destruction removes each child through the container (parent-set) before destroying it.
//! Created: 2026-11-17
//! Architecture: The generic OwnedWidget add_child/remove_from_parent entry points stand for
//! gtk_container_add/remove; d03 Leaf children trace parent-set. GTK's GtkBin refuses a second
//! child and GtkPaned a third; ListBox and FlowBox wrap plain children in rows.

use crate::deep_d03_harness::{leaf, owned};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::button_box::ButtonBox;
use hex_toolkit::expander::Expander;
use hex_toolkit::flow_box::FlowBox;
use hex_toolkit::frame::{AspectFrame, AspectFramePolicy, Frame};
use hex_toolkit::grid::Grid;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::list_box::ListBox;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::paned::Paned;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::{WidgetParentLifecycleKind, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;

/// Records "name:parent-set:attached|detached" for every parent change of the widget.
fn parent_trace(widget: &WidgetState, log: &NameLog) {
    let (sink, name, weak) = (
        log.clone(),
        widget.get_name().to_string(),
        widget.downgrade(),
    );
    widget
        .connect_parent_lifecycle(WidgetParentLifecycleKind::ParentSet, false, move |_| {
            let attached = weak
                .upgrade()
                .is_some_and(|widget| widget.container_parent().is_some());
            let state = if attached { "attached" } else { "detached" };
            sink.push(&format!("{name}:parent-set:{state}"));
        })
        .unwrap();
}

/// gtk_container_add of a fresh leaf; returns the leaf. The direct child may be a wrapper row.
fn add_leaf(container: &OwnedWidget, name: &str, log: &NameLog) -> WidgetState {
    let (child, _) = leaf(name, 10, 10);
    parent_trace(&child, log);
    container.add_child(&owned(&child)).unwrap();
    assert!(child.container_parent().is_some(), "{name} is parented");
    child
}

/// The direct child of the container that holds the leaf (the leaf or its wrapper row).
fn direct_child(container: &OwnedWidget, leaf: &WidgetState) -> OwnedWidget {
    container
        .all_children()
        .unwrap()
        .into_iter()
        .find(|child| {
            let widget = child.widget_state();
            widget.get_name() == leaf.get_name()
                || leaf
                    .container_parent()
                    .is_some_and(|parent| parent.get_name() == widget.get_name())
        })
        .expect("a direct child holds the leaf")
}

/// Removes the first leaf through gtk_container_remove and destroys the container with the
/// second still inside; both must leave through the container.
fn remove_then_destroy(container: OwnedWidget, wrapped: bool) {
    let log = NameLog::default();
    let first = add_leaf(&container, "first", &log);
    let second = add_leaf(&container, "second", &log);
    let removed = direct_child(&container, &first);
    if wrapped {
        removed.widget_state().set_name(Some("first-row")).unwrap();
    }
    removed.remove_from_parent().unwrap();
    let detached = if wrapped {
        &removed.widget_state()
    } else {
        &first
    };
    assert!(
        detached.container_parent().is_none(),
        "gtk_container_remove detaches"
    );
    assert!(!detached.is_destroyed(), "removal does not destroy");
    log.clear();
    container.widget_state().destroy();
    assert!(
        second.is_destroyed(),
        "the destroy cascade destroys the child"
    );
    assert!(second.container_parent().is_none());
    if !wrapped {
        assert_eq!(
            log.names(),
            ["second:parent-set:detached"],
            "the child leaves through the container"
        );
    }
}

#[test]
fn paned_adds_into_free_slots_refuses_a_third_and_removes_through_the_class() {
    on_scenario_stack(|| {
        let paned = Paned::horizontal();
        let container = OwnedWidget::new(paned.clone());
        remove_then_destroy(container, false);
        let full = OwnedWidget::new(Paned::vertical());
        let log = NameLog::default();
        add_leaf(&full, "a", &log);
        add_leaf(&full, "b", &log);
        let (third, _) = leaf("c", 1, 1);
        assert!(
            full.add_child(&owned(&third)).is_err(),
            "a pane holds two children"
        );
        assert!(third.container_parent().is_none());
        full.widget_state().destroy();
    });
}

#[test]
fn bins_take_one_child_and_remove_it_through_the_class() {
    on_scenario_stack(|| {
        let bins = [
            OwnedWidget::new(Frame::new(None).unwrap()),
            OwnedWidget::new(
                AspectFrame::new(None, AspectFramePolicy::new(0.5, 0.5, 1.0, true).unwrap())
                    .unwrap(),
            ),
            OwnedWidget::new(Revealer::new()),
            OwnedWidget::new(Expander::new(None).unwrap()),
            OwnedWidget::new(Viewport::new(None, None)),
        ];
        for bin in bins {
            let log = NameLog::default();
            let child = add_leaf(&bin, "child", &log);
            let (other, _) = leaf("other", 1, 1);
            assert!(
                bin.add_child(&owned(&other)).is_err(),
                "a bin holds one child"
            );
            owned(&child).remove_from_parent().unwrap();
            assert!(child.container_parent().is_none());
            assert_eq!(
                log.names(),
                ["child:parent-set:attached", "child:parent-set:detached"]
            );
            let kept = add_leaf(&bin, "kept", &log);
            log.clear();
            bin.widget_state().destroy();
            assert!(kept.is_destroyed());
            assert_eq!(log.names(), ["kept:parent-set:detached"]);
        }
    });
}

#[test]
fn overlay_notebook_header_bar_and_button_box_remove_through_their_classes() {
    on_scenario_stack(|| {
        let overlay = Overlay::new();
        let container = OwnedWidget::new(overlay.clone());
        let log = NameLog::default();
        let main = add_leaf(&container, "main", &log);
        assert!(
            overlay.snapshot().main().is_some(),
            "gtk_container_add sets the main child"
        );
        overlay.add_overlay(&owned(&leaf("badge", 1, 1).0)).unwrap();
        owned(&main).remove_from_parent().unwrap();
        assert!(overlay.snapshot().main().is_none());
        overlay.widget().destroy();
        let notebook = Notebook::new();
        remove_then_destroy(OwnedWidget::new(notebook.clone()), false);
        remove_then_destroy(OwnedWidget::new(HeaderBar::new().unwrap()), false);
        remove_then_destroy(
            OwnedWidget::new(ButtonBox::new(BoxOrientation::Horizontal)),
            false,
        );
    });
}

#[test]
fn notebook_add_appends_a_page_with_an_automatic_tab() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        let container = OwnedWidget::new(notebook.clone());
        let log = NameLog::default();
        let page = add_leaf(&container, "page", &log);
        assert_eq!(notebook.n_pages(), 1);
        let id = notebook.nth_page(0).unwrap().id;
        assert!(notebook.tab_label(id).is_ok(), "an automatic tab label");
        assert!(
            notebook.get_tab_label(id).unwrap().is_none(),
            "gtk_notebook_get_tab_label is NULL for the default label"
        );
        owned(&page).remove_from_parent().unwrap();
        assert_eq!(
            notebook.n_pages(),
            0,
            "gtk_notebook_remove removes the page"
        );
        notebook.widget().destroy();
    });
}

#[test]
fn list_and_flow_boxes_wrap_added_children_and_remove_the_wrapper() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        remove_then_destroy(OwnedWidget::new(list.clone()), true);
        let flow = FlowBox::new();
        remove_then_destroy(OwnedWidget::new(flow.clone()), true);
    });
}

#[test]
fn grid_add_appends_cells_to_the_right_of_row_zero() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        let container = OwnedWidget::new(grid.clone());
        let log = NameLog::default();
        let first = add_leaf(&container, "first", &log);
        let second = add_leaf(&container, "second", &log);
        let cell = |widget: &WidgetState| {
            grid.snapshot()
                .children
                .iter()
                .find(|child| child.widget.get_name() == widget.get_name())
                .map(|child| (child.attachment.left(), child.attachment.top()))
        };
        assert_eq!((cell(&first), cell(&second)), (Some((0, 0)), Some((1, 0))));
        owned(&first).remove_from_parent().unwrap();
        assert!(first.container_parent().is_none());
        log.clear();
        grid.widget().destroy();
        assert_eq!(log.names(), ["second:parent-set:detached"]);
    });
}
