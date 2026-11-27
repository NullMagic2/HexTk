//! Module: hex_toolkit.tests.verify_gtk.k05.extra
//! Purpose: Check model swaps on GtkTreeView and GtkIconView, the icon view following model
//! changes and handlers that mutate it mid-emission, column header sort clicks, and the
//! filter's visible column and modify function, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/extra.out (V/probes/gtk-k05/extra.c). Lists hold
//! (name, number, flag) rows with the flag set on even rows; views are mapped in the scene.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{iter_at, name_column, path, show_path, text, tree_store};
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnSortColumn, ColumnType,
    ColumnValue,
};
use hex_toolkit::icon_view::IconView;
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/extra.out");
const ABCD: [&str; 4] = ["a", "b", "c", "d"];
const BCA: [&str; 3] = ["b", "c", "a"];
const SEARCH_COLUMN: i32 = 1;
const MODIFY_SCALE: i32 = 10;

fn list(names: &[&str]) -> ColumnListStore {
    let store =
        ColumnListStore::new(&[ColumnType::String, ColumnType::I32, ColumnType::Bool]).unwrap();
    for (index, name) in names.iter().enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (0, text(name)),
                    (1, ColumnValue::I32(index as i32)),
                    (2, ColumnValue::Bool(index % 2 == 0)),
                ],
            )
            .unwrap();
    }
    store
}

fn names(model: &ColumnModel) -> String {
    let mut out = Vec::new();
    let _ = model.foreach(|m, _, iter| {
        out.push(crate::gtk_k05_support::name_at(m, iter));
        false
    });
    out.join(",")
}

fn listed(items: Vec<String>) -> String {
    if items.is_empty() {
        "none".to_owned()
    } else {
        items.join(",")
    }
}

fn view_state(view: &TreeView) -> String {
    let cursor = view.get_cursor().ok().and_then(|(p, _)| p);
    let mut expanded = Vec::new();
    let _ = view.map_expanded_rows(|_, p| expanded.push(show_path(Some(p))));
    let mut selected = Vec::new();
    let _ = view
        .get_selection()
        .selected_foreach(|_, p, _| selected.push(show_path(Some(p))));
    format!(
        "cursor={} expanded={} selected={}",
        show_path(cursor.as_ref()),
        listed(expanded),
        listed(selected)
    )
}

fn icon_state(view: &IconView) -> String {
    let cursor = view.get_cursor().ok().and_then(|(p, _)| p);
    let mut selected = Vec::new();
    let _ = view.selected_foreach(|_, p| selected.push(show_path(Some(p))));
    format!(
        "cursor={} selected={}",
        show_path(cursor.as_ref()),
        listed(selected)
    )
}

fn counter() -> (Rc<Cell<u32>>, Rc<Cell<u32>>) {
    let count = Rc::new(Cell::new(0));
    (count.clone(), count)
}

#[test]
fn tree_view_model_swaps_reset_cursor_expansion_and_selection_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("tree view model swap");
        let view = TreeView::new_with_model(tree_store().model()).unwrap();
        view.append_column(&name_column("Name")).unwrap();
        let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        let _ = view.expand_all();
        let _ = view.set_cursor(&path("0:1"), None, false);
        let _ = view.set_search_column(SEARCH_COLUMN);
        let (cursor_changes, sink) = counter();
        view.connect_cursor_changed(move |_| sink.set(sink.get() + 1));
        let (selection_changes, sink) = counter();
        view.get_selection()
            .connect_changed(move |_| sink.set(sink.get() + 1));
        let notes = Notes::watch(&view.widget());
        let fresh = list(&ABCD);
        let _ = view.set_model(Some(fresh.model()));
        let got = format!(
            "{} {}|{} {} {}",
            view_state(&view),
            view.get_search_column(),
            cursor_changes.get(),
            selection_changes.get(),
            notes.take()
        );
        sweep.check(
            "set_model",
            "new",
            got.as_str(),
            table.want("swap|view new model"),
        );
        let _ = view.set_model(None);
        let got = format!(
            "{} {} {}|{} {} {}",
            view_state(&view),
            view.get_search_column(),
            view.get_n_columns(),
            cursor_changes.get(),
            selection_changes.get(),
            notes.take()
        );
        sweep.check(
            "set_model",
            "none",
            got.as_str(),
            table.want("swap|view no model"),
        );
        sweep.finish();
    });
}

fn icon_view(scene: &Scene, store: &ColumnListStore) -> (IconView, Placed) {
    let view = IconView::new_with_model(store.model()).unwrap();
    view.set_text_column(0).unwrap();
    view.set_selection_mode(ListSelectionMode::Multiple)
        .unwrap();
    let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
    (view, placed)
}

#[test]
fn icon_view_model_swaps_reset_cursor_and_selection_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("icon view model swap");
        let store = list(&ABCD);
        let (view, _placed) = icon_view(&scene, &store);
        let _ = view.set_cursor(&path("1"), None, false);
        let _ = view.select_path(&path("1"));
        let _ = view.select_path(&path("2"));
        let (changes, sink) = counter();
        view.connect_selection_changed(move |_| sink.set(sink.get() + 1));
        let notes = Notes::watch(&view.widget());
        let other = list(&BCA);
        let _ = view.set_model(Some(other.model()));
        let got = format!(
            "{} {}|{} {}",
            icon_state(&view),
            view.get_text_column(),
            changes.get(),
            notes.take()
        );
        sweep.check(
            "set_model",
            "new",
            got.as_str(),
            table.want("swap|icon new model"),
        );
        let _ = view.set_model(None);
        let got = format!(
            "{} {}|{} {}",
            icon_state(&view),
            view.get_text_column(),
            changes.get(),
            notes.take()
        );
        sweep.check(
            "set_model",
            "none",
            got.as_str(),
            table.want("swap|icon no model"),
        );
        sweep.finish();
    });
}

type Act = fn(&ColumnListStore);

#[test]
fn icon_view_cursor_and_selection_follow_model_changes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("icon view follows its model");
        let rows: [(&str, Act); 6] = [
            ("remove cursor item", |s| {
                let _ = s.remove(&mut iter_at(s.model(), "1"));
            }),
            ("remove first", |s| {
                let _ = s.remove(&mut iter_at(s.model(), "0"));
            }),
            ("insert first", |s| {
                let values = [
                    (0, text("n")),
                    (1, ColumnValue::I32(9)),
                    (2, ColumnValue::Bool(false)),
                ];
                let _ = s.insert_with_values(0, &values);
            }),
            ("reorder", |s| {
                let _ = s.reorder(&[3, 2, 1, 0]);
            }),
            ("clear", |s| {
                let _ = s.clear();
            }),
            ("change selected", |s| {
                let _ = s.set(&iter_at(s.model(), "2"), &[(0, text("z"))]);
            }),
        ];
        for (name, act) in rows {
            let store = list(&ABCD);
            let (view, _placed) = icon_view(&scene, &store);
            let _ = view.set_cursor(&path("1"), None, false);
            let _ = view.select_path(&path("1"));
            let _ = view.select_path(&path("2"));
            let (changes, sink) = counter();
            view.connect_selection_changed(move |_| sink.set(sink.get() + 1));
            act(&store);
            let got = format!("{}|{}", icon_state(&view), changes.get());
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("iconfollow|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_handlers_mutating_the_view_mid_emission_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("re-entrant icon view handlers");

        let log = Rc::new(RefCell::new(Vec::new()));
        let store = list(&ABCD);
        let (view, _placed) = icon_view(&scene, &store);
        let (sink, once) = (log.clone(), Rc::new(Cell::new(0)));
        view.connect_selection_changed(move |v| {
            let count = v.get_selected_items().map_or(0, |items| items.len());
            sink.borrow_mut().push(format!("selection-changed:{count}"));
            if once.replace(once.get() + 1) == 0 {
                let _ = v.select_path(&path("3"));
            }
        });
        let _ = view.select_path(&path("1"));
        let got = format!("{}|{}", log.borrow().join(","), icon_state(&view));
        let want = table.want("iconreenter|selection-changed selects");
        sweep.check("selection-changed selects", "mapped", got.as_str(), want);

        let log = Rc::new(RefCell::new(Vec::new()));
        let store = list(&ABCD);
        let (view, _placed) = icon_view(&scene, &store);
        let (sink, owner) = (log.clone(), store.clone());
        view.connect_item_activated(move |event| {
            let at: hex_toolkit::tree_path::TreePath = event.path.clone();
            sink.borrow_mut()
                .push(format!("item-activated:{}", show_path(Some(&at))));
            let mut iter = ColumnIter::invalid();
            if owner.get_iter(&mut iter, &at).unwrap_or(false) {
                let _ = owner.remove(&mut iter);
            }
        });
        let _ = view.item_activated(&path("1"));
        let got = format!("{}|{}", log.borrow().join(","), names(store.model()));
        let want = table.want("iconreenter|item-activated removes");
        sweep.check("item-activated removes", "mapped", got.as_str(), want);

        let log = Rc::new(RefCell::new(Vec::new()));
        let store = list(&ABCD);
        let (view, _placed) = icon_view(&scene, &store);
        let (sink, once) = (log.clone(), Rc::new(Cell::new(0)));
        view.connect_selection_changed(move |v| {
            sink.borrow_mut().push("selection-changed".to_owned());
            if once.replace(once.get() + 1) == 0 {
                v.widget().destroy();
            }
        });
        let _ = view.select_path(&path("1"));
        let got = format!(
            "{}|{}",
            log.borrow().join(","),
            u8::from(view.widget().is_in_destruction())
        );
        let want = table.want("iconreenter|selection-changed destroys");
        sweep.check("selection-changed destroys", "mapped", got.as_str(), want);
        sweep.finish();
    });
}

#[test]
fn tree_column_header_clicks_cycle_the_sort_order_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("column sort clicks");
        let store = list(&BCA);
        let view = TreeView::new_with_model(store.model()).unwrap();
        let column = name_column("Name");
        view.append_column(&column).unwrap();
        let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        let _ = column.set_sort_column_id(0);
        for click in 0..3 {
            let _ = column.clicked();
            let selection = store.get_sort_column_id();
            let (real, id) = match selection.column {
                ColumnSortColumn::Column(column) => (1, column as i64),
                ColumnSortColumn::Default => (0, -1),
                ColumnSortColumn::Unsorted => (0, -2),
            };
            let order = |o: TreeSortOrder| u8::from(o == TreeSortOrder::Descending);
            let got = format!(
                "{real} {id} {}|{} {} {}",
                order(selection.order),
                u8::from(column.get_sort_indicator()),
                order(column.get_sort_order()),
                names(store.model())
            );
            let key = format!("sort|click {click}");
            sweep.check(
                "clicked",
                &format!("click {click}"),
                got.as_str(),
                table.want(&key),
            );
        }
        sweep.finish();
    });
}

#[test]
fn tree_model_filter_visible_column_and_modify_function_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("filter visible column and modify");
        let child = list(&ABCD);
        let filter = ColumnModelFilter::new(child.model(), None).unwrap();
        let _ = filter.set_visible_column(2);
        let count = filter.iter_n_children(None).map_or(-1, |n| n as i64);
        let got = format!("{}|{count}", names(filter.model()));
        sweep.check(
            "set_visible_column",
            "filter",
            got.as_str(),
            table.want("filter|visible column"),
        );
        let _ = child.set(
            &iter_at(child.model(), "1"),
            &[(2, ColumnValue::Bool(true))],
        );
        let count = filter.iter_n_children(None).map_or(-1, |n| n as i64);
        let want = table.want("filter|visible column set");
        sweep.check(
            "visible column set",
            "filter",
            count.to_string().as_str(),
            want,
        );
        let modified = ColumnModelFilter::new(child.model(), None).unwrap();
        let source = child.clone();
        let _ = modified.set_modify_func(
            &[ColumnType::String, ColumnType::I32],
            move |m, iter, column| {
                let filter = ColumnModelFilter::from_model(m).unwrap();
                let child_iter = filter.convert_iter_to_child_iter(iter).unwrap();
                let name = crate::gtk_k05_support::name_at(source.model(), &child_iter);
                let number = match source.get_value(&child_iter, 1) {
                    Ok(ColumnValue::I32(number)) => number,
                    _ => 0,
                };
                if column == 0 {
                    text(&format!("{name}{number}"))
                } else {
                    ColumnValue::I32(number * MODIFY_SCALE)
                }
            },
        );
        let mut rows = Vec::new();
        let _ = modified.foreach(|m, _, iter| {
            let name = crate::gtk_k05_support::name_at(m, iter);
            let number = match m.get_value(iter, 1) {
                Ok(ColumnValue::I32(number)) => number,
                _ => -1,
            };
            rows.push(format!("{name}:{number}"));
            false
        });
        let got = format!("{}|{}", rows.join(","), modified.get_n_columns());
        sweep.check(
            "set_modify_func",
            "filter",
            got.as_str(),
            table.want("filter|modify func"),
        );
        sweep.finish();
    });
}
