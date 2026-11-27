//! Module: hex_toolkit.tests.verify_gtk.k05.view_signals
//! Purpose: Sweep the GtkTreeView signals (columns-changed, cursor-changed, row-activated, the
//! expansion signals and their test vetoes, and the keybinding action signals) through the
//! steps live, handled, self-disconnect, destroy-in-handler and after-destroy against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh mapped view over the probes' tree store in multiple
//! selection mode (probes/view_signals.out from V/probes/gtk-k05/view_signals.c) and prints the
//! handler log, the emission's return value and "selected cursor expanded" afterwards. The
//! toplevel never gets X input focus on Xvfb, so the action class handlers find no focus.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, show_path, tree_store};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::tree_view::{TreeMovementStep, TreeView, TreeViewAction, TreeViewActionArguments};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/view_signals.out");
const KEY_FIELDS: usize = 2;
const STEPS: [&str; 5] = ["live", "handled", "disconnect", "destroy", "after"];
/// After-destroy rows (terminal destroy): a destroyed view refuses the triggering call, so the
/// handler connected after the destroy never runs; GTK's disposed view still emits.
const AFTER_DESTROY_REFUSED: [&str; 10] = [
    "columns-changed",
    "row-activated",
    "select-all",
    "unselect-all",
    "select-cursor-row",
    "toggle-cursor-row",
    "select-cursor-parent",
    "expand-collapse-cursor-row",
    "move-cursor",
    "start-interactive-search",
];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Normal,
    Handled,
    Disconnect,
    Destroy,
}

struct Handler {
    name: &'static str,
    mode: Mode,
    id: Cell<Option<HandlerId>>,
    log: Rc<RefCell<Vec<&'static str>>>,
    view: hex_toolkit::tree_view::WeakTreeView,
}

impl Handler {
    fn run(&self) -> bool {
        self.log.borrow_mut().push(self.name);
        let view = self.view.upgrade();
        match (self.mode, view) {
            (Mode::Disconnect, Some(view)) => {
                if let Some(id) = self.id.get() {
                    view.disconnect(id);
                }
            }
            (Mode::Destroy, Some(view)) => view.widget().destroy(),
            _ => {}
        }
        self.mode == Mode::Handled
    }
}

fn connect(view: &TreeView, signal: &str, handler: Rc<Handler>) -> HandlerId {
    let h = handler.clone();
    let id = match signal {
        "columns-changed" => view.connect_columns_changed(move |_| {
            h.run();
        }),
        "cursor-changed" => view.connect_cursor_changed(move |_| {
            h.run();
        }),
        "row-activated" => view.connect_row_activated(move |_| {
            h.run();
        }),
        "row-expanded" => view.connect_row_expanded(move |_| {
            h.run();
        }),
        "row-collapsed" => view.connect_row_collapsed(move |_| {
            h.run();
        }),
        "test-expand-row" => view.connect_test_expand_row(move |_| h.run()),
        "test-collapse-row" => view.connect_test_collapse_row(move |_| h.run()),
        "select-all" => view.connect_select_all(move |_| h.run()),
        "unselect-all" => view.connect_unselect_all(move |_| h.run()),
        "select-cursor-row" => view.connect_select_cursor_row(move |_| h.run()),
        "toggle-cursor-row" => view.connect_toggle_cursor_row(move |_| h.run()),
        "select-cursor-parent" => view.connect_select_cursor_parent(move |_| h.run()),
        "expand-collapse-cursor-row" => view.connect_expand_collapse_cursor_row(move |_| h.run()),
        "move-cursor" => view.connect_move_cursor(move |_| h.run()),
        _ => view.connect_start_interactive_search(move |_| h.run()),
    };
    handler.id.set(Some(id));
    id
}

fn action(signal: &str) -> Option<(TreeViewAction, TreeViewActionArguments)> {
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

fn trigger(view: &TreeView, signal: &str) -> bool {
    if let Some((action, arguments)) = action(signal) {
        return view.dispatch_action(action, arguments).unwrap_or(false);
    }
    match signal {
        "columns-changed" => {
            let _ = view.append_column(&TreeViewColumn::new().unwrap());
            false
        }
        "cursor-changed" => {
            let _ = view.set_cursor(&path("1"), None, false);
            false
        }
        "row-activated" => {
            let _ = view.row_activated(&path("1"), None);
            false
        }
        "row-expanded" | "test-expand-row" => view.expand_row(&path("0"), false).unwrap_or(false),
        _ => view.collapse_row(&path("0")).unwrap_or(false),
    }
}

fn prepare(view: &TreeView, signal: &str) {
    match signal {
        "row-collapsed" | "test-collapse-row" => {
            let _ = view.expand_row(&path("0"), false);
        }
        "unselect-all" => {
            let _ = view.get_selection().select_all();
        }
        "select-cursor-parent" => {
            let _ = view.expand_row(&path("0"), false);
            let _ = view.set_cursor(&path("0:1"), None, false);
        }
        _ => {}
    }
}

fn state(view: &TreeView) -> String {
    let selected = view.get_selection().count_selected_rows();
    let cursor = view.get_cursor().ok().and_then(|(path, _)| path);
    let mut expanded = Vec::new();
    let _ = view.map_expanded_rows(|_, path| expanded.push(show_path(Some(path))));
    let expanded = if expanded.is_empty() {
        "none".to_owned()
    } else {
        expanded.join(",")
    };
    format!("{selected} {} {expanded}", show_path(cursor.as_ref()))
}

fn run_step(scene: &Scene, signal: &str, step: &str) -> String {
    let destroyed = step == "after";
    let model = tree_store();
    let view = TreeView::new_with_model(model.model()).unwrap();
    view.append_column(&crate::gtk_k05_support::name_column("Name"))
        .unwrap();
    view.get_selection()
        .set_mode(ListSelectionMode::Multiple)
        .unwrap();
    let phase = if destroyed {
        Phase::Destroyed
    } else {
        Phase::Mapped
    };
    let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
    if !destroyed {
        prepare(&view, signal);
    }
    let log = Rc::new(RefCell::new(Vec::new()));
    let first = match step {
        "handled" => Mode::Handled,
        "disconnect" => Mode::Disconnect,
        "destroy" => Mode::Destroy,
        _ => Mode::Normal,
    };
    let handler = |name, mode| {
        Rc::new(Handler {
            name,
            mode,
            id: Cell::new(None),
            log: log.clone(),
            view: view.downgrade(),
        })
    };
    connect(&view, signal, handler("h1", first));
    if !destroyed {
        connect(&view, signal, handler("h2", Mode::Normal));
    }
    let returned = trigger(&view, signal);
    if step == "disconnect" {
        trigger(&view, signal);
    }
    let names = log.borrow().join(",");
    format!("{names}|{}|{}", u8::from(returned), state(&view))
}

fn sweep_signals(title: &'static str, signals: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for signal in signals {
            for step in STEPS {
                let got = run_step(&scene, signal, step);
                let mut want = table.want(&format!("{signal}|{step}")).to_owned();
                if step == "after" && AFTER_DESTROY_REFUSED.contains(signal) {
                    let fields: Vec<&str> = want.splitn(2, '|').collect();
                    want = format!("|{}", fields[1]);
                }
                sweep.check(signal, step, got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_view_row_and_column_signals_follow_gtk_through_every_signal_step() {
    sweep_signals(
        "tree view row signals",
        &["columns-changed", "cursor-changed", "row-activated"],
    );
}

#[test]
fn tree_view_expansion_signals_and_vetoes_follow_gtk_through_every_signal_step() {
    sweep_signals(
        "tree view expansion signals",
        &[
            "row-expanded",
            "row-collapsed",
            "test-expand-row",
            "test-collapse-row",
        ],
    );
}

#[test]
fn tree_view_selection_action_signals_follow_gtk_through_every_signal_step() {
    sweep_signals(
        "tree view selection actions",
        &[
            "select-all",
            "unselect-all",
            "select-cursor-row",
            "toggle-cursor-row",
            "select-cursor-parent",
        ],
    );
}

#[test]
fn tree_view_cursor_action_signals_follow_gtk_through_every_signal_step() {
    sweep_signals(
        "tree view cursor actions",
        &[
            "expand-collapse-cursor-row",
            "move-cursor",
            "start-interactive-search",
        ],
    );
}
