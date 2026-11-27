//! Module: hex_toolkit.tests.verify_gtk.k05.selection
//! Purpose: Sweep the GtkTreeSelection members (modes, queries, path, iterator, range and bulk
//! selection, the select function, collapse of a selected row) through every view phase
//! against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh view over the probes' tree store placed in the phase
//! (probes/selection.out from V/probes/gtk-k05/selection.c) and prints the result, the selected
//! paths and the number of changed emissions. Mapping focuses the view, whose
//! gtk_tree_view_focus_to_cursor selects row 0 first.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{name_column, path, show_path, tree_store};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::column_store::{ColumnIter, ColumnModel};
use hex_toolkit::tree_view::{TreeSelection, TreeView};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/selection.out");
const KEY_FIELDS: usize = 2;
/// Destroyed rows (terminal destroy): the destroyed view's selection refuses a select function
/// and mode changes and emits nothing (GTK stores the function and crashes on the mode).
const DESTROYED_ROWS: [(&str, &str); 4] = [
    ("set_mode none", "single 0|none|0"),
    ("set_mode single", "single 0|none|0"),
    ("set_mode browse", "single 0|none|0"),
    ("set_select_function", "null 0|none|0"),
];

struct Subject {
    view: TreeView,
    selection: TreeSelection,
    model: ColumnModel,
    changed: Rc<Cell<u32>>,
}

impl Subject {
    fn iter(&self, text: &str) -> ColumnIter {
        let mut iter = ColumnIter::invalid();
        let _ = self.model.get_iter_from_string(&mut iter, text);
        iter
    }

    fn count(&self) -> usize {
        self.selection.count_selected_rows()
    }

    fn multiple(&self) {
        let _ = self.selection.set_mode(ListSelectionMode::Multiple);
    }

    fn select(&self, text: &str) {
        let _ = self.selection.select_path(&path(text));
    }

    fn reset(&self) {
        self.changed.set(0);
    }

    fn mode(&self) -> &'static str {
        mode_nick(self.selection.get_mode())
    }
}

fn mode_nick(mode: ListSelectionMode) -> &'static str {
    match mode {
        ListSelectionMode::None => "none",
        ListSelectionMode::Single => "single",
        ListSelectionMode::Browse => "browse",
        ListSelectionMode::Multiple => "multiple",
    }
}

fn selected(selection: &TreeSelection) -> String {
    let mut paths = Vec::new();
    let _ = selection.selected_foreach(|_, path, _| paths.push(show_path(Some(path))));
    if paths.is_empty() {
        "none".to_owned()
    } else {
        paths.join(",")
    }
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_mode", |s| s.mode().to_owned()),
        ("count_selected_rows", |s| s.count().to_string()),
        ("get_selected", |s| match s.selection.get_selected() {
            Ok(Some((model, iter))) => format!(
                "1 {} model",
                model.get_string_from_iter(&iter).unwrap_or_default()
            ),
            Ok(None) => "0 null model".to_owned(),
            Err(_) => "0 null null".to_owned(),
        }),
        ("get_selected multiple", |s| {
            s.multiple();
            s.reset();
            u8::from(matches!(s.selection.get_selected(), Ok(Some(_)))).to_string()
        }),
        ("get_selected_rows", |s| {
            match s.selection.get_selected_rows() {
                Ok((model, rows)) => format!(
                    "{} {}",
                    rows.len(),
                    if model.is_some() { "model" } else { "null" }
                ),
                Err(_) => "0 null".to_owned(),
            }
        }),
        ("select_path", |s| {
            s.select("1");
            s.count().to_string()
        }),
        ("select_path hidden", |s| {
            s.select("0:0");
            s.count().to_string()
        }),
        ("select_path invalid", |s| {
            s.select("7");
            s.count().to_string()
        }),
        ("unselect_path", |s| {
            s.select("1");
            s.reset();
            let _ = s.selection.unselect_path(&path("1"));
            s.count().to_string()
        }),
        ("select_iter", |s| {
            let iter = s.iter("1");
            let _ = s.selection.select_iter(&iter);
            format!(
                "{} {}",
                u8::from(s.selection.iter_is_selected(&iter)),
                s.count()
            )
        }),
        ("unselect_iter", |s| {
            let iter = s.iter("1");
            let _ = s.selection.select_iter(&iter);
            s.reset();
            let _ = s.selection.unselect_iter(&iter);
            u8::from(s.selection.iter_is_selected(&iter)).to_string()
        }),
        ("path_is_selected", |s| {
            s.select("1");
            let is = |text| u8::from(s.selection.path_is_selected(&path(text)).unwrap_or(false));
            format!("{} {}", is("1"), is("0"))
        }),
        ("select_all single", |s| {
            let _ = s.selection.select_all();
            s.count().to_string()
        }),
        ("select_all", |s| {
            s.multiple();
            s.reset();
            let _ = s.selection.select_all();
            s.count().to_string()
        }),
        ("select_all expanded", |s| {
            s.multiple();
            let _ = s.view.expand_all();
            s.reset();
            let _ = s.selection.select_all();
            s.count().to_string()
        }),
        ("unselect_all", |s| {
            s.multiple();
            let _ = s.selection.select_all();
            s.reset();
            let _ = s.selection.unselect_all();
            let _ = s.selection.unselect_all();
            s.count().to_string()
        }),
        ("select_range", |s| {
            s.multiple();
            s.reset();
            let _ = s.selection.select_range(&path("0"), &path("1"));
            s.count().to_string()
        }),
        ("select_range single", |s| {
            let _ = s.selection.select_range(&path("0"), &path("1"));
            s.count().to_string()
        }),
        ("unselect_range", |s| {
            s.multiple();
            let _ = s.selection.select_all();
            s.reset();
            let _ = s.selection.unselect_range(&path("1"), &path("1"));
            s.count().to_string()
        }),
        ("set_mode none", |s| {
            s.select("1");
            s.reset();
            let _ = s.selection.set_mode(ListSelectionMode::None);
            format!("{} {}", s.mode(), s.count())
        }),
        ("set_mode single", |s| {
            s.multiple();
            let _ = s.selection.select_all();
            s.select("1");
            s.reset();
            let _ = s.selection.set_mode(ListSelectionMode::Single);
            format!("{} {}", s.mode(), s.count())
        }),
        ("set_mode browse", |s| {
            s.reset();
            let _ = s.selection.set_mode(ListSelectionMode::Browse);
            format!("{} {}", s.mode(), s.count())
        }),
        ("selected_foreach", |s| {
            s.multiple();
            let _ = s.selection.select_all();
            s.reset();
            selected(&s.selection)
        }),
        ("set_select_function", |s| {
            let refuse: hex_toolkit::tree_view::TreeSelectFunction = Rc::new(|_, _, _, _, _| false);
            s.selection.set_select_function(Some(refuse), None);
            s.select("1");
            let function = if s.selection.get_select_function().is_some() {
                "func"
            } else {
                "null"
            };
            format!("{function} {}", s.count())
        }),
        ("get_tree_view", |s| {
            if s.selection.get_tree_view().is_some() {
                "view"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("collapse selected child", |s| {
            let _ = s.view.expand_all();
            s.select("0:1");
            s.reset();
            let _ = s.view.collapse_row(&path("0"));
            s.count().to_string()
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let store = tree_store();
                let model = store.model().clone();
                let view = TreeView::new_with_model(&model).unwrap();
                view.append_column(&name_column("Name")).unwrap();
                let selection = view.get_selection();
                let changed = Rc::new(Cell::new(0));
                let counter = changed.clone();
                selection.connect_changed(move |_| counter.set(counter.get() + 1));
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                let subject = Subject {
                    view,
                    selection,
                    model,
                    changed,
                };
                subject.reset();
                let result = run(&subject);
                let got = format!(
                    "{result}|{}|{}",
                    selected(&subject.selection),
                    subject.changed.get()
                );
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_selection_queries_act_like_gtk_in_every_phase() {
    sweep_members(
        "selection queries",
        &[
            "get_mode",
            "count_selected_rows",
            "get_selected",
            "get_selected multiple",
            "get_selected_rows",
            "path_is_selected",
            "selected_foreach",
            "get_tree_view",
        ],
    );
}

#[test]
fn tree_selection_path_and_iterator_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "selection paths and iterators",
        &[
            "select_path",
            "select_path hidden",
            "select_path invalid",
            "unselect_path",
            "select_iter",
            "unselect_iter",
            "set_select_function",
            "collapse selected child",
        ],
    );
}

#[test]
fn tree_selection_bulk_range_and_mode_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "selection bulk, range and mode",
        &[
            "select_all single",
            "select_all",
            "select_all expanded",
            "unselect_all",
            "select_range",
            "select_range single",
            "unselect_range",
            "set_mode none",
            "set_mode single",
            "set_mode browse",
        ],
    );
}
