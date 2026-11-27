//! Module: hex_toolkit.tests.verify_gtk.k09.reenter
//! Purpose: Prove the layout containers' re-entrant handlers (a handler that switches, removes,
//! adds, selects, reorders or rewrites during its own emission) follow GTK 3.24's order.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/reenter.out (V/probes/gtk-k09/reenter.c): one row per
//! scenario with the emission log and the final state, compared as a whole.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::{KEY_FIELDS, kid, public_kids};
use crate::sweep::{Phase, ProbeTable, Scene};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::expander::Expander;
use hex_toolkit::flow_box::{FlowBox, FlowBoxChild};
use hex_toolkit::list_box::{ListBox, ListBoxRow};
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::notebook::{Notebook, NotebookPageEventKind};
use hex_toolkit::paned::Paned;
use hex_toolkit::stack::Stack;
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxPacking};
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/reenter.out");

fn want(name: &str) -> String {
    ProbeTable::parse(TABLE, KEY_FIELDS)
        .want(&format!("reenter|{name}"))
        .to_owned()
}

/// A mapped notebook holding a, b and c, its owner handle and the scene placement.
fn notebook(scene: &Scene, log: &Log) -> (Notebook, OwnedWidget, crate::sweep::Placed) {
    let nb = Notebook::new();
    for name in ["a", "b", "c"] {
        nb.append_page(&kid(name, log), None).unwrap();
    }
    let owned = OwnedWidget::new(nb.clone());
    let placed = scene.place(&owned, Phase::Mapped);
    log.take();
    (nb, owned, placed)
}

fn nb_state(nb: &Notebook) -> String {
    format!("{} {}", nb.current_page(), public_kids(&nb.widget()))
}

#[test]
fn a_switch_page_handler_that_switches_again_nests_and_the_outer_switch_wins_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let log = Log::default();
        let (nb, _owned, _placed) = notebook(&scene, &log);
        let depth = Rc::new(Cell::new(0));
        let (sink, weak, d) = (log.clone(), nb.downgrade(), depth.clone());
        nb.connect_switch_page(move |r| {
            sink.push(&format!(
                "switch:{}:{}",
                r.page.widget_state().get_name(),
                r.index
            ));
            if r.index == 1 && d.replace(d.get() + 1) == 0 {
                if let Some(nb) = weak.upgrade() {
                    let _ = nb.set_current_page(2);
                }
            }
        });
        let _ = nb.set_current_page(1);
        let got = format!("{}|{}", log.take(), nb_state(&nb));
        assert_eq!(got, want("notebook switch-page switches again"));
    });
}

#[test]
fn a_page_removed_handler_that_removes_another_page_nests_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let log = Log::default();
        let (nb, _owned, _placed) = notebook(&scene, &log);
        let depth = Rc::new(Cell::new(0));
        let (sink, weak, d) = (log.clone(), nb.downgrade(), depth.clone());
        nb.connect_page_event(move |e| {
            if e.kind != NotebookPageEventKind::Removed {
                return;
            }
            sink.push(&format!(
                "removed:{}:{}",
                e.page.widget_state().get_name(),
                e.index
            ));
            if d.replace(d.get() + 1) == 0 {
                if let Some(nb) = weak.upgrade() {
                    if let Some(first) = nb.nth_page(0) {
                        let _ = nb.remove_page(first.id);
                    }
                }
            }
        });
        let last = nb.nth_page(2).unwrap().id;
        let _ = nb.remove_page(last);
        let got = format!("{}|{}", log.take(), nb_state(&nb));
        assert_eq!(got, want("notebook page-removed removes another"));
    });
}

#[test]
fn a_page_added_handler_that_prepends_a_page_nests_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let log = Log::default();
        let (nb, _owned, _placed) = notebook(&scene, &log);
        let z = kid("z", &log);
        let d = kid("d", &log);
        log.take();
        let depth = Rc::new(Cell::new(0));
        let (sink, weak, dd, zz) = (log.clone(), nb.downgrade(), depth.clone(), z.clone());
        nb.connect_page_event(move |e| {
            if e.kind != NotebookPageEventKind::Added {
                return;
            }
            sink.push(&format!(
                "added:{}:{}",
                e.page.widget_state().get_name(),
                e.index
            ));
            if dd.replace(dd.get() + 1) == 0 {
                if let Some(nb) = weak.upgrade() {
                    let _ = nb.prepend_page(&zz, None);
                }
            }
        });
        let _ = nb.append_page(&d, None);
        let got = format!("{}|{}", log.take(), nb_state(&nb));
        assert_eq!(got, want("notebook page-added adds another"));
    });
}

fn list(log: &Log) -> (ListBox, [ListBoxRow; 3]) {
    let list = ListBox::new();
    let rows = ["ra", "rb", "rc"].map(|name| {
        let row = ListBoxRow::new();
        row.widget().set_name(Some(name)).unwrap();
        row.widget().show().unwrap();
        list.insert(OwnedWidget::new(row.clone()), -1).unwrap();
        row
    });
    let sink = log.clone();
    list.connect_selected_rows_changed(move |_| sink.push("rows-changed"));
    (list, rows)
}

fn list_state(list: &ListBox) -> String {
    let selected = list
        .selected_row()
        .map_or("null".to_owned(), |r| r.widget().get_name().to_string());
    format!("{selected} {}", public_kids(&list.widget()))
}

#[test]
fn a_row_selected_handler_that_selects_another_row_nests_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let (list, rows) = list(&log);
        let _owned = OwnedWidget::new(list.clone());
        let depth = Rc::new(Cell::new(0));
        let (sink, weak, rc) = (log.clone(), list.downgrade(), rows[2].clone());
        list.connect_row_selected(move |r| {
            let name = r
                .as_ref()
                .map_or("null".to_owned(), |r| r.widget().get_name().to_string());
            sink.push(&format!("selected:{name}"));
            if r.is_some() && depth.replace(depth.get() + 1) == 0 {
                if let Some(list) = weak.upgrade() {
                    let _ = list.select_row(Some(&rc));
                }
            }
        });
        log.take();
        let _ = list.select_row(Some(&rows[1]));
        let got = format!("{}|{}", log.take(), list_state(&list));
        assert_eq!(got, want("listbox row-selected selects another"));
    });
}

#[test]
fn a_row_activated_handler_that_removes_its_row_unselects_it_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let (list, rows) = list(&log);
        let _owned = OwnedWidget::new(list.clone());
        let (sink, weak) = (log.clone(), list.downgrade());
        list.connect_row_activated(move |r| {
            sink.push(&format!("activated:{}", r.widget().get_name()));
            if let Some(list) = weak.upgrade() {
                let _ = list.remove(r);
            }
        });
        log.take();
        let _ = rows[1].activate();
        let got = format!("{}|{}", log.take(), list_state(&list));
        assert_eq!(got, want("listbox row-activated removes the row"));
    });
}

#[test]
fn a_selected_children_changed_handler_that_unselects_all_nests_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let flow = FlowBox::new();
        let _owned = OwnedWidget::new(flow.clone());
        let _ = flow.set_selection_mode(ListSelectionMode::Multiple);
        let kids = ["fa", "fb", "fc"].map(|name| {
            let c = FlowBoxChild::new();
            c.widget().set_name(Some(name)).unwrap();
            c.widget().show().unwrap();
            flow.insert(OwnedWidget::new(c.clone()), -1).unwrap();
            c
        });
        let depth = Rc::new(Cell::new(0));
        let (sink, weak) = (log.clone(), flow.downgrade());
        flow.connect_selected_children_changed(move |_| {
            sink.push("children-changed");
            if depth.replace(depth.get() + 1) == 0 {
                if let Some(flow) = weak.upgrade() {
                    let _ = flow.unselect_all();
                }
            }
        });
        log.take();
        let _ = flow.select_child(&kids[1]);
        let got = format!("{}|{}", log.take(), flow.selected_children().len());
        assert_eq!(got, want("flowbox selected-children-changed unselects all"));
    });
}

#[test]
fn a_visible_child_notify_handler_that_switches_again_nests_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let stack = Stack::new();
        let _owned = OwnedWidget::new(stack.clone());
        let ids: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                stack
                    .add_named(kid(name, &log), (*name).to_owned())
                    .unwrap()
            })
            .collect();
        let depth = Rc::new(Cell::new(0));
        let (sink, weak, b, c) = (log.clone(), stack.downgrade(), ids[1], ids[2]);
        stack
            .widget()
            .connect_notify(Some("visible-child"), move |_| {
                let Some(stack) = weak.upgrade() else { return };
                let visible = stack.visible_child();
                let name = visible
                    .as_ref()
                    .map_or("null".to_owned(), |v| v.widget.get_name().to_string());
                sink.push(&format!("visible:{name}"));
                if visible.is_some_and(|v| v.id == b) && depth.replace(depth.get() + 1) == 0 {
                    let _ = stack.set_visible_child(c);
                }
            });
        log.take();
        let _ = stack.set_visible_child(ids[1]);
        let name = stack.visible_child_name().unwrap_or_default();
        let got = format!("{}|{name}", log.take());
        assert_eq!(got, want("stack visible-child notify switches again"));
    });
}

#[test]
fn an_expanded_notify_handler_that_collapses_the_expander_nests_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let e = Expander::new(Some("E")).unwrap();
        let _owned = OwnedWidget::new(e.clone());
        let (sink, weak) = (log.clone(), e.downgrade());
        e.widget().connect_notify(Some("expanded"), move |_| {
            let Some(e) = weak.upgrade() else { return };
            let expanded = e.expanded();
            sink.push(&format!("expanded:{}", i32::from(expanded)));
            if expanded {
                let _ = e.set_expanded(false);
            }
        });
        let _ = e.set_expanded(true);
        let got = format!("{}|{}", log.take(), i32::from(e.expanded()));
        assert_eq!(got, want("expander expanded notify collapses"));
    });
}

#[test]
fn a_child_notify_handler_that_reorders_another_child_nests_like_gtk() {
    on_scenario_stack(|| {
        let quiet = Log::default();
        let log = Log::default();
        let bx = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let _owned = OwnedWidget::new(bx.clone());
        let a = kid("a", &quiet);
        let b = hex_toolkit::widget::WidgetState::new();
        b.set_name(Some("b")).unwrap();
        b.show().unwrap();
        let c = kid("c", &log);
        bx.pack_start(a, false, true, 0).unwrap();
        let b_id = bx
            .pack_start(OwnedWidget::new(b.clone()), false, true, 0)
            .unwrap();
        let c_id = bx.pack_start(c, false, true, 0).unwrap();
        let depth = Rc::new(Cell::new(0));
        let (sink, weak) = (log.clone(), bx.downgrade());
        b.connect_child_notify(move |n| {
            sink.push(&format!("c:b:{}", n.property));
            if depth.replace(depth.get() + 1) == 0 {
                if let Some(bx) = weak.upgrade() {
                    let _ = bx.reorder_child(c_id, 0);
                }
            }
        })
        .unwrap();
        log.take();
        let packing = WidgetBoxPacking {
            expand: true,
            ..WidgetBoxPacking::default()
        };
        let _ = bx.set_child_packing(b_id, packing);
        let got = format!("{}|{}", log.take(), public_kids(&bx.widget()));
        assert_eq!(got, want("box child-notify reorders another child"));
    });
}

#[test]
fn a_position_notify_handler_that_moves_the_divider_nests_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let paned = Paned::new(WidgetLayoutAxis::Horizontal);
        let _owned = OwnedWidget::new(paned.clone());
        let (sink, weak) = (log.clone(), paned.downgrade());
        paned.widget().connect_notify(Some("position"), move |_| {
            let Some(paned) = weak.upgrade() else { return };
            let position = paned.position();
            sink.push(&format!("position:{position}"));
            if position == 30 {
                let _ = paned.set_position(10);
            }
        });
        let _ = paned.set_position(30);
        let got = format!("{}|{}", log.take(), paned.position());
        assert_eq!(got, want("paned position notify moves the divider"));
    });
}
