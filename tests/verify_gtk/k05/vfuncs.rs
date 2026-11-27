//! Module: hex_toolkit.tests.verify_gtk.k05.vfuncs
//! Purpose: Check the class handler (virtual method) order of GtkTreeView, GtkTreeSelection,
//! GtkTreeViewColumn and GtkIconView against GTK 3.24: each class override logs, chains to the
//! default and runs relative to the user (and after) handlers as GTK's signal flags put it.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/vfuncs.out (V/probes/gtk-k05/vfuncs.c), whose subclasses
//! log "class:<name>" next to "user" and "after" handlers. HexTk subclasses through the class
//! traits (TreeViewClass, TreeSelectionClass, TreeViewColumnClass, IconViewClass). Signals for
//! which HexTk offers no after-connection are compared without GTK's "after" entry.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{name_column, path, text, tree_store};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::column_store::{ColumnListStore, ColumnType};
use hex_toolkit::flow_box::FlowBoxMovementStep;
use hex_toolkit::icon_view::{
    IconView, IconViewAction, IconViewActionRequest, IconViewClass, IconViewError,
    IconViewItemEvent,
};
use hex_toolkit::tree_view::{
    TreeMovementStep, TreeRowEvent, TreeSelection, TreeSelectionChange, TreeSelectionClass,
    TreeView, TreeViewAction, TreeViewActionArguments, TreeViewActionRequest, TreeViewClass,
    TreeViewError,
};
use hex_toolkit::tree_view_column::{TreeViewColumn, TreeViewColumnClass};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");

type Log = Rc<RefCell<Vec<String>>>;

fn push(log: &Log, entry: &str) {
    log.borrow_mut().push(entry.to_owned());
}

fn take(log: &Log) -> String {
    std::mem::take(&mut *log.borrow_mut()).join(",")
}

/// GTK's row without its "after" entries, for signals HexTk connects no after handler to.
fn without_after(row: &str) -> String {
    let fields: Vec<&str> = row.splitn(2, '|').collect();
    let names: Vec<&str> = fields[0].split(',').filter(|n| *n != "after").collect();
    format!("{}|{}", names.join(","), fields.get(1).unwrap_or(&""))
}

struct ViewClass {
    log: Log,
    veto: Cell<bool>,
}

impl TreeViewClass for ViewClass {
    fn columns_changed(&self, _view: &TreeView) {
        push(&self.log, "class:columns_changed");
    }

    fn cursor_changed(&self, _view: &TreeView) {
        push(&self.log, "class:cursor_changed");
    }

    fn row_activated(&self, _view: &TreeView, _event: &TreeRowEvent) {
        push(&self.log, "class:row_activated");
    }

    fn row_expanded(&self, _view: &TreeView, _event: &TreeRowEvent) {
        push(&self.log, "class:row_expanded");
    }

    fn row_collapsed(&self, _view: &TreeView, _event: &TreeRowEvent) {
        push(&self.log, "class:row_collapsed");
    }

    fn test_expand_row(&self, _view: &TreeView, _event: &TreeRowEvent) -> bool {
        push(&self.log, "class:test_expand_row");
        self.veto.get()
    }

    fn test_collapse_row(&self, _view: &TreeView, _event: &TreeRowEvent) -> bool {
        push(&self.log, "class:test_collapse_row");
        self.veto.get()
    }

    fn action(&self, request: &TreeViewActionRequest) -> Result<bool, TreeViewError> {
        let name = match request.action {
            TreeViewAction::SelectAll => "class:select_all",
            TreeViewAction::UnselectAll => "class:unselect_all",
            TreeViewAction::SelectCursorRow => "class:select_cursor_row",
            TreeViewAction::ToggleCursorRow => "class:toggle_cursor_row",
            TreeViewAction::SelectCursorParent => "class:select_cursor_parent",
            TreeViewAction::ExpandCollapseCursorRow => "class:expand_collapse_cursor_row",
            TreeViewAction::MoveCursor => "class:move_cursor",
            TreeViewAction::StartInteractiveSearch => "class:start_interactive_search",
        };
        push(&self.log, name);
        request.view.default_action(request)
    }
}

struct SelectionClass(Log);

impl TreeSelectionClass for SelectionClass {
    fn changed(&self, _selection: &TreeSelection, _event: &TreeSelectionChange) {
        push(&self.0, "class:changed");
    }
}

fn view_action(signal: &str) -> Option<(TreeViewAction, TreeViewActionArguments)> {
    let none = TreeViewActionArguments::default();
    Some(match signal {
        "select-all" => (TreeViewAction::SelectAll, none),
        "unselect-all" => (TreeViewAction::UnselectAll, none),
        "select-cursor-row" => (TreeViewAction::SelectCursorRow, none),
        "toggle-cursor-row" => (TreeViewAction::ToggleCursorRow, none),
        "select-cursor-parent" => (TreeViewAction::SelectCursorParent, none),
        "expand-collapse-cursor-row" => (
            TreeViewAction::ExpandCollapseCursorRow,
            TreeViewActionArguments {
                expand: true,
                ..none
            },
        ),
        "move-cursor" => (
            TreeViewAction::MoveCursor,
            TreeViewActionArguments {
                step: TreeMovementStep::DisplayLines,
                count: 1,
                ..none
            },
        ),
        "start-interactive-search" => (TreeViewAction::StartInteractiveSearch, none),
        _ => return None,
    })
}

const VIEW_ROWS: [&str; 16] = [
    "columns-changed",
    "cursor-changed",
    "row-activated",
    "row-expanded",
    "row-collapsed",
    "test-expand-row",
    "test-expand-row veto",
    "test-collapse-row",
    "select-all",
    "unselect-all",
    "select-cursor-row",
    "toggle-cursor-row",
    "select-cursor-parent",
    "expand-collapse-cursor-row",
    "move-cursor",
    "start-interactive-search",
];

fn view_row(scene: &Scene, row: &str) -> (String, bool) {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let class = Rc::new(ViewClass {
        log: log.clone(),
        veto: Cell::new(row.ends_with(" veto")),
    });
    let selection = Rc::new(SelectionClass(Rc::new(RefCell::new(Vec::new()))));
    let view = TreeView::with_class(class, selection).unwrap();
    view.set_model(Some(tree_store().model())).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    view.get_selection()
        .set_mode(ListSelectionMode::Multiple)
        .unwrap();
    let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
    let signal = row.trim_end_matches(" veto");
    if matches!(signal, "row-collapsed" | "test-collapse-row") {
        let _ = view.expand_row(&path("0"), false);
    }
    log.borrow_mut().clear();
    let user = log.clone();
    let mut after = false;
    let returned = if let Some((action, arguments)) = view_action(signal) {
        let user = user.clone();
        view.connect_action(move |request| {
            let _ = request;
            push(&user, "user");
            false
        });
        view.dispatch_action(action, arguments).unwrap_or(false)
    } else {
        match signal {
            "columns-changed" => {
                view.connect_columns_changed(move |_| push(&user, "user"));
                let _ = view.append_column(&TreeViewColumn::new().unwrap());
                false
            }
            "cursor-changed" => {
                view.connect_cursor_changed(move |_| push(&user, "user"));
                let _ = view.set_cursor(&path("1"), None, false);
                false
            }
            "row-activated" => {
                view.connect_row_activated(move |_| push(&user, "user"));
                let late = log.clone();
                view.connect_row_activated_after(move |_| push(&late, "after"));
                after = true;
                let _ = view.row_activated(&path("1"), None);
                false
            }
            "row-expanded" => {
                view.connect_row_expanded(move |_| push(&user, "user"));
                view.expand_row(&path("0"), false).unwrap_or(false)
            }
            "row-collapsed" => {
                view.connect_row_collapsed(move |_| push(&user, "user"));
                view.collapse_row(&path("0")).unwrap_or(false)
            }
            "test-expand-row" => {
                view.connect_test_expand_row(move |_| {
                    push(&user, "user");
                    false
                });
                view.expand_row(&path("0"), false).unwrap_or(false)
            }
            _ => {
                view.connect_test_collapse_row(move |_| {
                    push(&user, "user");
                    false
                });
                view.collapse_row(&path("0")).unwrap_or(false)
            }
        }
    };
    (format!("{}|{}", take(&log), u8::from(returned)), after)
}

#[test]
fn tree_view_class_handlers_run_after_user_handlers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("tree view class handlers");
        for row in VIEW_ROWS {
            let (got, after) = view_row(&scene, row);
            let gtk = table.want(&format!("view|{row}"));
            let want = if after {
                gtk.to_owned()
            } else {
                without_after(gtk)
            };
            sweep.check(row, "mapped", got, want);
        }
        sweep.finish();
    });
}

#[test]
fn tree_selection_changed_class_handler_runs_first_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let view = TreeView::with_class(
            Rc::new(ViewClass {
                log: Rc::new(RefCell::new(Vec::new())),
                veto: Cell::new(false),
            }),
            Rc::new(SelectionClass(log.clone())),
        )
        .unwrap();
        view.set_model(Some(tree_store().model())).unwrap();
        let selection = view.get_selection();
        let user = log.clone();
        selection.connect_changed(move |_| push(&user, "user"));
        let late = log.clone();
        selection.connect_changed_after(move |_| push(&late, "after"));
        let mut sweep = Sweep::new("selection class handler");
        // set_model above emitted changed (GTK's set_model does too) before the probe's reset.
        take(&log);
        let _ = selection.select_path(&path("1"));
        let got = format!("{}|0", take(&log));
        sweep.check(
            "select_path",
            "alone",
            got.as_str(),
            table.want("selection|select_path"),
        );
        let _ = selection.select_path(&path("1"));
        let got = format!("{}|0", take(&log));
        let want = table.want("selection|select_path same");
        sweep.check("select_path same", "alone", got.as_str(), want);
        let _ = selection.unselect_all();
        let got = format!("{}|0", take(&log));
        let want = table.want("selection|unselect_all");
        sweep.check("unselect_all", "alone", got.as_str(), want);
        sweep.finish();
    });
}

struct ColumnClass(Log);

impl TreeViewColumnClass for ColumnClass {
    fn clicked(&self, _column: &TreeViewColumn) {
        push(&self.0, "class:clicked");
    }
}

#[test]
fn tree_column_clicked_class_handler_runs_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let column = TreeViewColumn::new().unwrap();
        column.set_class(Some(Rc::new(ColumnClass(log.clone()))));
        let user = log.clone();
        column.connect_clicked(move |_| push(&user, "user"));
        let mut sweep = Sweep::new("column class handler");
        let mut check = |member: &str| {
            let got = format!("{}|0", take(&log));
            let want = without_after(table.want(&format!("column|{member}")));
            sweep.check(member, "alone", got, want);
        };
        let _ = column.clicked();
        check("clicked unclickable");
        column.set_clickable(true);
        let _ = column.clicked();
        check("clicked");
        column.set_visible(false);
        let _ = column.clicked();
        check("clicked hidden");
        sweep.finish();
    });
}

struct IconClass(Log);

impl IconViewClass for IconClass {
    fn item_activated(&self, _event: &IconViewItemEvent) {
        push(&self.0, "class:item_activated");
    }

    fn selection_changed(&self, _view: &IconView) {
        push(&self.0, "class:selection_changed");
    }

    fn select_all(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:select_all");
        request.view.default_action(request)
    }

    fn unselect_all(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:unselect_all");
        request.view.default_action(request)
    }

    fn select_cursor_item(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:select_cursor_item");
        request.view.default_action(request)
    }

    fn toggle_cursor_item(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:toggle_cursor_item");
        request.view.default_action(request)
    }

    fn activate_cursor_item(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:activate_cursor_item");
        request.view.default_action(request)
    }

    fn move_cursor(&self, request: &IconViewActionRequest) -> Result<bool, IconViewError> {
        push(&self.0, "class:move_cursor");
        request.view.default_action(request)
    }
}

const ICON_ROWS: [&str; 8] = [
    "item-activated",
    "selection-changed",
    "select-all",
    "unselect-all",
    "select-cursor-item",
    "toggle-cursor-item",
    "activate-cursor-item",
    "move-cursor",
];

fn icon_action(signal: &str) -> Option<IconViewAction> {
    Some(match signal {
        "select-all" => IconViewAction::SelectAll,
        "unselect-all" => IconViewAction::UnselectAll,
        "select-cursor-item" => IconViewAction::SelectCursorItem,
        "toggle-cursor-item" => IconViewAction::ToggleCursorItem,
        "activate-cursor-item" => IconViewAction::ActivateCursorItem,
        "move-cursor" => IconViewAction::MoveCursor,
        _ => return None,
    })
}

fn icon_row(scene: &Scene, signal: &str) -> String {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        store.insert_with_values(-1, &[(0, text(name))]).unwrap();
    }
    let area = hex_toolkit::cell_area::CellAreaBox::new().unwrap().area();
    let view = IconView::with_class(&area, Rc::new(IconClass(log.clone()))).unwrap();
    view.set_model(Some(store.model())).unwrap();
    view.set_text_column(0).unwrap();
    view.set_selection_mode(ListSelectionMode::Multiple)
        .unwrap();
    let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
    let _ = view.set_cursor(&path("0"), None, false);
    log.borrow_mut().clear();
    let user = log.clone();
    let returned = match icon_action(signal) {
        Some(action) => {
            view.connect_action(move |_| {
                push(&user, "user");
                false
            });
            view.dispatch_action(action, FlowBoxMovementStep::VisualPositions, 1)
                .unwrap_or(false)
        }
        None if signal == "item-activated" => {
            view.connect_item_activated(move |_| push(&user, "user"));
            let _ = view.item_activated(&path("1"));
            false
        }
        None => {
            view.connect_selection_changed(move |_| push(&user, "user"));
            let _ = view.select_path(&path("1"));
            false
        }
    };
    format!("{}|{}", take(&log), u8::from(returned))
}

#[test]
fn icon_view_class_handlers_run_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("icon view class handlers");
        for signal in ICON_ROWS {
            let got = icon_row(&scene, signal);
            let want = without_after(table.want(&format!("icon|{signal}")));
            sweep.check(signal, "mapped", got, want);
        }
        sweep.finish();
    });
}
