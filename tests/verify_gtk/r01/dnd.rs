//! Module: hex_toolkit.tests.verify_gtk.r01.dnd
//! Purpose: Verify the GtkWidget drag signals and their class methods: emission order with
//! handlers, stop, self-disconnect, destroy in a handler and after destroy, and real drags
//! begun with drag_begin or drag_begin_with_coordinates and cancelled, in every phase.
//! Created: 2026-11-25
//! Architecture: Rec logs each drag class method; a real drag from a mapped source supplies
//! the context the destination and source dispatches use. Rows "result|log" are compared with
//! probes/dnd_signals.out from V/probes/gtk2-r01/dnd_signals.c (RecWidget twin, contexts from
//! gdk_drag_begin and gtk_drag_begin_with_coordinates); terminal-destroy rows are named.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::gdk_event::GdkEventPoint;
use hex_toolkit::selection_data::{SelectionData, SelectionTarget, SharedTargetList};
use hex_toolkit::widget::{
    WidgetClass, WidgetDragContext, WidgetDragDataReceived, WidgetDragDataRequest,
    WidgetDragDestinationEvent, WidgetDragDestinationKind, WidgetDragFailure, WidgetDragLeave,
    WidgetDragResult, WidgetDragSourceEvent, WidgetSelectionGet, WidgetSelectionReceived,
    WidgetState, drag_cancel,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dnd_signals.out");
const KEY_FIELDS: usize = 3;
const X: f64 = 3.0;
const Y: f64 = 4.0;
const TIME: u32 = 7;
const INFO: u32 = 2;
const BUTTON: u32 = 1;
const ORIGIN: i32 = 5;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(30);
const SETTLE_AFTER_DRAG: Duration = Duration::from_millis(50);
/// The probe's spin_ms(100) between drags, so the released grab is gone before the next drag.
const SETTLE_BETWEEN_DRAGS: Duration = Duration::from_millis(100);
const SIGNALS: [&str; 9] = [
    "drag-motion",
    "drag-drop",
    "drag-leave",
    "drag-data-received",
    "drag-failed",
    "drag-data-delete",
    "drag-data-get",
    "selection-get",
    "selection-received",
];
const MODES: [&str; 4] = ["live", "stop", "self-disconnect", "destroy-in-handler"];
/// Terminal destroy: a destroyed widget's drag dispatches are refused, so no class method runs
/// there (GTK still runs the class closure of a disposed widget).
const DESTROYED_EMISSION: &str = "after destroy";

#[derive(Default)]
struct Log(RefCell<Vec<String>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }

    fn contains(&self, entry: &str) -> bool {
        self.0.borrow().iter().any(|e| e == entry)
    }
}

struct Rec(Rc<Log>);

fn result_code(result: WidgetDragResult) -> u32 {
    result as u32
}

impl WidgetClass for Rec {
    fn drag_begin(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_end(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_data_delete(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_data_get(&self, request: &WidgetDragDataRequest) {
        self.0.push(format!("class({})", request.info));
    }

    fn drag_leave(&self, event: &WidgetDragLeave) {
        self.0.push(format!("class({})", event.time));
    }

    fn drag_motion(&self, event: &WidgetDragDestinationEvent) -> bool {
        let p = event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.time));
        false
    }

    fn drag_drop(&self, event: &WidgetDragDestinationEvent) -> bool {
        let p = event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.time));
        false
    }

    fn drag_data_received(&self, event: &WidgetDragDataReceived) {
        let p = event.event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.info));
    }

    fn drag_failed(&self, failure: &WidgetDragFailure) -> bool {
        self.0
            .push(format!("class({})", result_code(failure.result)));
        false
    }

    fn selection_get(&self, request: &WidgetSelectionGet) {
        self.0
            .push(format!("class({},{})", request.info, request.time));
    }

    fn selection_received(&self, event: &WidgetSelectionReceived) {
        self.0.push(format!("class({})", event.time));
    }
}

fn text_targets() -> SharedTargetList {
    let targets = SharedTargetList::new(&[]);
    targets.add_text_targets(0, None).unwrap();
    targets
}

fn copy() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Copy])
}

/// The probe's handler(): logs, then returns TRUE (stop), disconnects itself or destroys.
struct Mode {
    log: Rc<Log>,
    mode: usize,
    own: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>>,
}

impl Mode {
    fn run(&self, widget: &WidgetState) -> bool {
        self.log.push("handler".to_owned());
        match self.mode {
            2 => {
                if let Some(id) = self.own.get() {
                    let _ = widget.disconnect_drag_handler(id)
                        || widget.disconnect_selection_get(id)
                        || widget.disconnect_selection_received(id);
                }
            }
            3 => widget.destroy(),
            _ => {}
        }
        self.mode == 1
    }
}

/// Connects the mode handler and an after handler to the named signal; returns its id.
fn connect(widget: &WidgetState, name: &str, mode: Rc<Mode>) -> hex_toolkit::signal::HandlerId {
    let after = mode.log.clone();
    let push_after = move || after.push("after".to_owned());
    let id = match name {
        "drag-motion" | "drag-drop" => {
            let connect = |after: bool, cb: Box<dyn Fn(&WidgetDragDestinationEvent) -> bool>| {
                if name == "drag-motion" {
                    widget.connect_drag_motion(after, cb).unwrap()
                } else {
                    widget.connect_drag_drop(after, cb).unwrap()
                }
            };
            let m = mode.clone();
            let id = connect(false, Box::new(move |e| m.run(&e.widget)));
            connect(
                true,
                Box::new(move |_| {
                    push_after();
                    false
                }),
            );
            id
        }
        "drag-leave" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_leave(false, move |e| {
                    m.run(&e.widget);
                })
                .unwrap();
            widget
                .connect_drag_leave(true, move |_| push_after())
                .unwrap();
            id
        }
        "drag-data-received" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_data_received(false, move |e| {
                    m.run(&e.event.widget);
                })
                .unwrap();
            widget
                .connect_drag_data_received(true, move |_| push_after())
                .unwrap();
            id
        }
        "drag-failed" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_failed(false, move |e| m.run(&e.widget))
                .unwrap();
            widget
                .connect_drag_failed(true, move |_| {
                    push_after();
                    false
                })
                .unwrap();
            id
        }
        "drag-data-delete" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_data_delete(move |e| {
                    m.run(&e.widget);
                })
                .unwrap();
            widget
                .connect_drag_data_delete_after(move |_| push_after())
                .unwrap();
            id
        }
        "drag-data-get" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_data_get(move |r| {
                    m.run(&r.event.widget);
                })
                .unwrap();
            widget
                .connect_drag_data_get_after(move |_| push_after())
                .unwrap();
            id
        }
        "selection-get" => {
            let m = mode.clone();
            let id = widget
                .connect_selection_get(false, move |r| {
                    m.run(&r.widget);
                })
                .unwrap();
            widget
                .connect_selection_get(true, move |_| push_after())
                .unwrap();
            id
        }
        "selection-received" => {
            let m = mode.clone();
            let id = widget
                .connect_selection_received(false, move |e| {
                    m.run(&e.widget);
                })
                .unwrap();
            widget
                .connect_selection_received(true, move |_| push_after())
                .unwrap();
            id
        }
        "drag-begin" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_begin(move |e| {
                    m.run(&e.widget);
                })
                .unwrap();
            widget
                .connect_drag_begin_after(move |_| push_after())
                .unwrap();
            id
        }
        "drag-end" => {
            let m = mode.clone();
            let id = widget
                .connect_drag_end(move |e| {
                    m.run(&e.widget);
                })
                .unwrap();
            widget
                .connect_drag_end_after(move |_| push_after())
                .unwrap();
            id
        }
        other => panic!("no drag signal {other}"),
    };
    mode.own.set(Some(id));
    id
}

/// One dispatch of the named signal with the probe's arguments; the boolean result or -1.
fn emit(widget: &WidgetState, name: &str, context: &WidgetDragContext) -> i32 {
    let at = GdkEventPoint { x: X, y: Y };
    let data = || {
        let selection = SelectionTarget::new("XdndSelection").unwrap();
        SelectionData::new(selection, SelectionTarget::new("UTF8_STRING").unwrap())
    };
    let flag = |result: Result<bool, _>| result.map_or(0, i32::from);
    match name {
        "drag-motion" => flag(widget.dispatch_drag_destination(
            WidgetDragDestinationKind::Motion,
            context,
            at,
            TIME,
        )),
        "drag-drop" => flag(widget.dispatch_drag_destination(
            WidgetDragDestinationKind::Drop,
            context,
            at,
            TIME,
        )),
        "drag-failed" => flag(widget.dispatch_drag_failed(context, WidgetDragResult::NoTarget)),
        "drag-leave" => {
            let _ = widget.dispatch_drag_leave(context, TIME);
            -1
        }
        "drag-data-received" => {
            let _ = widget.dispatch_drag_data_received(context, at, data(), INFO, TIME);
            -1
        }
        "drag-data-delete" => {
            let _ = widget.dispatch_drag_data_delete(context);
            -1
        }
        "drag-data-get" => {
            let _ = widget.drag_source_get_data(
                context,
                &SelectionTarget::new("UTF8_STRING").unwrap(),
                TIME,
            );
            -1
        }
        "selection-get" => {
            let _ = widget.dispatch_selection_get(data(), INFO, TIME);
            -1
        }
        "selection-received" => {
            let _ = widget.dispatch_selection_received(data(), TIME);
            -1
        }
        other => panic!("no dispatch for {other}"),
    }
}

/// A placed Rec that is a drag source of the text targets, so drag-data-get dispatches reach it.
fn source(scene: &Scene, log: &Rc<Log>, phase: Phase) -> (WidgetState, crate::sweep::Placed) {
    let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
    let placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    scene.settle_for(SETTLE_AFTER_PLACE);
    if !widget.is_destroyed() {
        let mut targets = hex_toolkit::selection_data::SelectionTargetList::new();
        targets.add_text_targets(INFO, None).unwrap();
        widget
            .drag_source_set(0, &targets.to_table(), copy())
            .unwrap();
    }
    (widget, placed)
}

#[test]
fn drag_signals_run_handlers_class_and_after_handlers_and_honor_stop_disconnect_and_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let origin_log = Rc::new(Log::default());
        let (origin, _origin_placed) = source(&scene, &origin_log, Phase::Mapped);
        let targets = text_targets();
        let context = wait(
            &scene,
            origin.drag_begin_with_coordinates(
                Some(&targets),
                copy(),
                BUTTON,
                None,
                ORIGIN,
                ORIGIN,
            ),
        )
        .expect("a drag from a mapped source");
        let mut sweep = Sweep::new("drag signals");
        for name in SIGNALS {
            for (index, step) in MODES.iter().enumerate() {
                let log = Rc::new(Log::default());
                let (widget, _placed) = source(&scene, &log, Phase::Mapped);
                let mode = Rc::new(Mode {
                    log: log.clone(),
                    mode: index,
                    own: Rc::default(),
                });
                connect(&widget, name, mode);
                log.take();
                let mut rows = vec![(step.to_string(), emit(&widget, name, &context), log.take())];
                if index == 2 {
                    rows.push((
                        "self-disconnect again".to_owned(),
                        emit(&widget, name, &context),
                        log.take(),
                    ));
                }
                if index == 3 {
                    rows.push((
                        DESTROYED_EMISSION.to_owned(),
                        emit(&widget, name, &context),
                        log.take(),
                    ));
                }
                for (step, result, log) in rows {
                    let mut want = table.want(&format!("signals|{name}|{step}")).to_owned();
                    if step == DESTROYED_EMISSION {
                        want = format!("{result}|");
                    }
                    sweep.check(name, &step, format!("{result}|{log}"), want);
                }
            }
        }
        let _ = wait(&scene, drag_cancel(context.native()));
        scene.settle_for(SETTLE_BETWEEN_DRAGS);
        sweep.finish();
    });
}

/// How long a cancelled drag may take to end; a destroyed source shows no end, so its row
/// waits only the grab-release settle (k10) before reading the absence.
const END_DEADLINE: Duration = Duration::from_secs(5);
const ABSENT_END_SETTLE: Duration = Duration::from_millis(300);

/// Begins a real drag (with or without coordinates) and cancels it; rows as the probe's part B.
fn real_drag(
    scene: &Scene,
    widget: &WidgetState,
    log: &Rc<Log>,
    ended: &Cell<bool>,
    coords: bool,
) -> Vec<String> {
    let targets = text_targets();
    ended.set(false);
    log.take();
    let begun = if coords {
        wait(
            scene,
            widget.drag_begin_with_coordinates(
                Some(&targets),
                copy(),
                BUTTON,
                None,
                ORIGIN,
                ORIGIN,
            ),
        )
    } else {
        wait(
            scene,
            widget.drag_begin(Some(&targets), copy(), BUTTON, None),
        )
    };
    let mut rows = vec![format!(
        "{}|{}",
        if begun.is_ok() { "context" } else { "null" },
        log.take()
    )];
    if let Ok(context) = begun {
        let _ = wait(scene, drag_cancel(context.native()));
        if widget.is_destroyed() && !ended.get() {
            scene.settle_for(ABSENT_END_SETTLE);
        } else {
            let start = std::time::Instant::now();
            scene.settle_until(|| {
                ended.get() || log.contains("drag-end") || start.elapsed() > END_DEADLINE
            });
        }
        scene.settle_for(SETTLE_AFTER_DRAG);
        let state = if ended.get() { "ended" } else { "open" };
        rows.push(format!("{state}|{}", log.take()));
    }
    scene.settle_for(SETTLE_BETWEEN_DRAGS);
    rows
}

#[test]
fn real_drags_begin_only_from_a_realized_source_and_cancel_with_failed_then_end() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("real drags");
        for phase in Phase::WITH_OWNER_DROP {
            for coords in [false, true] {
                let log = Rc::new(Log::default());
                let (widget, _placed) = source(&scene, &log, phase);
                let ended = Rc::new(Cell::new(false));
                if !widget.is_destroyed() {
                    let sink = log.clone();
                    widget
                        .connect_drag_begin(move |_| sink.push("drag-begin".to_owned()))
                        .unwrap();
                    let (sink, flag) = (log.clone(), ended.clone());
                    widget
                        .connect_drag_end(move |_| {
                            flag.set(true);
                            sink.push("drag-end".to_owned());
                        })
                        .unwrap();
                    let sink = log.clone();
                    widget
                        .connect_drag_failed(false, move |f| {
                            sink.push(format!("drag-failed({})", result_code(f.result)));
                            false
                        })
                        .unwrap();
                }
                let member = if coords {
                    "drag_begin_with_coordinates"
                } else {
                    "drag_begin"
                };
                let rows = real_drag(&scene, &widget, &log, &ended, coords);
                for (step, got) in ["begin", "cancel"].iter().zip(rows) {
                    let want = table.want(&format!("drag|{}|{member} {step}", phase.label()));
                    sweep.check(
                        member,
                        &format!("{} {step}", phase.label()),
                        got.as_str(),
                        want,
                    );
                }
            }
        }
        sweep.finish();
    });
}

/// Terminal destroy: the drag cancelled after a destroy-in-handler finishes without running the
/// destroyed source's class methods (GTK runs its drag-failed and drag-end class closures).
const DESTROYED_CANCEL: &str = "open|";

#[test]
fn drag_begin_and_end_handlers_disconnect_themselves_and_destroy_the_source_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("drag-begin and drag-end reentrancy");
        for name in ["drag-begin", "drag-end"] {
            for (index, step) in MODES.iter().enumerate() {
                if index == 1 {
                    continue;
                }
                let log = Rc::new(Log::default());
                let (widget, _placed) = source(&scene, &log, Phase::Mapped);
                let ended = Rc::new(Cell::new(false));
                let flag = ended.clone();
                widget.connect_drag_end(move |_| flag.set(true)).unwrap();
                let mode = Rc::new(Mode {
                    log: log.clone(),
                    mode: index,
                    own: Rc::default(),
                });
                connect(&widget, name, mode);
                let mut steps = vec![step.to_string()];
                if index == 2 {
                    steps.push("self-disconnect again".to_owned());
                }
                if index == 3 {
                    steps.push(DESTROYED_EMISSION.to_owned());
                }
                for step in steps {
                    let rows = real_drag(&scene, &widget, &log, &ended, true);
                    for (phase, got) in ["begin", "cancel"].iter().zip(rows) {
                        let mut want = table
                            .want(&format!("reentrancy|{name}|{step} {phase}"))
                            .to_owned();
                        if index == 3
                            && step != DESTROYED_EMISSION
                            && *phase == "cancel"
                            && name == "drag-begin"
                        {
                            want = DESTROYED_CANCEL.to_owned();
                        }
                        sweep.check(name, &format!("{step} {phase}"), got, want);
                    }
                }
            }
        }
        sweep.finish();
    });
}
