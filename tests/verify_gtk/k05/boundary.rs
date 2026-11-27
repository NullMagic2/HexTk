//! Module: hex_toolkit.tests.verify_gtk.k05.boundary
//! Purpose: Sweep the inputs GtkTreeView and GtkIconView guard or clamp (paths naming no row,
//! foreign or attached columns, out-of-range positions and columns, wrong column types) on a
//! mapped view against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh mapped view (tree store "a" with "a0", then "b"; or a
//! list "a" "b" "c" for the icon view) from probes/boundary.out (V/probes/gtk-k05/boundary.c)
//! and prints the result, the activation count and the notify names. GTK's negative
//! level-indentation and margin have no HexTk form (the setters take unsigned values).

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{name_column, path, show_path, text};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnTreeStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::icon_view::{IconView, IconViewDropPosition};
use hex_toolkit::tree_view::{TreeView, TreeViewDropPosition};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/boundary.out");
const FAR_COLUMN: i32 = 9;
const NEGATIVE_SEARCH: i32 = -5;
const FAR_POSITION: i32 = 99;
const NEGATIVE_LAYOUT: i32 = -5;
const NEGATIVE_SPACING: i32 = -3;
const MARKUP_FAR: i32 = 7;
const UNTOUCHED: GdkRectangle = GdkRectangle {
    x: 9,
    y: 9,
    width: 9,
    height: 9,
};
/// Rows where GTK silently acts on input HexTk refuses with a typed error (questions, swept by
/// the ignored test): GTK emits row-activated or item-activated for a path naming no row.
const QUESTION_ROWS: [&str; 2] = ["row_activated far", "item_activated far"];
/// Rows GTK refuses with a critical after acting (k04 rule: HexTk refuses first): a foreign
/// focus column moved GTK's cursor; moving a column after itself dropped it from GTK's list.
const WARNED_ROWS: [(&str, &str); 2] = [
    ("set_cursor foreign column", "0|0|[]"),
    ("move_column_after self", "Name|0|[]"),
];

struct ViewSubject {
    view: TreeView,
    name: TreeViewColumn,
    foreign: TreeViewColumn,
}

type ViewMember = fn(&ViewSubject) -> String;

fn titles(view: &TreeView) -> String {
    let titles: Vec<String> = view.get_columns().iter().map(|c| c.get_title()).collect();
    if titles.is_empty() {
        "none".to_owned()
    } else {
        titles.join(",")
    }
}

fn expanded(view: &TreeView) -> String {
    let mut rows = Vec::new();
    let _ = view.map_expanded_rows(|_, p| rows.push(show_path(Some(p))));
    if rows.is_empty() {
        "none".to_owned()
    } else {
        rows.join(",")
    }
}

fn cursor(view: &TreeView) -> String {
    show_path(view.get_cursor().ok().and_then(|(p, _)| p).as_ref())
}

fn count(result: Result<usize, impl std::fmt::Debug>) -> i64 {
    result.map_or(-1, |n| n as i64)
}

fn view_members() -> Vec<(&'static str, ViewMember)> {
    vec![
        ("expand_row far", |s| {
            let r = s.view.expand_row(&path("9"), false).unwrap_or(false);
            format!("{} {}", u8::from(r), expanded(&s.view))
        }),
        ("collapse_row far", |s| {
            u8::from(s.view.collapse_row(&path("9")).unwrap_or(false)).to_string()
        }),
        ("row_expanded far", |s| {
            u8::from(s.view.row_expanded(&path("9")).unwrap_or(false)).to_string()
        }),
        ("expand_to_path far", |s| {
            let _ = s.view.expand_to_path(&path("0:7"));
            expanded(&s.view)
        }),
        ("set_cursor far", |s| {
            let _ = s.view.set_cursor(&path("9"), None, false);
            cursor(&s.view)
        }),
        ("set_cursor foreign column", |s| {
            let _ = s.view.set_cursor(&path("1"), Some(&s.foreign), false);
            cursor(&s.view)
        }),
        ("remove_column foreign", |s| {
            format!(
                "{} {}",
                count(s.view.remove_column(&s.foreign)),
                titles(&s.view)
            )
        }),
        ("append_column attached", |s| {
            format!(
                "{} {}",
                count(s.view.append_column(&s.name)),
                titles(&s.view)
            )
        }),
        ("insert_column far", |s| {
            let n = count(s.view.insert_column(&name_column("New"), FAR_POSITION));
            format!("{n} {}", titles(&s.view))
        }),
        ("move_column_after foreign", |s| {
            let _ = s.view.move_column_after(&s.name, Some(&s.foreign));
            titles(&s.view)
        }),
        ("move_column_after self", |s| {
            let _ = s.view.move_column_after(&s.name, Some(&s.name));
            titles(&s.view)
        }),
        ("set_expander_column foreign", |s| {
            let _ = s.view.set_expander_column(Some(&s.foreign));
            s.view
                .get_expander_column()
                .map_or("null".to_owned(), |c| c.get_title())
        }),
        ("get_column out of range", |s| {
            let shown = |c: Option<TreeViewColumn>| if c.is_some() { "column" } else { "null" };
            format!(
                "{} {}",
                shown(s.view.get_column(-1)),
                shown(s.view.get_column(2))
            )
        }),
        ("set_search_column far", |s| {
            let _ = s.view.set_search_column(FAR_COLUMN);
            s.view.get_search_column().to_string()
        }),
        ("set_search_column negative", |s| {
            let _ = s.view.set_search_column(NEGATIVE_SEARCH);
            s.view.get_search_column().to_string()
        }),
        ("set_tooltip_column far", |s| {
            let _ = s.view.set_tooltip_column(FAR_COLUMN);
            format!(
                "{} {}",
                s.view.get_tooltip_column(),
                u8::from(s.view.widget().get_has_tooltip())
            )
        }),
        ("set_drag_dest_row far", |s| {
            let _ = s
                .view
                .set_drag_dest_row(Some(&path("9")), TreeViewDropPosition::Before);
            let (p, position) = s
                .view
                .get_drag_dest_row()
                .unwrap_or((None, TreeViewDropPosition::Before));
            let position = match position {
                TreeViewDropPosition::Before => 0,
                TreeViewDropPosition::After => 1,
                TreeViewDropPosition::IntoOrBefore => 2,
                TreeViewDropPosition::IntoOrAfter => 3,
            };
            format!("{} {position}", show_path(p.as_ref()))
        }),
        ("get_cell_area far", |s| {
            let r = s
                .view
                .get_cell_area(Some(&path("9")), Some(&s.name))
                .unwrap_or(UNTOUCHED);
            format!("{} {} {} {}", r.x, r.y, r.width, r.height)
        }),
        ("scroll_to_cell far", |s| {
            let _ = s.view.scroll_to_cell(Some(&path("9")), None, None);
            let r = s.view.get_visible_rect().unwrap_or_default();
            format!("{} {}", r.x, r.y)
        }),
        ("row_activated far", |s| {
            let _ = s.view.row_activated(&path("9"), None);
            "ok".to_owned()
        }),
    ]
}

fn small_tree() -> ColumnTreeStore {
    let store = ColumnTreeStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    let row = |parent: Option<&hex_toolkit::column_store::ColumnIter>, name: &str, n: i32| {
        store
            .insert_with_values(parent, -1, &[(0, text(name)), (1, ColumnValue::I32(n))])
            .unwrap()
    };
    let a = row(None, "a", 0);
    row(Some(&a), "a0", 1);
    row(None, "b", 0);
    store
}

fn sweep_view(title: &'static str, selected: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, run) in view_members().into_iter().filter(|(n, _)| selected(n)) {
            let store = small_tree();
            let view = TreeView::new_with_model(store.model()).unwrap();
            let column = name_column("Name");
            view.append_column(&column).unwrap();
            let activated = Rc::new(Cell::new(0));
            let counter = activated.clone();
            view.connect_row_activated(move |_| counter.set(counter.get() + 1));
            let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            let notes = Notes::watch(&view.widget());
            let subject = ViewSubject {
                view,
                name: column,
                foreign: name_column("Foreign"),
            };
            let result = run(&subject);
            let got = format!("{result}|{}|{}", activated.get(), notes.take());
            let mut want = table.want(&format!("view|{name}"));
            if let Some((_, row)) = WARNED_ROWS.iter().find(|(m, _)| *m == name) {
                want = row;
            }
            sweep.check(name, "mapped", got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn tree_view_guarded_inputs_leave_the_view_like_gtk() {
    sweep_view("tree view boundary", |name| !QUESTION_ROWS.contains(&name));
}

type IconMember = fn(&IconView) -> String;

fn icon_selected(view: &IconView) -> usize {
    view.get_selected_items().map_or(0, |items| items.len())
}

fn icon_members() -> Vec<(&'static str, IconMember)> {
    vec![
        ("select_path deep", |v| {
            let _ = v.select_path(&path("0:1"));
            icon_selected(v).to_string()
        }),
        ("item_activated far", |v| {
            let _ = v.item_activated(&path("9"));
            "ok".to_owned()
        }),
        ("set_columns negative", |v| {
            let _ = v.set_columns(NEGATIVE_LAYOUT);
            v.get_columns().to_string()
        }),
        ("set_item_width negative", |v| {
            let _ = v.set_item_width(NEGATIVE_LAYOUT);
            v.get_item_width().to_string()
        }),
        ("set_spacing negative", |v| {
            let _ = v.set_spacing(NEGATIVE_SPACING);
            v.get_spacing().to_string()
        }),
        ("set_text_column int", |v| {
            let _ = v.set_text_column(1);
            v.get_text_column().to_string()
        }),
        ("set_markup_column far", |v| {
            let _ = v.set_markup_column(MARKUP_FAR);
            v.get_markup_column().to_string()
        }),
        ("set_pixbuf_column string", |v| {
            let _ = v.set_pixbuf_column(0);
            v.get_pixbuf_column().to_string()
        }),
        ("item row far", |v| {
            let row = v.get_item_row(&path("9")).unwrap_or(-1);
            let column = v.get_item_column(&path("9")).unwrap_or(-1);
            format!("{row} {column}")
        }),
        ("scroll_to_path far", |v| {
            let _ = v.scroll_to_path(&path("9"), false, 0.0, 0.0);
            "ok".to_owned()
        }),
        ("set_tooltip_column far", |v| {
            let _ = v.set_tooltip_column(FAR_COLUMN);
            format!(
                "{} {}",
                v.get_tooltip_column(),
                u8::from(v.widget().get_has_tooltip())
            )
        }),
        ("set_drag_dest_item far", |v| {
            let _ = v.set_drag_dest_item(Some(&path("9")), IconViewDropPosition::Into);
            let (p, position) = v
                .get_drag_dest_item()
                .unwrap_or((None, IconViewDropPosition::NoDrop));
            let position = match position {
                IconViewDropPosition::NoDrop => 0,
                IconViewDropPosition::Into => 1,
                IconViewDropPosition::Left => 2,
                IconViewDropPosition::Right => 3,
                IconViewDropPosition::Above => 4,
                IconViewDropPosition::Below => 5,
            };
            format!("{} {position}", show_path(p.as_ref()))
        }),
        ("set_cursor deep", |v| {
            let _ = v.set_cursor(&path("0:0"), None, false);
            show_path(v.get_cursor().ok().and_then(|(p, _)| p).as_ref())
        }),
        ("unselect_path far", |v| {
            let _ = v.select_path(&path("1"));
            let _ = v.unselect_path(&path("9"));
            icon_selected(v).to_string()
        }),
    ]
}

fn sweep_icon(title: &'static str, selected: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, run) in icon_members().into_iter().filter(|(n, _)| selected(n)) {
            let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
            for (index, item) in ["a", "b", "c"].iter().enumerate() {
                store
                    .insert_with_values(-1, &[(0, text(item)), (1, ColumnValue::I32(index as i32))])
                    .unwrap();
            }
            let view = IconView::new_with_model(store.model()).unwrap();
            view.set_text_column(0).unwrap();
            let activated = Rc::new(Cell::new(0));
            let counter = activated.clone();
            view.connect_item_activated(move |_| counter.set(counter.get() + 1));
            let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            let notes = Notes::watch(&view.widget());
            let result = run(&view);
            let got = format!("{result}|{}|{}", activated.get(), notes.take());
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("icon|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_guarded_inputs_leave_the_view_like_gtk() {
    sweep_icon("icon view boundary", |name| !QUESTION_ROWS.contains(&name));
}

#[test]
#[ignore = "question: GTK acts silently where HexTk refuses with a typed error: \
            row_activated and item_activated emit for a path naming no row"]
fn tree_and_icon_views_act_on_unchecked_inputs_like_gtk() {
    sweep_view("tree view unchecked inputs", |name| {
        QUESTION_ROWS.contains(&name)
    });
    sweep_icon("icon view unchecked inputs", |name| {
        QUESTION_ROWS.contains(&name)
    });
}
