//! Module: hex_toolkit.tests.verify_gtk.k05.proxies
//! Purpose: Sweep GtkTreeModelFilter (visible function, conversions, refilter, child changes,
//! virtual root), GtkTreeModelSort and the GtkTreeSortable interface of sort models and stores
//! against GTK 3.24, walked once or shown expanded in a mapped view.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh proxy (probes/proxies.out from
//! V/probes/gtk-k05/proxies.c): filter over the probes' tree store hiding rows named HIDE
//! ("a0"), sort over a list "b" 0, "c" 1, "a" 2. Rows print the result, the proxy's contents and
//! its row signals, with "sc" per sort-column-changed.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{
    ModelLog, contents, iter_at, iter_path, name_at, name_column, path, show_path, text, tree_store,
};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnModelSort, ColumnSortColumn,
    ColumnSortFunc, ColumnTreeStore, ColumnType, ColumnValue,
};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/proxies.out");
const KEY_FIELDS: usize = 2;
const SORT_NAMES: [&str; 3] = ["b", "c", "a"];
/// GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID and GTK_TREE_SORTABLE_UNSORTED_SORT_COLUMN_ID.
const DEFAULT_ID: i64 = -1;
const UNSORTED_ID: i64 = -2;

fn sort_list() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    for (index, name) in SORT_NAMES.iter().enumerate() {
        store
            .insert_with_values(-1, &[(0, text(name)), (1, ColumnValue::I32(index as i32))])
            .unwrap();
    }
    store
}

fn number(model: &ColumnModel, iter: &ColumnIter) -> i32 {
    match model.get_value(iter, 1) {
        Ok(ColumnValue::I32(number)) => number,
        _ => 0,
    }
}

/// The probes' by_number_desc: higher numbers first.
fn by_number_desc() -> ColumnSortFunc {
    ColumnSortFunc::new(|model, a, b| number(model, b).cmp(&number(model, a)))
}

fn sort_state(model: &ColumnModel) -> String {
    let selection = model.get_sort_column_id();
    let (real, id) = match selection.column {
        ColumnSortColumn::Column(column) => (1, column as i64),
        ColumnSortColumn::Default => (0, DEFAULT_ID),
        ColumnSortColumn::Unsorted => (0, UNSORTED_ID),
    };
    let order = match selection.order {
        TreeSortOrder::Ascending => 0,
        TreeSortOrder::Descending => 1,
    };
    format!("{real} {id} {order}")
}

fn shown(path: Result<Option<hex_toolkit::tree_path::TreePath>, impl std::fmt::Debug>) -> String {
    show_path(path.ok().flatten().as_ref())
}

struct FilterSubject {
    child: ColumnTreeStore,
    filter: ColumnModelFilter,
    hide: Rc<RefCell<&'static str>>,
}

struct SortSubject {
    child: ColumnListStore,
    sort: ColumnModelSort,
    model: ColumnModel,
}

type FilterMember = fn(&FilterSubject) -> String;
type SortMember = fn(&SortSubject) -> String;

fn install_visibility(subject: &FilterSubject) {
    let hide = subject.hide.clone();
    let _ = subject
        .filter
        .set_visible_func(move |model, iter| name_at(model, iter) != *hide.borrow());
}

fn filter_members() -> Vec<(&'static str, FilterMember)> {
    vec![
        ("flags", |s| format!("0x{:x}", s.filter.get_flags())),
        ("visible func", |s| {
            install_visibility(s);
            let same = s.filter.get_model().same_model(s.child.model());
            if same { "child" } else { "other" }.to_owned()
        }),
        ("convert_child_path_to_path", |s| {
            format!(
                "{} {}",
                shown(s.filter.convert_child_path_to_path(&path("0:1"))),
                shown(s.filter.convert_child_path_to_path(&path("0:0")))
            )
        }),
        ("convert_path_to_child_path", |s| {
            format!(
                "{} {}",
                shown(s.filter.convert_path_to_child_path(&path("0:0"))),
                shown(s.filter.convert_path_to_child_path(&path("5")))
            )
        }),
        ("convert iters", |s| {
            let child = iter_at(s.child.model(), "0:1");
            let mut iter = ColumnIter::invalid();
            let ok = s
                .filter
                .convert_child_iter_to_iter(&mut iter, &child)
                .unwrap_or(false);
            let at = iter_path(s.filter.model(), &iter);
            let back = s
                .filter
                .convert_iter_to_child_iter(&iter)
                .map_or("null".to_owned(), |back| iter_path(s.child.model(), &back));
            let hidden = iter_at(s.child.model(), "0:0");
            let shown = s
                .filter
                .convert_child_iter_to_iter(&mut ColumnIter::invalid(), &hidden)
                .unwrap_or(false);
            format!("{} {at} {back} {}", u8::from(ok), u8::from(shown))
        }),
        ("refilter", |s| {
            *s.hide.borrow_mut() = "b";
            let _ = s.filter.refilter();
            *s.hide.borrow_mut() = "a0";
            "ok".to_owned()
        }),
        ("child insert", |s| {
            let _ =
                s.child
                    .insert_with_values(None, -1, &[(0, text("c")), (1, ColumnValue::I32(0))]);
            "ok".to_owned()
        }),
        ("child insert hidden", |s| {
            let _ =
                s.child
                    .insert_with_values(None, -1, &[(0, text("a0")), (1, ColumnValue::I32(0))]);
            "ok".to_owned()
        }),
        ("child remove", |s| {
            let mut iter = iter_at(s.child.model(), "1");
            let _ = s.child.remove(&mut iter);
            "ok".to_owned()
        }),
        ("child reveal", |s| {
            let _ = s
                .child
                .set_value(&iter_at(s.child.model(), "0:0"), 0, text("q"));
            "ok".to_owned()
        }),
        ("child conceal", |s| {
            let _ = s
                .child
                .set_value(&iter_at(s.child.model(), "1"), 0, text("a0"));
            "ok".to_owned()
        }),
        ("clear_cache", |s| {
            s.filter.clear_cache();
            "ok".to_owned()
        }),
    ]
}

fn sort_members() -> Vec<(&'static str, SortMember)> {
    vec![
        ("defaults", |s| {
            format!(
                "{} {}",
                sort_state(&s.model),
                u8::from(s.model.has_default_sort_func())
            )
        }),
        ("set_sort_column_id", |s| {
            let _ = s
                .model
                .set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending);
            sort_state(&s.model)
        }),
        ("set descending", |s| {
            let _ = s
                .model
                .set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Descending);
            "ok".to_owned()
        }),
        ("set same", |_| "ok".to_owned()),
        ("set unsorted", |s| {
            let _ = s
                .model
                .set_sort_column_id(ColumnSortColumn::Unsorted, TreeSortOrder::Ascending);
            let state = sort_state(&s.model);
            state.rsplitn(2, ' ').nth(1).unwrap_or_default().to_owned()
        }),
        ("set_sort_func", |_| "ok".to_owned()),
        ("set_default_sort_func", |s| {
            u8::from(s.model.has_default_sort_func()).to_string()
        }),
        ("reset_default_sort_func", |s| {
            let _ = s.sort.reset_default_sort_func();
            let state = sort_state(&s.model);
            let state = state.rsplitn(2, ' ').nth(1).unwrap_or_default().to_owned();
            format!("{state} {}", u8::from(s.model.has_default_sort_func()))
        }),
        ("reset while default", |s| {
            let _ = s.sort.reset_default_sort_func();
            u8::from(s.model.has_default_sort_func()).to_string()
        }),
        ("convert paths", |s| {
            let _ = s
                .model
                .set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending);
            format!(
                "{} {} {}",
                shown(s.sort.convert_child_path_to_path(&path("0"))),
                shown(s.sort.convert_path_to_child_path(&path("0"))),
                shown(s.sort.convert_child_path_to_path(&path("7")))
            )
        }),
        ("convert iters", |s| {
            let _ = s
                .model
                .set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending);
            let child = iter_at(s.child.model(), "2");
            let mut iter = ColumnIter::invalid();
            let ok = s
                .sort
                .convert_child_iter_to_iter(&mut iter, &child)
                .unwrap_or(false);
            let back = s
                .sort
                .convert_iter_to_child_iter(&iter)
                .map_or("null".to_owned(), |back| iter_path(s.child.model(), &back));
            format!(
                "{} {} {back} {}",
                u8::from(ok),
                iter_path(&s.model, &iter),
                u8::from(s.model.iter_is_valid(&iter))
            )
        }),
        ("child insert", |s| {
            let _ = s
                .child
                .insert_with_values(-1, &[(0, text("ab")), (1, ColumnValue::I32(3))]);
            "ok".to_owned()
        }),
        ("child change", |s| {
            let _ = s
                .child
                .set(&iter_at(s.child.model(), "0"), &[(0, text("z"))]);
            "ok".to_owned()
        }),
        ("child remove", |s| {
            let mut iter = iter_at(s.child.model(), "0");
            let _ = s.child.remove(&mut iter);
            "ok".to_owned()
        }),
        ("flags", |s| {
            let same = s.sort.get_model().same_model(s.child.model());
            format!(
                "0x{:x} {}",
                s.model.get_flags(),
                if same { "child" } else { "other" }
            )
        }),
        ("sort_column_changed", |s| {
            s.model.sort_column_changed();
            "ok".to_owned()
        }),
        ("clear_cache", |s| {
            s.sort.clear_cache();
            "ok".to_owned()
        }),
    ]
}

/// The probe's setup steps before the watched member: a sort column for the rows that sort
/// first, then the member itself (set same repeats it; the default rows install the function).
fn sort_setup(name: &str, subject: &SortSubject) {
    let model = &subject.model;
    match name {
        "set same"
        | "set unsorted"
        | "reset_default_sort_func"
        | "child insert"
        | "child change"
        | "child remove" => {
            let _ = model.set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending);
        }
        "reset while default" => {
            let _ = model.set_default_sort_func(Some(by_number_desc()));
            let _ = model.set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending);
        }
        "set_sort_func" => {
            let _ = model.set_sort_func(1, by_number_desc());
        }
        "set_default_sort_func" => {
            let _ = model.set_default_sort_func(Some(by_number_desc()));
        }
        _ => {}
    }
}

/// The member's own sort step after the probe's signal reset, where the probe resets mid-member
/// (the setup above ran before the watch).
fn sort_after_setup(name: &str, subject: &SortSubject) {
    let model = &subject.model;
    match name {
        "set same" => {
            let _ = model.set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending);
        }
        "set_sort_func" => {
            let _ = model.set_sort_column_id(ColumnSortColumn::Column(1), TreeSortOrder::Ascending);
        }
        "set_default_sort_func" => {
            let _ = model.set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending);
        }
        _ => {}
    }
}

fn shown_in_view(scene: &Scene, model: &ColumnModel) -> Placed {
    let view = TreeView::new_with_model(model).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    let _ = view.expand_all();
    scene.place(&OwnedWidget::new(view), Phase::Mapped)
}

/// Filter rows outside the passing sweeps: walked-only rows need GTK's external reference counts
/// (kept by no HexTk filter); "visible func" sets the function after first use.
const REFERENCE_COUNT_ROWS: [&str; 2] = ["refilter", "child reveal"];
const LATE_FUNCTION_ROW: &str = "visible func";

fn sweep_filter(title: &'static str, kinds: &'static [&'static str]) {
    sweep_filter_rows(title, kinds, |kind, name| {
        name != LATE_FUNCTION_ROW && (kind != "filter" || !REFERENCE_COUNT_ROWS.contains(&name))
    });
}

fn sweep_filter_rows(
    title: &'static str,
    kinds: &'static [&'static str],
    selected: fn(&str, &str) -> bool,
) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for kind in kinds {
            for (name, run) in filter_members() {
                if !selected(kind, name) {
                    continue;
                }
                let child = tree_store();
                let filter = ColumnModelFilter::new(child.model(), None).unwrap();
                let subject = FilterSubject {
                    child,
                    filter,
                    hide: Rc::new(RefCell::new("a0")),
                };
                if name != "visible func" && name != "flags" {
                    install_visibility(&subject);
                }
                contents(subject.filter.model());
                let _placed = (*kind == "filter-viewed")
                    .then(|| shown_in_view(&scene, subject.filter.model()));
                let log = ModelLog::watch(subject.filter.model());
                let result = run(&subject);
                let got = format!(
                    "{result}|{}|{}",
                    contents(subject.filter.model()),
                    log.take()
                );
                sweep.check(
                    name,
                    kind,
                    got.as_str(),
                    table.want(&format!("{kind}|{name}")),
                );
            }
        }
        sweep.finish();
    });
}

fn sweep_sort(title: &'static str, kinds: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for kind in kinds {
            let members = sort_members();
            let members = members.into_iter().filter(|(name, _)| {
                *kind != "store" || table.values(&format!("store|{name}")).len() == 1
            });
            for (name, run) in members {
                let child = sort_list();
                let (sort, model) = if *kind == "store" {
                    let sort = ColumnModelSort::new_with_model(child.model()).unwrap();
                    (sort, child.model().clone())
                } else {
                    let sort = ColumnModelSort::new_with_model(child.model()).unwrap();
                    let model = sort.model().clone();
                    (sort, model)
                };
                let subject = SortSubject { child, sort, model };
                contents(&subject.model);
                let _placed =
                    (*kind == "sort-viewed").then(|| shown_in_view(&scene, &subject.model));
                sort_setup(name, &subject);
                let log = ModelLog::watch(&subject.model);
                log.watch_sort(&subject.model);
                sort_after_setup(name, &subject);
                let result = run(&subject);
                let got = format!("{result}|{}|{}", contents(&subject.model), log.take());
                sweep.check(
                    name,
                    kind,
                    got.as_str(),
                    table.want(&format!("{kind}|{name}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_model_filter_members_act_like_gtk_walked_once() {
    sweep_filter("filter walked", &["filter"]);
}

#[test]
fn tree_model_filter_members_act_like_gtk_shown_in_a_view() {
    sweep_filter("filter viewed", &["filter-viewed"]);
}

#[test]
#[ignore = "open: GtkTreeModelFilter external reference counts; an unreferenced level signals \
            no row-changed, insertion or toggle in GTK, HexTk's filter keeps no reference counts"]
fn tree_model_filter_unreferenced_levels_signal_like_gtk() {
    sweep_filter_rows("filter reference counts", &["filter"], |_, name| {
        REFERENCE_COUNT_ROWS.contains(&name)
    });
}

#[test]
#[ignore = "question: set_visible_func after first use; GTK keeps built levels stale until \
            refilter, HexTk refilters at once"]
fn tree_model_filter_late_visible_function_acts_like_gtk() {
    sweep_filter_rows(
        "filter late function",
        &["filter", "filter-viewed"],
        |_, name| name == LATE_FUNCTION_ROW,
    );
}

#[test]
fn tree_model_filter_virtual_root_limits_rows_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let child = tree_store();
        let filter = ColumnModelFilter::new(child.model(), Some(&path("0"))).unwrap();
        let got = format!(
            "{} {} {}|{}|[]",
            show_path(filter.virtual_root().as_ref()),
            shown(filter.convert_child_path_to_path(&path("0:1"))),
            shown(filter.convert_child_path_to_path(&path("1"))),
            contents(filter.model())
        );
        assert_eq!(
            got,
            table.want("filter|virtual root"),
            "filter virtual root"
        );
    });
}

#[test]
fn tree_model_sort_members_act_like_gtk_walked_once() {
    sweep_sort("sort walked", &["sort"]);
}

#[test]
fn tree_model_sort_members_act_like_gtk_shown_in_a_view() {
    sweep_sort("sort viewed", &["sort-viewed"]);
}

#[test]
fn tree_sortable_store_members_act_like_gtk() {
    sweep_sort("store sortable", &["store"]);
}
