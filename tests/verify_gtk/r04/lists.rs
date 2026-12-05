//! Module: hex_toolkit.tests.verify_gtk.r04.lists
//! Purpose: Sweep GtkListBox and GtkFlowBox at their edges against GTK 3.24: accessors, positions
//! outside the rows, selection per mode, cursor actions without a cursor or with extreme counts,
//! prepend, invalidation, drag highlight, model binding and row/child activate, per phase.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh box of three plain 20x20 children "c0" "c1" "c2"
//! (probes/lists.out from V/probes/gtk2-r04/lists.c). Signals log as "sel:<child|null>",
//! "changed", "act:<child>", "fsel" and "fact:<child>"; a step prints value[log]. Destroyed rows
//! follow the terminal-destroy table below.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::{KEY_FIELDS, Steps, bit, destroyed_or};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::flow_box::{
    FlowBox, FlowBoxAction, FlowBoxChild, FlowBoxFilterCallback, FlowBoxMovementStep,
    FlowBoxSortCallback,
};
use hex_toolkit::list_box::{
    ListBox, ListBoxAction, ListBoxFilterCallback, ListBoxHeaderCallback, ListBoxMovementStep,
    ListBoxRow, ListBoxSortCallback,
};
use hex_toolkit::list_model::ListModel;
use hex_toolkit::widget::{WidgetState, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/lists.out");
const KID_SIDE: i32 = 20;
const SETTLE: Duration = Duration::from_millis(30);
/// Terminal destroy: a destroyed box keeps no rows, emits nothing and refuses children, models,
/// adjustments and its flag and spacing writes; GTK's disposed box takes some of them.
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("lb.activate_on_single_click", "1 1[] 1[] 1[]"),
    ("lb.adjustment", "null null[] null[] null[]"),
    ("lb.prepend", "-[] -[] empty:e0,0 []"),
    (
        "lb.bind_model",
        "-[] append:-[] remove:-[] unbind:-[] prepend:-[]",
    ),
    ("fb.activate_on_single_click", "1 1[] 1[] 1[] []"),
    ("fb.homogeneous", "0 0[] 0[] 0[] []"),
    (
        "fb.spacing",
        "0/0 c0[] c0[] c0[] c0[] r0[] r0[] r0[] r0[] []",
    ),
    (
        "fb.bind_model",
        "-[] append:-[] remove:-[] unbind:-[] insert:-[]",
    ),
    (
        "fb.cursor_edges",
        "activate-no-cursor[] toggle-no-cursor:-[] toggle-again:-[] select-all-signal:-[] \
         multiple[] select-all-multiple:-[] unselect-all-signal:-[]",
    ),
];

type Log = Rc<RefCell<Vec<String>>>;

fn kid(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.set_size_request(KID_SIDE, KID_SIDE).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn child_name(child: Option<OwnedWidget>) -> String {
    child.map_or_else(
        || "nochild".to_owned(),
        |child| child.widget_state().get_name().to_string(),
    )
}

fn row_name(row: Option<&ListBoxRow>) -> String {
    row.map_or_else(|| "null".to_owned(), |row| child_name(row.child()))
}

fn flow_name(child: Option<&FlowBoxChild>) -> String {
    child.map_or_else(|| "null".to_owned(), |child| child_name(child.child()))
}

fn joined(names: Vec<String>) -> String {
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

struct Row {
    steps: Steps,
    log: Log,
}

impl Row {
    fn add(&mut self, value: impl std::fmt::Display) {
        self.steps.add(value);
    }

    /// A value followed by the signal log since the last step; notify names are dropped.
    fn step(&mut self, value: impl std::fmt::Display) {
        let log = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.steps.add(format!("{value}[{log}]"));
        self.steps.take();
    }
}

enum Subject {
    List(ListBox),
    Flow(FlowBox),
}

fn rows(list: &ListBox) -> String {
    joined(
        list.rows()
            .iter()
            .map(|row| {
                let mut name = row_name(Some(row));
                if !row.widget().is_child_visible() {
                    name.push_str("-hidden");
                }
                name
            })
            .collect(),
    )
}

fn selected_rows(list: &ListBox) -> String {
    joined(
        list.selected_rows()
            .iter()
            .map(|r| row_name(Some(r)))
            .collect(),
    )
}

fn children(flow: &FlowBox) -> String {
    joined(
        flow.children()
            .iter()
            .map(|child| {
                let mut name = flow_name(Some(child));
                if !child.widget().is_child_visible() {
                    name.push_str("-hidden");
                }
                name
            })
            .collect(),
    )
}

fn selected_children(flow: &FlowBox) -> String {
    joined(
        flow.selected_children()
            .iter()
            .map(|c| flow_name(Some(c)))
            .collect(),
    )
}

type Member = fn(&Subject, &mut Row);

macro_rules! list {
    ($s:expr) => {
        match $s {
            Subject::List(list) => list,
            Subject::Flow(_) => unreachable!(),
        }
    };
}

macro_rules! flow {
    ($s:expr) => {
        match $s {
            Subject::Flow(flow) => flow,
            Subject::List(_) => unreachable!(),
        }
    };
}

fn row_at(list: &ListBox, index: i32) -> Option<ListBoxRow> {
    list.row_at_index(index)
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("lb.activate_on_single_click", |s, row| {
            let list = list!(s);
            let initial = list.activate_on_single_click();
            row.add(bit(initial));
            for value in [!initial, !initial, initial] {
                list.set_activate_on_single_click(value);
                row.step(bit(list.activate_on_single_click()));
            }
        }),
        ("lb.adjustment", |s, row| {
            let list = list!(s);
            row.add(if list.adjustment().is_some() {
                "object"
            } else {
                "null"
            });
            let mine = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
            let which = |list: &ListBox| match list.adjustment() {
                Some(a) if a.same_owner(&mine) => "mine",
                Some(_) => "other",
                None => "null",
            };
            list.set_adjustment(Some(mine.clone()));
            row.step(which(list));
            list.set_adjustment(Some(mine.clone()));
            row.step(which(list));
            list.set_adjustment(None);
            row.step(if list.adjustment().is_some() {
                "object"
            } else {
                "null"
            });
        }),
        ("lb.row_at_y", |s, row| {
            let list = list!(s);
            let mid = row_at(list, 1).map_or(0, |r| {
                let a = r.widget().allocation();
                a.y + a.height / 2
            });
            let end = row_at(list, 2).map_or(0, |r| {
                let a = r.widget().allocation();
                a.y + a.height + 5
            });
            for y in [mid, -1, end, 0] {
                row.add(row_name(list.row_at_y(y).as_ref()));
            }
            row.step("");
        }),
        ("lb.selection", |s, row| {
            let list = list!(s);
            row.add(format!("single:{}", selected_rows(list)));
            let _ = list.select_row(row_at(list, 1).as_ref());
            row.step(format!("select:{}", selected_rows(list)));
            if let Some(first) = row_at(list, 0) {
                let _ = list.unselect_row(&first);
            }
            row.step(format!("unselect-other:{}", selected_rows(list)));
            let count = list.selected_foreach(|_, _| {});
            row.add(format!("count:{count}"));
            if let Some(second) = row_at(list, 1) {
                let _ = list.unselect_row(&second);
            }
            row.step(format!("unselect:{}", selected_rows(list)));
            if let Some(second) = row_at(list, 1) {
                let _ = list.unselect_row(&second);
            }
            row.step(format!("unselect-again:{}", selected_rows(list)));
            let _ = list.select_row(None);
            row.step(format!("select-null:{}", selected_rows(list)));
        }),
        ("lb.modes", |s, row| {
            let list = list!(s);
            let _ = list.select_all();
            row.step(format!("single-select-all:{}", selected_rows(list)));
            let _ = list.set_selection_mode(ListSelectionMode::Multiple);
            row.step("multiple");
            let _ = list.select_all();
            row.step(format!("select-all:{}", selected_rows(list)));
            let _ = list.select_all();
            row.step(format!("select-all-again:{}", selected_rows(list)));
            let count = list.selected_foreach(|_, _| {});
            row.add(format!("foreach:{count}"));
            if let Some(first) = row_at(list, 0) {
                let _ = list.unselect_row(&first);
            }
            row.step(format!("unselect:{}", selected_rows(list)));
            let _ = list.set_selection_mode(ListSelectionMode::Browse);
            row.step(format!("browse:{}", selected_rows(list)));
            let _ = list.unselect_all();
            row.step(format!("browse-unselect-all:{}", selected_rows(list)));
            let _ = list.set_selection_mode(ListSelectionMode::None);
            row.step(format!("none:{}", selected_rows(list)));
            let _ = list.select_row(row_at(list, 2).as_ref());
            row.step(format!("none-select:{}", selected_rows(list)));
            let _ = list.unselect_all();
            row.step(format!("none-unselect-all:{}", selected_rows(list)));
        }),
        ("lb.cursor_actions", |s, row| {
            let list = list!(s);
            let act = |action, step, count| {
                let _ = list.emit_cursor_action(action, step, count, false, false);
            };
            act(
                ListBoxAction::ActivateCursorRow,
                ListBoxMovementStep::DisplayLines,
                0,
            );
            row.step("activate-no-cursor");
            act(
                ListBoxAction::ToggleCursorRow,
                ListBoxMovementStep::DisplayLines,
                0,
            );
            row.step(format!("toggle-no-cursor:{}", selected_rows(list)));
            act(
                ListBoxAction::MoveCursor,
                ListBoxMovementStep::DisplayLines,
                0,
            );
            row.step(format!("move-0:{}", selected_rows(list)));
            act(
                ListBoxAction::MoveCursor,
                ListBoxMovementStep::BufferEnds,
                1,
            );
            row.step(format!("move-end:{}", selected_rows(list)));
            act(
                ListBoxAction::MoveCursor,
                ListBoxMovementStep::DisplayLines,
                99,
            );
            row.step(format!("move-99:{}", selected_rows(list)));
            act(
                ListBoxAction::MoveCursor,
                ListBoxMovementStep::DisplayLines,
                -99,
            );
            row.step(format!("move-minus-99:{}", selected_rows(list)));
            act(
                ListBoxAction::ActivateCursorRow,
                ListBoxMovementStep::DisplayLines,
                0,
            );
            row.step("activate");
            act(
                ListBoxAction::ToggleCursorRow,
                ListBoxMovementStep::DisplayLines,
                0,
            );
            row.step(format!("toggle:{}", selected_rows(list)));
        }),
        ("lb.prepend", |s, row| {
            let list = list!(s);
            let _ = list.prepend(kid("c3"));
            row.step(rows(list));
            let own = ListBoxRow::new();
            own.set_child(Some(kid("r4"))).unwrap();
            own.widget().show().unwrap();
            let _ = list.prepend(OwnedWidget::new(own));
            row.step(rows(list));
            let empty = ListBox::new();
            let first = empty.prepend(kid("e0")).ok();
            row.add(format!(
                "empty:{},{}",
                row_name(first.as_ref()),
                first.as_ref().map_or(-9, ListBoxRow::index)
            ));
            row.step("");
        }),
        ("lb.invalidate", |s, row| {
            let list = list!(s);
            let _ = list.invalidate_filter();
            let _ = list.invalidate_sort();
            let _ = list.invalidate_headers();
            row.step(format!("no-funcs:{}", rows(list)));
            let (sorts, filters, headers) = (
                Rc::new(Cell::new(0)),
                Rc::new(Cell::new(0)),
                Rc::new(Cell::new(0)),
            );
            let f = filters.clone();
            let filter: Rc<ListBoxFilterCallback> = Rc::new(move |r: &ListBoxRow| {
                f.set(f.get() + 1);
                row_name(Some(r)) != "c1"
            });
            let _ = list.set_filter_func(Some(filter));
            row.add(format!("filter-set:{}", bit(filters.get() > 0)));
            filters.set(0);
            let _ = list.invalidate_filter();
            row.step(format!("filter:{}/{}", rows(list), bit(filters.get() > 0)));
            let c = sorts.clone();
            let sort: Rc<ListBoxSortCallback> = Rc::new(move |a: &ListBoxRow, b: &ListBoxRow| {
                c.set(c.get() + 1);
                row_name(Some(b)).cmp(&row_name(Some(a)))
            });
            let _ = list.set_sort_func(Some(sort));
            row.add(format!("sort-set:{}", bit(sorts.get() > 0)));
            sorts.set(0);
            let _ = list.invalidate_sort();
            row.step(format!("sort:{}/{}", rows(list), bit(sorts.get() > 0)));
            let h = headers.clone();
            let header: Rc<ListBoxHeaderCallback> = Rc::new(move |_, _| h.set(h.get() + 1));
            let _ = list.set_header_func(Some(header));
            row.add(format!("header-set:{}", headers.get()));
            headers.set(0);
            let _ = list.invalidate_headers();
            row.step(format!("headers:{}", headers.get()));
            let _ = list.set_filter_func(None);
            row.step(format!("filter-null:{}", rows(list)));
            let _ = list.set_sort_func(None);
            let _ = list.invalidate_sort();
            row.step(format!("sort-null:{}", rows(list)));
        }),
        ("lb.drag_highlight", |s, row| {
            let list = list!(s);
            let flags = |list: &ListBox| {
                (0..3)
                    .map(|i| {
                        let active = row_at(list, i).is_some_and(|r| {
                            r.widget()
                                .get_state_flags()
                                .contains(WidgetStateFlags::DROP_ACTIVE)
                        });
                        if active { '1' } else { '0' }
                    })
                    .collect::<String>()
            };
            for index in [1, 1, 2] {
                if let Some(target) = row_at(list, index) {
                    let _ = list.drag_highlight_row(&target);
                }
                row.step(flags(list));
            }
            let _ = list.drag_unhighlight_row();
            row.step(flags(list));
            let _ = list.drag_unhighlight_row();
            row.step(flags(list));
        }),
        ("lb.bind_model", |s, row| {
            let list = list!(s);
            let model = ListModel::new();
            let first = model.append("m0".to_owned()).unwrap();
            model.append("m1".to_owned()).unwrap();
            let _ = list.bind_model(&model, |name: &Rc<String>| Ok(kid(name)));
            row.step(rows(list));
            model.append("m2".to_owned()).unwrap();
            row.step(format!("append:{}", rows(list)));
            let _ = model.remove(first);
            row.step(format!("remove:{}", rows(list)));
            let _ = list.unbind_model();
            row.step(format!("unbind:{}", rows(list)));
            let _ = list.prepend(kid("p"));
            row.step(format!("prepend:{}", rows(list)));
        }),
        ("row.activate", |s, row| {
            let list = list!(s);
            let second = row_at(list, 1);
            if let Some(second) = &second {
                let _ = second.activate();
            }
            row.step("activatable");
            if let Some(second) = &second {
                let _ = second.set_activatable(false);
            }
            row.step("unset");
            if let Some(second) = &second {
                let _ = second.activate();
            }
            row.step("not-activatable");
            let lone = ListBoxRow::new();
            lone.set_child(Some(kid("lone"))).unwrap();
            let _ = lone.activate();
            row.step("lone");
        }),
        ("row.flags", |s, row| {
            let list = list!(s);
            let Some(target) = row_at(list, 1) else {
                row.add("act:1[] act:1[] sel:1[] sel:1[] select-unselectable:- act:1[]");
                row.step("");
                return;
            };
            let notes = Notes::watch(&target.widget());
            let _ = target.set_activatable(false);
            row.add(format!("act:{}{}", bit(target.activatable()), notes.take()));
            let _ = target.set_activatable(false);
            row.add(format!("act:{}{}", bit(target.activatable()), notes.take()));
            let _ = target.set_selectable(false);
            row.add(format!("sel:{}{}", bit(target.selectable()), notes.take()));
            let _ = target.set_selectable(false);
            row.add(format!("sel:{}{}", bit(target.selectable()), notes.take()));
            let _ = list.select_row(Some(&target));
            row.add(format!("select-unselectable:{}", selected_rows(list)));
            let _ = target.set_activatable(true);
            row.add(format!("act:{}{}", bit(target.activatable()), notes.take()));
            row.step("");
        }),
        ("fb.activate_on_single_click", |s, row| {
            let flow = flow!(s);
            let initial = flow.activate_on_single_click();
            row.add(bit(initial));
            for value in [!initial, !initial, initial] {
                let _ = flow.set_activate_on_single_click(value);
                let names = row.steps.take();
                row.add(format!("{}{names}", bit(flow.activate_on_single_click())));
            }
            row.step("");
        }),
        ("fb.homogeneous", |s, row| {
            let flow = flow!(s);
            let initial = flow.homogeneous();
            row.add(bit(initial));
            for value in [!initial, !initial, initial] {
                let _ = flow.set_homogeneous(value);
                let names = row.steps.take();
                row.add(format!("{}{names}", bit(flow.homogeneous())));
            }
            row.step("");
        }),
        ("fb.spacing", |s, row| {
            let flow = flow!(s);
            row.add(format!("{}/{}", flow.column_spacing(), flow.row_spacing()));
            for value in [4, 4, 9, 0] {
                let _ = flow.set_column_spacing(value);
                let names = row.steps.take();
                row.add(format!("c{}{names}", flow.column_spacing()));
            }
            for value in [4, 4, 9, 0] {
                let _ = flow.set_row_spacing(value);
                let names = row.steps.take();
                row.add(format!("r{}{names}", flow.row_spacing()));
            }
            row.step("");
        }),
        ("fb.adjustments", |s, row| {
            let flow = flow!(s);
            let mine = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
            let _ = flow.set_hadjustment(Some(mine.clone()));
            row.step("h");
            let _ = flow.set_hadjustment(Some(mine.clone()));
            row.step("h-again");
            let _ = flow.set_vadjustment(Some(mine.clone()));
            row.step("v");
            // GTK guards a NULL adjustment (g_return_if_fail); nothing changes or notifies.
            row.step("v-null");
        }),
        ("fb.child_at_pos", |s, row| {
            let flow = flow!(s);
            let (x, y) = flow.child_at_index(1).map_or((0, 0), |c| {
                let a = c.widget().allocation();
                (a.x + a.width / 2, a.y + a.height / 2)
            });
            for (x, y) in [(x, y), (-1, -1), (5000, 5000), (0, 0)] {
                row.add(flow_name(flow.child_at_pos(x, y).as_ref()));
            }
            row.step("");
        }),
        ("fb.selection", |s, row| {
            let flow = flow!(s);
            let at = |i| flow.child_at_index(i);
            row.add(format!("single:{}", selected_children(flow)));
            if let Some(c) = at(1) {
                let _ = flow.select_child(&c);
            }
            row.step(format!("select:{}", selected_children(flow)));
            if let Some(c) = at(0) {
                let _ = flow.unselect_child(&c);
            }
            row.step(format!("unselect-other:{}", selected_children(flow)));
            let count = Cell::new(0);
            flow.selected_foreach(|_, _| count.set(count.get() + 1));
            row.add(format!("foreach:{}", count.get()));
            for label in ["unselect", "unselect-again"] {
                if let Some(c) = at(1) {
                    let _ = flow.unselect_child(&c);
                }
                row.step(format!("{label}:{}", selected_children(flow)));
            }
            let _ = flow.select_all();
            row.step(format!("single-select-all:{}", selected_children(flow)));
            let _ = flow.set_selection_mode(ListSelectionMode::Multiple);
            row.step("multiple");
            let _ = flow.select_all();
            row.step(format!("select-all:{}", selected_children(flow)));
            let _ = flow.select_all();
            row.step(format!("select-all-again:{}", selected_children(flow)));
            count.set(0);
            flow.selected_foreach(|_, _| count.set(count.get() + 1));
            row.add(format!("foreach:{}", count.get()));
            let _ = flow.set_selection_mode(ListSelectionMode::Browse);
            row.step(format!("browse:{}", selected_children(flow)));
            let _ = flow.unselect_all();
            row.step(format!("browse-unselect-all:{}", selected_children(flow)));
            let _ = flow.set_selection_mode(ListSelectionMode::None);
            row.step(format!("none:{}", selected_children(flow)));
            if let Some(c) = at(2) {
                let _ = flow.select_child(&c);
            }
            row.step(format!("none-select:{}", selected_children(flow)));
        }),
        ("fb.cursor_actions", |s, row| {
            let flow = flow!(s);
            let act = |action, step, count| {
                flow.emit_cursor_action(action, step, count, false, false)
                    .unwrap_or(false)
            };
            act(
                FlowBoxAction::ActivateCursorChild,
                FlowBoxMovementStep::VisualPositions,
                0,
            );
            row.step("activate-no-cursor");
            act(
                FlowBoxAction::ToggleCursorChild,
                FlowBoxMovementStep::VisualPositions,
                0,
            );
            row.step(format!("toggle-no-cursor:{}", selected_children(flow)));
            for (label, step, count) in [
                ("move-0", FlowBoxMovementStep::VisualPositions, 0),
                ("move-end", FlowBoxMovementStep::BufferEnds, 1),
                ("move-99", FlowBoxMovementStep::VisualPositions, 99),
                ("move-minus-99", FlowBoxMovementStep::VisualPositions, -99),
            ] {
                let moved = act(FlowBoxAction::MoveCursor, step, count);
                row.step(format!(
                    "{label}:{}/{}",
                    bit(moved),
                    selected_children(flow)
                ));
            }
            act(
                FlowBoxAction::ActivateCursorChild,
                FlowBoxMovementStep::VisualPositions,
                0,
            );
            row.step("activate");
            act(
                FlowBoxAction::ToggleCursorChild,
                FlowBoxMovementStep::VisualPositions,
                0,
            );
            row.step(format!("toggle:{}", selected_children(flow)));
            let _ = flow.emit_select_all();
            row.step(format!("select-all-signal:{}", selected_children(flow)));
            let _ = flow.emit_unselect_all();
            row.step(format!("unselect-all-signal:{}", selected_children(flow)));
        }),
        ("fb.cursor_edges", |s, row| {
            let flow = flow!(s);
            let act = |action| {
                let _ = flow.emit_cursor_action(
                    action,
                    FlowBoxMovementStep::VisualPositions,
                    0,
                    false,
                    false,
                );
            };
            act(FlowBoxAction::ActivateCursorChild);
            row.step("activate-no-cursor");
            act(FlowBoxAction::ToggleCursorChild);
            row.step(format!("toggle-no-cursor:{}", selected_children(flow)));
            act(FlowBoxAction::ToggleCursorChild);
            row.step(format!("toggle-again:{}", selected_children(flow)));
            let _ = flow.emit_select_all();
            row.step(format!("select-all-signal:{}", selected_children(flow)));
            let _ = flow.set_selection_mode(ListSelectionMode::Multiple);
            row.step("multiple");
            let _ = flow.emit_select_all();
            row.step(format!("select-all-multiple:{}", selected_children(flow)));
            let _ = flow.emit_unselect_all();
            row.step(format!("unselect-all-signal:{}", selected_children(flow)));
        }),
        ("fb.invalidate", |s, row| {
            let flow = flow!(s);
            let _ = flow.invalidate_filter();
            let _ = flow.invalidate_sort();
            row.step(format!("no-funcs:{}", children(flow)));
            let (sorts, filters) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
            let f = filters.clone();
            let filter: Rc<FlowBoxFilterCallback> = Rc::new(move |c: &FlowBoxChild| {
                f.set(f.get() + 1);
                flow_name(Some(c)) != "c1"
            });
            let _ = flow.set_filter_func(Some(filter));
            row.add(format!("filter-set:{}", bit(filters.get() > 0)));
            filters.set(0);
            let _ = flow.invalidate_filter();
            row.step(format!(
                "filter:{}/{}",
                children(flow),
                bit(filters.get() > 0)
            ));
            let c = sorts.clone();
            let sort: Rc<FlowBoxSortCallback> =
                Rc::new(move |a: &FlowBoxChild, b: &FlowBoxChild| {
                    c.set(c.get() + 1);
                    flow_name(Some(b)).cmp(&flow_name(Some(a)))
                });
            let _ = flow.set_sort_func(Some(sort));
            row.add(format!("sort-set:{}", bit(sorts.get() > 0)));
            sorts.set(0);
            let _ = flow.invalidate_sort();
            row.step(format!("sort:{}/{}", children(flow), bit(sorts.get() > 0)));
            let _ = flow.set_filter_func(None);
            row.step(format!("filter-null:{}", children(flow)));
            let _ = flow.set_sort_func(None);
            let _ = flow.invalidate_sort();
            row.step(format!("sort-null:{}", children(flow)));
        }),
        ("fb.bind_model", |s, row| {
            let flow = flow!(s);
            let model = ListModel::new();
            let first = model.append("m0".to_owned()).unwrap();
            model.append("m1".to_owned()).unwrap();
            let _ = flow.bind_model(&model, |name: &Rc<String>| Ok(kid(name)));
            row.step(children(flow));
            model.append("m2".to_owned()).unwrap();
            row.step(format!("append:{}", children(flow)));
            let _ = model.remove(first);
            row.step(format!("remove:{}", children(flow)));
            let _ = flow.unbind_model();
            row.step(format!("unbind:{}", children(flow)));
            let _ = flow.insert(kid("p"), 0);
            row.step(format!("insert:{}", children(flow)));
        }),
        ("child.activate", |s, row| {
            let flow = flow!(s);
            if let Some(c) = flow.child_at_index(1) {
                let _ = c.activate();
            }
            row.step("child");
            let lone = FlowBoxChild::new();
            let _ = lone.set_child(Some(&kid("lone")));
            let _ = lone.activate();
            row.step("lone");
        }),
    ]
}

fn build(member: &str, log: &Log) -> (Subject, OwnedWidget) {
    if member.starts_with("lb.") || member.starts_with("row.") {
        let list = ListBox::new();
        for index in 0..3 {
            list.insert(kid(&format!("c{index}")), -1).unwrap();
        }
        let sink = log.clone();
        list.connect_row_selected(move |row| {
            sink.borrow_mut()
                .push(format!("sel:{}", row_name(row.as_ref())))
        });
        let sink = log.clone();
        list.connect_selected_rows_changed(move |_| sink.borrow_mut().push("changed".to_owned()));
        let sink = log.clone();
        list.connect_row_activated(move |row| {
            sink.borrow_mut()
                .push(format!("act:{}", row_name(Some(row))))
        });
        let owned = OwnedWidget::new(list.clone());
        (Subject::List(list), owned)
    } else {
        let flow = FlowBox::new();
        for index in 0..3 {
            flow.insert(kid(&format!("c{index}")), -1).unwrap();
        }
        let sink = log.clone();
        flow.connect_selected_children_changed(move |_| sink.borrow_mut().push("fsel".to_owned()));
        let sink = log.clone();
        flow.connect_child_activated(move |child| {
            sink.borrow_mut()
                .push(format!("fact:{}", flow_name(Some(child))))
        });
        let owned = OwnedWidget::new(flow.clone());
        (Subject::Flow(flow), owned)
    }
}

fn sweep_members(title: &'static str, prefixes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, member) in members() {
                if !prefixes.iter().any(|prefix| name.starts_with(prefix)) {
                    continue;
                }
                let log: Log = Rc::new(RefCell::new(Vec::new()));
                let (subject, owned) = build(name, &log);
                let placed = scene.place(&owned, phase);
                scene.settle_for(SETTLE);
                log.borrow_mut().clear();
                let mut row = Row {
                    steps: Steps::new(Some(Notes::watch(&owned.widget_state()))),
                    log: log.clone(),
                };
                member(&subject, &mut row);
                let got = row.steps.finish();
                drop(placed);
                let gtk = table.want(&format!("{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn list_box_accessors_positions_and_selection_take_edges_like_gtk() {
    sweep_members(
        "list box accessors and selection",
        &[
            "lb.activate_on_single_click",
            "lb.adjustment",
            "lb.row_at_y",
            "lb.selection",
            "lb.modes",
        ],
    );
}

#[test]
fn list_box_cursor_actions_take_no_cursor_and_extreme_counts_like_gtk() {
    sweep_members("list box cursor actions", &["lb.cursor_actions"]);
}

#[test]
fn list_box_prepend_invalidation_highlight_and_model_take_edges_like_gtk() {
    sweep_members(
        "list box rows",
        &[
            "lb.prepend",
            "lb.invalidate",
            "lb.drag_highlight",
            "lb.bind_model",
        ],
    );
}

#[test]
fn list_box_row_activate_and_flags_take_edges_like_gtk() {
    sweep_members("list box row", &["row."]);
}

#[test]
fn flow_box_accessors_positions_and_selection_take_edges_like_gtk() {
    sweep_members(
        "flow box accessors and selection",
        &[
            "fb.activate_on_single_click",
            "fb.homogeneous",
            "fb.spacing",
            "fb.adjustments",
            "fb.child_at_pos",
            "fb.selection",
        ],
    );
}

#[test]
fn flow_box_cursor_edges_invalidation_model_and_child_activate_take_edges_like_gtk() {
    sweep_members(
        "flow box cursor edges, invalidation, model and child",
        &[
            "fb.cursor_edges",
            "fb.invalidate",
            "fb.bind_model",
            "child.",
        ],
    );
}

#[test]
fn flow_box_move_cursor_leaves_the_cursor_like_gtk() {
    sweep_members("flow box cursor moves", &["fb.cursor_actions"]);
}
