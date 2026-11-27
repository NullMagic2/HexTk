//! Module: hex_toolkit.tests.verify_hex.h07.notebook
//! Purpose: Verify Notebook page ownership, selection and fallback, visibility gating, ordering
//! and internal-inclusive traversal.
//! Created: 2026-11-18
//! Architecture: Pages pair support Leaf content with Leaf tab bodies; switch-page observers and
//! child-visible reads show the committed selection and gating after each operation.

use crate::hex_h07_support::{Log, all_children_names, leaf, owned};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::notebook::{Notebook, NotebookError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

fn names(notebook: &Notebook) -> Vec<String> {
    notebook
        .snapshot()
        .pages
        .iter()
        .map(|page| page.content.widget.get_name().to_string())
        .collect()
}

#[test]
fn notebook_pages_select_visible_content_and_fall_back_next_then_previous() {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let (a, b, c, hidden) = (
        leaf("a", 10, 10),
        leaf("b", 10, 10),
        leaf("c", 10, 10),
        leaf("hidden", 10, 10),
    );
    let tabs: Vec<_> = ["ta", "tb", "tc", "th"]
        .iter()
        .map(|name| leaf(name, 5, 5))
        .collect();
    hidden.hide().unwrap();
    let id_hidden = notebook
        .append_page(&owned(&hidden), &owned(&tabs[3]))
        .unwrap();
    assert_eq!(
        notebook.current_page(),
        -1,
        "a hidden page is never current"
    );
    let id_a = notebook.append_page(&owned(&a), &owned(&tabs[0])).unwrap();
    let id_b = notebook.append_page(&owned(&b), &owned(&tabs[1])).unwrap();
    let id_c = notebook
        .insert_page(&owned(&c), &owned(&tabs[2]), 99)
        .unwrap();
    assert_eq!(
        names(&notebook),
        ["hidden", "a", "b", "c"],
        "oversized positions append"
    );
    assert_eq!(
        notebook.current_page(),
        1,
        "the first visible page becomes current"
    );
    assert!(
        a.is_child_visible() && !b.is_child_visible(),
        "inactive content is gated"
    );
    assert!(b.is_visible(), "public visibility is untouched");
    let log = Log::default();
    let sink = log.clone();
    notebook.connect_switch_page(move |_| sink.push("switch"));
    notebook.set_current(id_hidden).unwrap();
    assert_eq!(
        notebook.current_page(),
        1,
        "selecting a hidden page is a no-op"
    );
    notebook.set_current_page(-1).unwrap();
    assert_eq!(
        notebook.current_page(),
        3,
        "negative indices select the last page"
    );
    notebook.next_page().unwrap();
    assert_eq!(notebook.current_page(), 3, "stepping does not wrap");
    notebook.set_current(id_b).unwrap();
    assert!(b.is_child_visible() && !c.is_child_visible());
    notebook.reorder_page(id_b, -1).unwrap();
    assert_eq!(names(&notebook), ["hidden", "a", "c", "b"]);
    assert_eq!(
        notebook.page_num(id_b).unwrap(),
        3,
        "the current page keeps its identity"
    );
    assert_eq!(notebook.current_page(), 3);
    notebook.remove_page(id_b).unwrap();
    assert_eq!(
        notebook.current_page(),
        2,
        "removing the last current page falls back to the previous visible one"
    );
    assert!(b.container_parent().is_none() && b.is_child_visible() && !b.is_destroyed());
    notebook.set_current(id_a).unwrap();
    notebook.remove_page(id_a).unwrap();
    assert_eq!(
        names(&notebook)[notebook.current_page() as usize],
        "c",
        "removing a current page selects the next visible one"
    );
    assert!(matches!(
        notebook.remove_page(id_a),
        Err(NotebookError::MissingPage)
    ));
    let other = Notebook::new();
    assert!(matches!(
        other.page_num(id_c),
        Err(NotebookError::ForeignPage)
    ));
    assert!(
        log.len() >= 3,
        "switch-page was delivered for each selection"
    );
    notebook.widget().destroy();
    assert!(c.is_destroyed(), "destruction destroys page content");
    assert!(
        tabs[2].container_parent().is_none(),
        "tab bodies are released with their page; a caller-held tab outlives it, as a \
         referenced GtkWidget does"
    );
}

#[test]
fn notebook_bodies_are_exclusive_pairs_traversed_content_then_tab() {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let (content, tab) = (leaf("content", 10, 10), leaf("tab", 5, 5));
    let id = notebook
        .append_page(&owned(&content), &owned(&tab))
        .unwrap();
    let second = leaf("second", 10, 10);
    let automatic = notebook
        .append_page(&owned(&second), None::<&OwnedWidget>)
        .unwrap();
    let automatic_tab = notebook.tab_label(automatic).unwrap().widget_state();
    automatic_tab.set_name(Some("auto tab")).unwrap();
    assert_eq!(
        notebook.tab_label_text(automatic).unwrap(),
        None,
        "GTK reports no tab label for a default tab"
    );
    assert!(notebook.get_tab_label(automatic).unwrap().is_none());
    assert_eq!(
        all_children_names(&OwnedWidget::new(notebook.clone())),
        ["content", "tab", "second", "auto tab"],
        "each page's content is followed by its tab"
    );
    assert!(
        notebook
            .append_page(&owned(&content), &owned(&leaf("t", 1, 1)))
            .is_err(),
        "a body cannot occupy two slots"
    );
    let elsewhere = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let parented = leaf("parented", 1, 1);
    elsewhere.add(owned(&parented)).unwrap();
    assert!(
        notebook
            .append_page(&owned(&parented), None::<&OwnedWidget>)
            .is_err()
    );
    assert_eq!(notebook.n_pages(), 2, "refusals admit nothing");
    tab.destroy();
    assert!(
        matches!(notebook.page_num(id), Err(NotebookError::MissingPage)),
        "destroying either body removes its pair"
    );
    assert!(content.container_parent().is_none() && !content.is_destroyed());
    let weak = notebook.downgrade();
    let body = OwnedWidget::new(notebook.clone());
    drop(notebook);
    assert!(weak.upgrade().is_some(), "an owned body keeps the notebook");
    body.widget_state().destroy();
    assert!(second.is_destroyed());
    elsewhere.widget().destroy();
}
