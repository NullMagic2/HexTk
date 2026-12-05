//! Module: hex_toolkit.tests.verify_gtk.r04.search
//! Purpose: Check gtk_tree_view_set_search_position_func against GTK 3.24: a custom function
//! runs once when the interactive search window opens, not again while it is open, again on a
//! reopen, the default positions after unsetting, and nothing runs once the view is destroyed.
//! Created: 2026-11-27
//! Architecture: Rows come from probes/search.out (V/probes/gtk2-r04/search.c): the view over
//! "a" "b" "c" in a presented, active scene window, enable-search on, keyboard focus in the view;
//! start-interactive-search is the keybinding action. A step prints result/calls/window state.

use crate::fixture::{on_scenario_stack, presented_active};
use crate::gtk_k05_support::text;
use crate::gtk_r04_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnType};
use hex_toolkit::tree_view::{
    TreeSearchPositionFunction, TreeView, TreeViewAction, TreeViewActionArguments,
};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/search.out");
const SETTLE: Duration = Duration::from_millis(80);
/// A destroyed view refuses the action and has no search window (GTK's probe read a freed
/// window here); nothing runs in either.
const DESTROYED_ROW: &str = "destroyed:0/0/none";

#[test]
fn tree_view_search_position_func_runs_when_the_search_window_opens_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
        for name in ["a", "b", "c"] {
            store.insert_with_values(-1, &[(0, text(name))]).unwrap();
        }
        let view = TreeView::new_with_model(store.model()).unwrap();
        let column = TreeViewColumn::new_with_attributes(
            "Name",
            &CellRendererText::new().renderer(),
            &[("text", 0)],
        )
        .unwrap();
        view.append_column(&column).unwrap();
        let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        let window = placed.window().unwrap().clone();
        let presented = Cell::new(false);
        let context = scene.runtime().context();
        assert!(scene.settle_until(|| presented_active(&context, &window, &presented)));
        view.widget().grab_focus().unwrap();
        scene.settle_until(|| view.has_focus().unwrap_or(false));
        let calls = Rc::new(Cell::new(0));
        let seen: Rc<RefCell<Option<hex_toolkit::window::Window>>> = Rc::default();
        let function = {
            let (calls, seen) = (calls.clone(), seen.clone());
            TreeSearchPositionFunction::new(move |_, search| {
                calls.set(calls.get() + 1);
                *seen.borrow_mut() = Some(search.clone());
                Ok(())
            })
        };
        let start = |view: &TreeView| {
            let result = view
                .dispatch_action(
                    TreeViewAction::StartInteractiveSearch,
                    TreeViewActionArguments::default(),
                )
                .unwrap_or(false);
            scene.settle_for(SETTLE);
            let shown = match view.search_popup_window() {
                Some(window) if window.widget().is_visible() => "visible",
                Some(_) => "hidden",
                None => "none",
            };
            format!("{}/{}/{shown}", u8::from(result), calls.get())
        };
        let mut out = vec![format!(
            "active:{} focus:{}",
            u8::from(window.is_active()),
            u8::from(view.has_focus().unwrap_or(false))
        )];
        view.set_search_position_func(Some(function.clone()));
        out.push(format!("start:{}", start(&view)));
        out.push(format!("again:{}", start(&view)));
        let _ = view.hide_search_popup();
        view.widget().grab_focus().unwrap();
        scene.settle_for(Duration::from_millis(50));
        out.push(format!("reopen:{}", start(&view)));
        let _ = view.hide_search_popup();
        view.widget().grab_focus().unwrap();
        scene.settle_for(Duration::from_millis(50));
        view.set_search_position_func(None);
        out.push(format!("default:{}", start(&view)));
        assert_eq!(
            out.join(" "),
            table.want("mapped|search_position"),
            "TreeView search position function [mapped]"
        );
        view.widget().destroy();
        scene.settle_for(Duration::from_millis(50));
        view.set_search_position_func(Some(function));
        calls.set(0);
        let got = format!("destroyed:{}", start(&view));
        drop(placed);
        assert_eq!(
            got, DESTROYED_ROW,
            "TreeView search position function [destroyed]"
        );
        let _ = table.want("destroyed|search_position");
    });
}
