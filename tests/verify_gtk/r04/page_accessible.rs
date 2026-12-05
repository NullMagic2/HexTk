//! Module: hex_toolkit.tests.verify_gtk.r04.page_accessible
//! Purpose: Check GtkNotebookPageAccessible against GTK 3.24: a page accessible made for page 1
//! of a notebook, before and after invalidate (twice), and one made before its page's removal,
//! unrealized and mapped (name, parent, index, children and states).
//! Created: 2026-11-27
//! Architecture: Rows come from probes/page_accessible.out (V/probes/gtk2-r04/page_accessible.c):
//! a notebook with pages "p0" "p1" whose tab labels are "t0" "t1". A step prints
//! name/parent/index/child/states, the states as selectable, selected, visible,
//! enabled, showing and defunct bits.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::NotebookPageAccessible;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/page_accessible.out");
const SETTLE: Duration = Duration::from_millis(30);

fn describe(page: &NotebookPageAccessible, notebook: &Notebook) -> String {
    let name = page
        .get_name()
        .ok()
        .flatten()
        .unwrap_or_else(|| "null".to_owned());
    let parent = match page.get_parent() {
        Some(parent) => {
            let own = notebook.widget().get_accessible().ok();
            if own.is_some_and(|own| own.same_object(&parent)) {
                "notebook"
            } else {
                "other"
            }
        }
        None => "null",
    };
    let index = page.index_in_parent().map_or(-1, |index| index as i64);
    let child = matches!(page.ref_child(0), Ok(Some(_)));
    let states = page.state().map_or("x".to_owned(), |s| {
        [
            s.selectable,
            s.selected,
            s.visible,
            s.enabled,
            s.showing,
            s.defunct,
        ]
        .iter()
        .map(|b| if *b { '1' } else { '0' })
        .collect()
    });
    format!(
        "{name}/{parent}/{index}/{}/{states}",
        if child { "child" } else { "null" }
    )
}

/// GTK's row without the child-count field (gtk_notebook_page_accessible_get_n_children is a
/// constant 1 and HexTk has no count accessor).
fn without_count(gtk: &str) -> String {
    gtk.split(' ')
        .map(|step| {
            let fields: Vec<&str> = step.split('/').collect();
            if fields.len() == 6 {
                [fields[0], fields[1], fields[2], fields[4], fields[5]].join("/")
            } else {
                step.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn notebook_page_accessible_answers_until_invalidated_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("notebook page accessible");
        for phase in [Phase::Unrealized, Phase::Mapped] {
            let notebook = Notebook::new();
            let mut ids = Vec::new();
            // The probe keeps its own reference to each page child (probe_widget_new).
            let mut pages = Vec::new();
            for index in 0..2 {
                let page = WidgetState::new();
                page.set_name(Some(&format!("p{index}"))).unwrap();
                page.show().unwrap();
                let tab = OwnedWidget::new(Label::new(&format!("t{index}")));
                ids.push(
                    notebook
                        .append_page(&OwnedWidget::new(page.clone()), &tab)
                        .unwrap(),
                );
                pages.push(page);
            }
            let placed = scene.place(&OwnedWidget::new(notebook.clone()), phase);
            scene.settle_for(SETTLE);
            let page = NotebookPageAccessible::new(&notebook, ids[1]).unwrap();
            let mut out = vec![format!("new:{}", describe(&page, &notebook))];
            page.invalidate();
            out.push(format!("invalidated:{}", describe(&page, &notebook)));
            page.invalidate();
            out.push(format!("again:{}", describe(&page, &notebook)));
            let second = NotebookPageAccessible::new(&notebook, ids[1]).unwrap();
            let _ = notebook.remove_page(ids[1]);
            scene.settle_for(SETTLE);
            out.push(format!("page-removed:{}", describe(&second, &notebook)));
            drop(placed);
            let want = without_count(table.want(&format!("{}|page", phase.label())));
            sweep.check("page accessible", phase.label(), out.join(" "), want);
        }
        sweep.finish();
    });
}
