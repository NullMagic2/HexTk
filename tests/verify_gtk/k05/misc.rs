//! Module: hex_toolkit.tests.verify_gtk.k05.misc
//! Purpose: Check row separators (never focused, selected or given the cursor), the selection's
//! select function (its calls and refusals) and the "events" notifications of drag sites and
//! the tooltip column, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/separators.out and probes/drag_events.out
//! (V/probes/gtk-k05/separators.c, drag_events.c): a mapped view over "-" "a" "-" "b", and a
//! bare widget or view whose notify names are recorded.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{name_column, path, show_path, text};
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnType};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags};
use hex_toolkit::tree_view::{TreeSelectFunction, TreeView};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const SEPARATORS: &str = include_str!("probes/separators.out");
const DRAGS: &str = include_str!("probes/drag_events.out");
const ROWS: [&str; 4] = ["-", "a", "-", "b"];
/// GDK_BUTTON1_MASK.
const BUTTON1_MASK: u32 = 1 << 8;

fn rows() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ROWS {
        store.insert_with_values(-1, &[(0, text(name))]).unwrap();
    }
    store
}

fn view(scene: &Scene, separators: bool) -> (TreeView, Placed) {
    let view = TreeView::new_with_model(rows().model()).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    if separators {
        let function = Rc::new(|model: &ColumnModel, iter: &ColumnIter| {
            crate::gtk_k05_support::name_at(model, iter) == "-"
        });
        view.set_row_separator_func(Some(function)).unwrap();
    }
    let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
    (view, placed)
}

fn cursor(view: &TreeView) -> String {
    show_path(view.get_cursor().ok().and_then(|(p, _)| p).as_ref())
}

fn selected(view: &TreeView) -> String {
    let mut paths = Vec::new();
    let _ = view
        .get_selection()
        .selected_foreach(|_, p, _| paths.push(show_path(Some(p))));
    if paths.is_empty() {
        "none".to_owned()
    } else {
        paths.join(",")
    }
}

#[test]
fn tree_view_separator_rows_take_no_cursor_or_selection_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(SEPARATORS, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("separator rows");
        let (view, _placed) = view(&scene, true);
        let selection = view.get_selection();
        let mut check = |step: &str, got: String| {
            sweep.check(
                step,
                "mapped",
                got.as_str(),
                table.want(&format!("separator|{step}")),
            );
        };
        check(
            "initial focus",
            format!("{} {}", cursor(&view), selected(&view)),
        );
        let _ = selection.unselect_all();
        let _ = selection.select_path(&path("0"));
        check("select_path", selected(&view));
        let _ = view.set_cursor(&path("2"), None, false);
        check(
            "set_cursor",
            format!("{} {}", cursor(&view), selected(&view)),
        );
        let _ = view.set_cursor(&path("3"), None, false);
        check(
            "set_cursor row",
            format!("{} {}", cursor(&view), selected(&view)),
        );
        let _ = selection.set_mode(ListSelectionMode::Multiple);
        let _ = selection.select_all();
        check("select_all", selected(&view));
        let function = if view.get_row_separator_func().is_some() {
            "func"
        } else {
            "null"
        };
        check("get_func", function.to_owned());
        let _ = view.set_row_separator_func(None);
        let _ = selection.select_path(&path("0"));
        check("unset func", selected(&view));
        sweep.finish();
    });
}

#[test]
fn tree_selection_select_function_vets_each_change_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(SEPARATORS, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("select function");
        let (view, _placed) = view(&scene, false);
        let selection = view.get_selection();
        let _ = selection.unselect_all();
        let log = Rc::new(RefCell::new(Vec::new()));
        let sink = log.clone();
        let function: TreeSelectFunction = Rc::new(move |_, _, p, current, _| {
            let at = show_path(Some(p));
            sink.borrow_mut()
                .push(format!("{at}:{}", u8::from(current)));
            !(current && at == "1")
        });
        selection.set_select_function(Some(function), None);
        let mut check = |step: &str| {
            let calls = std::mem::take(&mut *log.borrow_mut()).join(",");
            let got = format!("{calls}|{}", selected(&view));
            sweep.check(
                step,
                "mapped",
                got.as_str(),
                table.want(&format!("selectfn|{step}")),
            );
        };
        let _ = selection.select_path(&path("1"));
        check("select");
        let _ = selection.unselect_path(&path("1"));
        check("unselect refused");
        let _ = selection.select_path(&path("3"));
        check("select other single");
        let _ = selection.set_mode(ListSelectionMode::Multiple);
        log.borrow_mut().clear();
        let _ = selection.select_all();
        check("select_all");
        let _ = selection.unselect_all();
        check("unselect_all");
        let _ = selection.select_range(&path("0"), &path("2"));
        check("select_range");
        sweep.finish();
    });
}

fn targets(flags: u8) -> [SelectionTargetEntry; 1] {
    let flags = SelectionTargetFlags::new(flags).unwrap();
    [SelectionTargetEntry::new("x", flags, 0).unwrap()]
}

#[test]
fn drag_sites_and_tooltip_columns_notify_events_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(DRAGS, 2);
        let mut sweep = Sweep::new("drag site events");
        let copy = GdkDragActions::new([GdkDragAction::Copy]);
        let widget = WidgetState::new();
        let notes = Notes::watch(&widget);
        let entries = targets(SelectionTargetFlags::SAME_WIDGET);
        let mut check = |key: &str, got: String| {
            let (member, step) = key.split_once('|').unwrap_or((key, ""));
            sweep.check(member, step, got.as_str(), table.want(key));
        };
        let _ = widget.drag_source_set(BUTTON1_MASK, &entries, copy);
        check("source_set|first", notes.take());
        let _ = widget.drag_source_set(BUTTON1_MASK, &entries, copy);
        check("source_set|second", notes.take());
        let defaults = hex_toolkit::widget::WidgetDragDefaults::ALL;
        let _ = widget.drag_dest_set(defaults, Some(&entries), copy);
        check("dest_set|first", notes.take());
        let _ = widget.drag_source_unset();
        check("source_unset|first", notes.take());
        let view = TreeView::new().unwrap();
        let notes = Notes::watch(&view.widget());
        let _ = view.set_reorderable(true);
        check("reorderable|on", notes.take());
        let _ = view.set_reorderable(false);
        check("reorderable|off", notes.take());
        let _ = view.enable_model_drag_source(BUTTON1_MASK, &entries, copy);
        check("enable_model_drag_source|first", notes.take());
        let _ = view.enable_model_drag_dest(&entries, copy);
        check("enable_model_drag_dest|first", notes.take());
        let _ = view.unset_rows_drag_source();
        check("unset_rows_drag_source|first", notes.take());
        let _ = view.set_tooltip_column(0);
        check("set_tooltip_column|direct", notes.take());
        sweep.finish();
    });
}
