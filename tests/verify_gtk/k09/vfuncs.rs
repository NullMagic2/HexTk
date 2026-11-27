//! Module: hex_toolkit.tests.verify_gtk.k09.vfuncs
//! Purpose: Prove the class handler order of GtkListBox(Row), GtkFlowBox(Child),
//! GtkScrolledWindow and GtkExpander against GTK 3.24, and that a destroyed widget runs none.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/vfuncs.out (V/probes/gtk-k09/vfuncs.c): GTK subclasses
//! whose handlers log "class:<signal>" and chain up, plus one ordinary handler logging
//! "handler", emitted on a mapped widget. The HexTk twins implement the class traits with the
//! same logging and call the documented defaults.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::expander::{Expander, ExpanderClass, ExpanderError};
use hex_toolkit::flow_box::{
    FlowBox, FlowBoxAction, FlowBoxActionRequest, FlowBoxChild, FlowBoxChildClass, FlowBoxClass,
    FlowBoxError, FlowBoxMovementStep,
};
use hex_toolkit::list_box::{
    ListBox, ListBoxAction, ListBoxActionRequest, ListBoxClass, ListBoxError, ListBoxMovementStep,
    ListBoxRow, ListBoxRowClass,
};
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::range::RangeAction;
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowClass, ScrolledWindowError, ScrolledWindowScrollRequest,
};
use hex_toolkit::widget::WidgetFocusDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");

struct ListClass(Log);

impl ListBoxClass for ListClass {
    fn activate_cursor_row(&self, list: &ListBox) -> Result<(), ListBoxError> {
        self.0.push("class:activate-cursor-row");
        list.default_activate_cursor_row()
    }

    fn toggle_cursor_row(&self, list: &ListBox) -> Result<(), ListBoxError> {
        self.0.push("class:toggle-cursor-row");
        list.default_toggle_cursor_row()
    }

    fn move_cursor(&self, request: &ListBoxActionRequest) -> Result<(), ListBoxError> {
        self.0.push("class:move-cursor");
        request.list.default_move_cursor(request)
    }

    fn row_selected(&self, _: &ListBox, _: Option<&ListBoxRow>) -> Result<(), ListBoxError> {
        self.0.push("class:row-selected");
        Ok(())
    }

    fn selected_rows_changed(&self, _: &ListBox) -> Result<(), ListBoxError> {
        self.0.push("class:selected-rows-changed");
        Ok(())
    }

    fn row_activated(&self, _: &ListBox, _: &ListBoxRow) -> Result<(), ListBoxError> {
        self.0.push("class:row-activated");
        Ok(())
    }

    fn select_all(&self, list: &ListBox) -> Result<(), ListBoxError> {
        self.0.push("class:select-all");
        list.select_all()
    }

    fn unselect_all(&self, list: &ListBox) -> Result<(), ListBoxError> {
        self.0.push("class:unselect-all");
        list.unselect_all()
    }
}

struct RowClass(Log);

impl ListBoxRowClass for RowClass {
    fn activate(&self, row: &ListBoxRow) -> Result<(), ListBoxError> {
        self.0.push("class:activate");
        match row.list_box() {
            Some(list) => list.select_and_activate(row),
            None => Ok(()),
        }
    }
}

struct FlowClass(Log);

impl FlowBoxClass for FlowClass {
    fn activate_cursor_child(&self, flow: &FlowBox) -> Result<(), FlowBoxError> {
        self.0.push("class:activate-cursor-child");
        flow.default_activate_cursor_child()
    }

    fn toggle_cursor_child(&self, flow: &FlowBox) -> Result<(), FlowBoxError> {
        self.0.push("class:toggle-cursor-child");
        flow.default_toggle_cursor_child()
    }

    fn move_cursor(&self, request: &FlowBoxActionRequest) -> Result<bool, FlowBoxError> {
        self.0.push("class:move-cursor");
        request.flow.default_move_cursor(request)
    }

    fn child_activated(&self, _: &FlowBox, _: &FlowBoxChild) -> Result<(), FlowBoxError> {
        self.0.push("class:child-activated");
        Ok(())
    }

    fn selected_children_changed(&self, flow: &FlowBox) -> Result<(), FlowBoxError> {
        self.0.push("class:selected-children-changed");
        flow.selected_children_changed_default()
    }

    fn select_all(&self, flow: &FlowBox) -> Result<(), FlowBoxError> {
        self.0.push("class:select-all");
        flow.select_all()
    }

    fn unselect_all(&self, flow: &FlowBox) -> Result<(), FlowBoxError> {
        self.0.push("class:unselect-all");
        flow.unselect_all()
    }
}

struct ChildClass(Log);

impl FlowBoxChildClass for ChildClass {
    fn activate(&self, child: &FlowBoxChild) -> Result<(), FlowBoxError> {
        self.0.push("class:activate");
        match child.flow_box() {
            Some(flow) => flow.select_and_activate(child),
            None => Ok(()),
        }
    }
}

struct ScrollClass(Log);

impl ScrolledWindowClass for ScrollClass {
    fn scroll_child(
        &self,
        owner: &ScrolledWindow,
        request: ScrolledWindowScrollRequest,
    ) -> Result<bool, ScrolledWindowError> {
        self.0.push("class:scroll-child");
        owner.scroll_child_default(request)
    }

    fn move_focus_out(
        &self,
        owner: &ScrolledWindow,
        direction: WidgetFocusDirection,
    ) -> Result<bool, ScrolledWindowError> {
        self.0.push("class:move-focus-out");
        owner.move_focus_out_default(direction)
    }
}

struct ExpandClass(Log);

impl ExpanderClass for ExpandClass {
    fn activate(&self, expander: &Expander) -> Result<(), ExpanderError> {
        self.0.push("class:activate");
        expander.set_expanded(!expander.expanded())
    }
}

fn list_case(scene: &Scene, signal: &str, log: &Log) -> (String, String) {
    let list = ListBox::with_class(Rc::new(ListClass(log.clone())));
    let rows: Vec<ListBoxRow> = ["r0", "r1"]
        .iter()
        .map(|name| {
            let row = ListBoxRow::with_class(Rc::new(RowClass(log.clone())));
            row.widget().set_name(Some(name)).unwrap();
            row.widget().show().unwrap();
            list.insert(OwnedWidget::new(row.clone()), -1).unwrap();
            row
        })
        .collect();
    let owned = OwnedWidget::new(list.clone());
    let placed = scene.place(&owned, Phase::Mapped);
    if signal.contains("select-all") {
        let _ = list.set_selection_mode(ListSelectionMode::Multiple);
    }
    let hook = log.hook("handler");
    match signal {
        "row-selected" => list.connect_row_selected(move |_| hook()),
        "selected-rows-changed" => list.connect_selected_rows_changed(move |_| hook()),
        "row-activated" => list.connect_row_activated(move |_| hook()),
        "select-all" => list.connect_select_all(move |_| hook()),
        "unselect-all" => list.connect_unselect_all(move |_| hook()),
        "activate-cursor-row" => {
            list.connect_cursor_action(ListBoxAction::ActivateCursorRow, move |_| hook())
        }
        "toggle-cursor-row" => {
            list.connect_cursor_action(ListBoxAction::ToggleCursorRow, move |_| hook())
        }
        "move-cursor" => list.connect_cursor_action(ListBoxAction::MoveCursor, move |_| hook()),
        _ => rows[1].connect_activate(move |_| hook()),
    };
    let fire = |list: &ListBox| {
        let _ = match signal {
            "row-selected" | "selected-rows-changed" => list.select_row(Some(&rows[1])),
            "row-activated" | "activate" => rows[1].activate(),
            "select-all" => list.emit_select_all(),
            "unselect-all" => list.emit_unselect_all(),
            "activate-cursor-row" => list.emit_cursor_action(
                ListBoxAction::ActivateCursorRow,
                ListBoxMovementStep::DisplayLines,
                1,
                false,
                false,
            ),
            "toggle-cursor-row" => list.emit_cursor_action(
                ListBoxAction::ToggleCursorRow,
                ListBoxMovementStep::DisplayLines,
                1,
                false,
                false,
            ),
            _ => list.emit_cursor_action(
                ListBoxAction::MoveCursor,
                ListBoxMovementStep::DisplayLines,
                1,
                false,
                false,
            ),
        };
    };
    log.take();
    fire(&list);
    let live = log.take();
    list.widget().destroy();
    fire(&list);
    let dead = log.take();
    drop(placed);
    (live, dead)
}

fn flow_case(scene: &Scene, signal: &str, log: &Log) -> (String, String) {
    let flow = FlowBox::with_class(Rc::new(FlowClass(log.clone())));
    let kids: Vec<FlowBoxChild> = ["c0", "c1"]
        .iter()
        .map(|name| {
            let c = FlowBoxChild::with_class(Rc::new(ChildClass(log.clone())));
            c.widget().set_name(Some(name)).unwrap();
            c.widget().show().unwrap();
            flow.insert(OwnedWidget::new(c.clone()), -1).unwrap();
            c
        })
        .collect();
    let owned = OwnedWidget::new(flow.clone());
    let placed = scene.place(&owned, Phase::Mapped);
    if signal.contains("select-all") {
        let _ = flow.set_selection_mode(ListSelectionMode::Multiple);
    }
    let hook = log.hook("handler");
    match signal {
        "selected-children-changed" => flow.connect_selected_children_changed(move |_| hook()),
        "child-activated" => flow.connect_child_activated(move |_| hook()),
        "select-all" => flow.connect_select_all(move |_| hook()),
        "unselect-all" => flow.connect_unselect_all(move |_| hook()),
        "activate-cursor-child" => {
            flow.connect_cursor_action(FlowBoxAction::ActivateCursorChild, move |_| hook())
        }
        "toggle-cursor-child" => {
            flow.connect_cursor_action(FlowBoxAction::ToggleCursorChild, move |_| hook())
        }
        "move-cursor" => flow.connect_cursor_action(FlowBoxAction::MoveCursor, move |_| hook()),
        _ => kids[1].connect_activate(move |_| hook()),
    };
    let fire = |flow: &FlowBox| {
        let step = FlowBoxMovementStep::DisplayLines;
        match signal {
            "selected-children-changed" => {
                let _ = flow.select_child(&kids[1]);
            }
            "child-activated" | "activate" => {
                let _ = kids[1].activate();
            }
            "select-all" => {
                let _ = flow.emit_select_all();
            }
            "unselect-all" => {
                let _ = flow.emit_unselect_all();
            }
            "activate-cursor-child" => {
                let _ = flow.emit_cursor_action(
                    FlowBoxAction::ActivateCursorChild,
                    step,
                    1,
                    false,
                    false,
                );
            }
            "toggle-cursor-child" => {
                let _ = flow.emit_cursor_action(
                    FlowBoxAction::ToggleCursorChild,
                    step,
                    1,
                    false,
                    false,
                );
            }
            _ => {
                let _ = flow.emit_cursor_action(FlowBoxAction::MoveCursor, step, 1, false, false);
            }
        }
    };
    log.take();
    fire(&flow);
    let live = log.take();
    flow.widget().destroy();
    fire(&flow);
    let dead = log.take();
    drop(placed);
    (live, dead)
}

#[test]
fn list_box_and_row_class_handlers_run_in_gtk_order_and_stop_at_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("list box class handlers");
        for signal in [
            "row-selected",
            "selected-rows-changed",
            "row-activated",
            "select-all",
            "unselect-all",
            "activate-cursor-row",
            "toggle-cursor-row",
            "move-cursor",
            "activate",
        ] {
            let log = Log::default();
            let (live, dead) = list_case(&scene, signal, &log);
            sweep.check(
                signal,
                "mapped",
                live.as_str(),
                table.want(&format!("vfunc|lb {signal}")),
            );
            sweep.check(signal, "destroyed", dead.as_str(), "[]");
        }
        sweep.finish();
    });
}

#[test]
fn flow_box_and_child_class_handlers_run_in_gtk_order_and_stop_at_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("flow box class handlers");
        for signal in [
            "selected-children-changed",
            "child-activated",
            "select-all",
            "unselect-all",
            "activate-cursor-child",
            "toggle-cursor-child",
            "move-cursor",
            "activate",
        ] {
            let log = Log::default();
            let (live, dead) = flow_case(&scene, signal, &log);
            sweep.check(
                signal,
                "mapped",
                live.as_str(),
                table.want(&format!("vfunc|fb {signal}")),
            );
            sweep.check(signal, "destroyed", dead.as_str(), "[]");
        }
        sweep.finish();
    });
}

#[test]
fn scrolled_window_and_expander_class_handlers_run_last_and_stop_at_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scrolled window and expander class handlers");
        for signal in ["scroll-child", "move-focus-out"] {
            let log = Log::default();
            let sw = ScrolledWindow::with_class(Rc::new(ScrollClass(log.clone()))).unwrap();
            let _ = sw.set_vadjustment(Some(
                Adjustment::new(0.0, 0.0, 100.0, 5.0, 20.0, 10.0).unwrap(),
            ));
            let owned = OwnedWidget::new(sw.clone());
            let placed = scene.place(&owned, Phase::Mapped);
            let hook = log.hook("handler");
            let fire = |sw: &ScrolledWindow| {
                if signal == "scroll-child" {
                    let request = ScrolledWindowScrollRequest {
                        scroll: RangeAction::StepDown,
                        horizontal: false,
                    };
                    let _ = sw.scroll_child(request);
                } else {
                    let _ = sw.move_focus_out(WidgetFocusDirection::TabForward);
                }
            };
            if signal == "scroll-child" {
                sw.connect_scroll_child(move |_| {
                    hook();
                    false
                });
            } else {
                sw.connect_move_focus_out(move |_| hook());
            }
            log.take();
            fire(&sw);
            let want = table.want(&format!("vfunc|sw {signal}"));
            sweep.check(signal, "mapped", log.take().as_str(), want);
            sw.widget().destroy();
            fire(&sw);
            sweep.check(signal, "destroyed", log.take().as_str(), "[]");
            drop(placed);
        }
        let log = Log::default();
        let e = Expander::with_class(Rc::new(ExpandClass(log.clone())));
        let _ = e.set_label(Some("E"));
        let owned = OwnedWidget::new(e.clone());
        let placed = scene.place(&owned, Phase::Mapped);
        let hook = log.hook("handler");
        e.connect_activate(move |_| hook());
        log.take();
        let _ = e.emit_activate();
        sweep.check(
            "activate",
            "mapped",
            log.take().as_str(),
            table.want("vfunc|ex activate"),
        );
        e.widget().destroy();
        let _ = e.emit_activate();
        sweep.check("activate", "destroyed", log.take().as_str(), "[]");
        drop(placed);
        sweep.finish();
    });
}
