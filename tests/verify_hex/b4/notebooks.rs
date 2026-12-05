//! Module: hex_toolkit.tests.verify_hex.b4.notebooks
//! Purpose: Verify Notebook signed insertion and reordering, current-page identity, hidden-page
//! skipping and content child-visible gates against GTK 3.24.52, and their life after destroy.
//! Created: 2026-11-29
//! Architecture: The sequence replays V/probes/hex4-b/notebook.out (four label pages inserted at
//! -1, 0, 99 and 1, then reordered, selected, hidden and removed).

use crate::hex_h07_support::{leaf, owned};
use hex_toolkit::notebook::{Notebook, NotebookPageId, NotebookTabLabel};
use hex_toolkit::widget::WidgetState;

struct Pages {
    notebook: Notebook,
    widgets: Vec<WidgetState>,
    ids: Vec<NotebookPageId>,
}

impl Pages {
    fn line(&self) -> String {
        let order: Vec<String> = (0..self.notebook.n_pages() as i32)
            .map(|index| {
                let page = self.notebook.nth_page(index).unwrap();
                let id = page.id;
                let position = self.ids.iter().position(|known| *known == id).unwrap();
                format!("p{position}")
            })
            .collect();
        let visible: Vec<String> = self
            .widgets
            .iter()
            .enumerate()
            .map(|(index, widget)| format!("p{index}={}", u8::from(widget.is_child_visible())))
            .collect();
        format!(
            "n {} current {} order {} cv {}",
            self.notebook.n_pages(),
            self.notebook.current_page(),
            order.join(" "),
            visible.join(" ")
        )
    }
}

#[test]
fn notebook_order_current_identity_and_child_visibility_follow_gtk() {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let widgets: Vec<_> = (0..4)
        .map(|index| leaf(&format!("p{index}"), 5, 5))
        .collect();
    let mut ids = Vec::new();
    for (widget, position) in widgets.iter().zip([-1, 0, 99, 1]) {
        ids.push(
            notebook
                .insert_page(&owned(widget), NotebookTabLabel::Automatic, position)
                .unwrap(),
        );
    }
    let pages = Pages {
        notebook: notebook.clone(),
        widgets: widgets.clone(),
        ids: ids.clone(),
    };
    let mut seen = vec![pages.line()];
    notebook.set_current_page(2).unwrap();
    seen.push(pages.line());
    notebook.reorder_page(ids[0], 0).unwrap();
    seen.push(pages.line());
    notebook.reorder_page(ids[0], -1).unwrap();
    seen.push(pages.line());
    notebook.set_current_page(-1).unwrap();
    seen.push(pages.line());
    notebook.set_current_page(99).unwrap();
    seen.push(pages.line());
    notebook.set_current_page(1).unwrap();
    seen.push(pages.line());
    let current = notebook.nth_page(1).unwrap().id;
    let hidden = ids.iter().position(|id| *id == current).unwrap();
    widgets[hidden].hide().unwrap();
    seen.push(pages.line());
    let current = notebook.nth_page(notebook.current_page()).unwrap().id;
    notebook.remove_page(current).unwrap();
    seen.push(pages.line());
    notebook.next_page().unwrap();
    seen.push(pages.line());
    notebook.prev_page().unwrap();
    seen.push(pages.line());
    assert_eq!(
        seen,
        [
            "n 4 current 2 order p1 p3 p0 p2 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 2 order p1 p3 p0 p2 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 0 order p0 p1 p3 p2 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 3 order p1 p3 p2 p0 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 3 order p1 p3 p2 p0 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 3 order p1 p3 p2 p0 cv p0=1 p1=0 p2=0 p3=0",
            "n 4 current 1 order p1 p3 p2 p0 cv p0=0 p1=0 p2=0 p3=1",
            "n 4 current 2 order p1 p3 p2 p0 cv p0=0 p1=0 p2=1 p3=0",
            "n 3 current 2 order p1 p3 p0 cv p0=1 p1=0 p2=1 p3=0",
            "n 3 current 2 order p1 p3 p0 cv p0=1 p1=0 p2=1 p3=0",
            "n 3 current 0 order p1 p3 p0 cv p0=0 p1=1 p2=1 p3=0",
        ],
        "GTK probe notebook.c"
    );
    assert!(
        notebook.page_num(current).is_err(),
        "a removed page id is not reused or found"
    );
    let again = notebook
        .append_page(&owned(&leaf("again", 1, 1)), NotebookTabLabel::Automatic)
        .unwrap();
    assert!(!ids.contains(&again), "page ids are never reused");
    notebook.widget().destroy();
    assert!(notebook.set_current_page(0).is_err());
    assert!(notebook.reorder_page(again, 0).is_err());
    assert!(
        notebook
            .append_page(&owned(&leaf("late", 1, 1)), NotebookTabLabel::Automatic)
            .is_err()
    );
}
