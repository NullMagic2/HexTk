//! Module: hex_toolkit.tests.verify_gtk.r04.nb
//! Purpose: Check the GtkNotebook class handlers at their edges, the typed tab setters with
//! repeated writes, and create-window (handler order, first non-NULL return wins, reentrant
//! handlers removing the page or destroying the notebook) against GTK 3.24.
//! Created: 2026-11-27
//! Architecture: A NotebookClass logs each class call and chains to the default (the probe's
//! LogBook subclass, probes/nb.out from V/probes/gtk2-r04/nb.c); signal handlers log beside it.
//! Each row runs on a fresh notebook with pages "p0" "p1" "p2" in one state; a step prints
//! value[log]. GTK's create-window is emitted directly; HexTk emits it when a dragged tab is
//! dropped outside (drop_tab_on_root), which also moves the page into a returned notebook.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::{KEY_FIELDS, Steps, destroyed_or};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::notebook::{
    Notebook, NotebookAction, NotebookClass, NotebookCreateWindowRequest, NotebookError,
    NotebookPageEvent, NotebookPageEventKind, NotebookPageId, NotebookSwitchRequest,
    NotebookTabLabel, NotebookTabPosition,
};
use hex_toolkit::widget::{WidgetFocusDirection, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/nb.out");
const SETTLE: Duration = Duration::from_millis(30);
const DROP_X: i32 = 10;
const DROP_Y: i32 = 20;
const TARGET_NAME: &str = "target";
/// GTK crashes on a destroyed notebook's flag setters (probe row "crash").
const GTK_CRASH_ROWS: [&str; 1] = ["flags"];
/// Terminal destroy: a destroyed notebook refuses every write and emits nothing (no class or
/// signal call, k08); GTK's disposed notebook takes pages and runs its class handlers.
const DESTROYED_ROWS: [(&str, &str); 6] = [
    (
        "insert",
        "end:-1:-/-1[] far:-1:-/-1[] negative:-1:-/-1[] no-tab:-1:-/-1[] \
         parented-child:-1:-/-1[]",
    ),
    (
        "prepend",
        "-1:-/-1[] -1:-/-1/null[] empty:0/0[class:insert_page(e,0),class:page_added(e,0),\
         sig:switch-page(e,0),class:switch_page(e,0)]",
    ),
    (
        "actions",
        "change(0):0:-/-1[] change(99):0:-/-1[] change(-99):0:-/-1[] focus-last:0:-/-1[] \
         focus-first:0:-/-1[] select:0:-/-1[] reorder-unreorderable:0:-/-1[] \
         reorder-to-end:0:-/-1[] move-focus-out:-/-1[]",
    ),
    ("tab_pos", "2 2[] 2[] 2[] 2[] 2[] []"),
    (
        "create_window",
        "no-handlers:null[] all-null:null[] self-disconnect:null[] after-disconnect:null[] \
         first-non-null:null[]",
    ),
    (
        "create_window_reenter",
        "remove-page:null:-/-1[] destroy:null[] after-destroy:null[]",
    ),
];
/// GTK warns ("Can't set a parent...") and inserts a page's content twice; HexTk's insert_page
/// default refuses and leaves the pages (k09 double-parenting row).
const PARENTED_CHILD_ROW: &str = "parented-child:-1:d,p0,p1,p2,a,b,c/1[class:insert_page(p0,0)]";
/// GTK emits create-window directly; HexTk emits it from a dropped tab drag, and a returned
/// notebook takes the page as GTK's do_detach_tab does: the source removes it first.
const DETACH_REMOVAL: &str = "sig:page-removed(p1,1),class:page_removed(p1,1)";
/// After a create-window handler destroyed the notebook, HexTk emits nothing (terminal destroy,
/// k08); GTK's disposed notebook still runs its class handler.
const AFTER_DESTROY_ROW: &str = "after-destroy:null[]";

type Log = Rc<RefCell<Vec<String>>>;

fn kid(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn name(widget: &OwnedWidget) -> String {
    widget.widget_state().get_name().to_string()
}

fn push(log: &Log, entry: String) {
    log.borrow_mut().push(entry);
}

struct LogBook(Log);

impl NotebookClass for LogBook {
    fn insert_page(
        &self,
        notebook: &Notebook,
        content: &OwnedWidget,
        tab: &OwnedWidget,
        position: i32,
    ) -> Result<NotebookPageId, NotebookError> {
        push(
            &self.0,
            format!("class:insert_page({},{position})", name(content)),
        );
        notebook.insert_page_default(content, tab, position)
    }

    fn switch_page(
        &self,
        notebook: &Notebook,
        request: &NotebookSwitchRequest,
    ) -> Result<(), NotebookError> {
        push(
            &self.0,
            format!(
                "class:switch_page({},{})",
                name(&request.page),
                request.index
            ),
        );
        notebook.switch_page_default(request.id)
    }

    fn page_added(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        push(
            &self.0,
            format!("class:page_added({},{})", name(&event.page), event.index),
        );
        Ok(())
    }

    fn page_removed(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        push(
            &self.0,
            format!("class:page_removed({},{})", name(&event.page), event.index),
        );
        Ok(())
    }

    fn page_reordered(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        push(
            &self.0,
            format!(
                "class:page_reordered({},{})",
                name(&event.page),
                event.index
            ),
        );
        Ok(())
    }

    fn create_window(
        &self,
        _: &Notebook,
        request: &NotebookCreateWindowRequest,
    ) -> Result<Option<Notebook>, NotebookError> {
        push(
            &self.0,
            format!(
                "class:create_window({},{},{})",
                name(&request.page),
                request.x,
                request.y
            ),
        );
        Ok(None)
    }

    fn change_current_page(&self, notebook: &Notebook, offset: i32) -> Result<bool, NotebookError> {
        let result = notebook.change_current_page_default(offset);
        let shown = u8::from(*result.as_ref().unwrap_or(&false));
        push(
            &self.0,
            format!("class:change_current_page({offset})={shown}"),
        );
        result
    }

    fn focus_tab(&self, notebook: &Notebook, last: bool) -> Result<bool, NotebookError> {
        let result = notebook.focus_tab_default(last);
        let shown = u8::from(*result.as_ref().unwrap_or(&false));
        push(
            &self.0,
            format!("class:focus_tab({})={shown}", u8::from(last)),
        );
        result
    }

    fn select_page(&self, notebook: &Notebook, move_focus: bool) -> Result<bool, NotebookError> {
        let result = notebook.select_page_default(move_focus);
        let shown = u8::from(*result.as_ref().unwrap_or(&false));
        push(
            &self.0,
            format!("class:select_page({})={shown}", u8::from(move_focus)),
        );
        result
    }

    fn move_focus_out(
        &self,
        notebook: &Notebook,
        direction: WidgetFocusDirection,
    ) -> Result<(), NotebookError> {
        push(&self.0, "class:move_focus_out(0)".to_owned());
        notebook.move_focus_out_default(direction)
    }

    fn reorder_tab(
        &self,
        notebook: &Notebook,
        forward: bool,
        to_end: bool,
    ) -> Result<bool, NotebookError> {
        let result = notebook.reorder_tab_default(forward, to_end);
        let shown = u8::from(*result.as_ref().unwrap_or(&false));
        // GTK_DIR_RIGHT is 5 in the probe's log.
        push(
            &self.0,
            format!("class:reorder_tab(5,{})={shown}", u8::from(to_end)),
        );
        result
    }
}

struct Row {
    notebook: Notebook,
    steps: Steps,
    log: Log,
}

impl Row {
    fn add(&mut self, value: impl std::fmt::Display) {
        self.steps.add(value);
    }

    fn step(&mut self, value: impl std::fmt::Display) {
        let log = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.steps.add(format!("{value}[{log}]"));
        self.steps.take();
    }

    fn pages(&self) -> String {
        let snapshot = self.notebook.snapshot();
        let names: Vec<String> = snapshot
            .pages
            .iter()
            .map(|p| name(&p.content.object))
            .collect();
        let list = if names.is_empty() {
            "-".to_owned()
        } else {
            names.join(",")
        };
        format!("{list}/{}", self.notebook.current_page())
    }

    fn id_at(&self, index: i32) -> Option<NotebookPageId> {
        self.notebook.nth_page(index).map(|page| page.id)
    }
}

fn watch(notebook: &Notebook, log: &Log) {
    let sink = log.clone();
    notebook.connect_switch_page(move |request| {
        push(
            &sink,
            format!("sig:switch-page({},{})", name(&request.page), request.index),
        )
    });
    let sink = log.clone();
    notebook.connect_page_event(move |event| {
        let signal = match event.kind {
            NotebookPageEventKind::Added => "page-added",
            NotebookPageEventKind::Removed => "page-removed",
            NotebookPageEventKind::Reordered => "page-reordered",
        };
        push(
            &sink,
            format!("sig:{signal}({},{})", name(&event.page), event.index),
        );
    });
}

type Member = fn(&mut Row);

fn position_number(position: NotebookTabPosition) -> i32 {
    match position {
        NotebookTabPosition::Left => 0,
        NotebookTabPosition::Right => 1,
        NotebookTabPosition::Top => 2,
        NotebookTabPosition::Bottom => 3,
    }
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("insert", |row| {
            for (label, content, tab, menu, position) in [
                ("end", "a", Some("ta"), Some("ma"), -1),
                ("far", "b", Some("tb"), None, 99),
                ("negative", "c", Some("tc"), Some("mc"), -5),
                ("no-tab", "d", None, None, 0),
            ] {
                let tab: NotebookTabLabel = match tab {
                    Some(tab) => NotebookTabLabel::Widget(kid(tab)),
                    None => NotebookTabLabel::Automatic,
                };
                let menu = menu.map(kid);
                let index = row
                    .notebook
                    .insert_page_menu(&kid(content), tab, menu.as_ref(), position)
                    .ok()
                    .and_then(|id| row.notebook.page_num(id).ok())
                    .map_or(-1, |index| index as i64);
                let now = format!("{label}:{index}:{}", row.pages());
                row.step(now);
            }
            let content = row.notebook.nth_page(1).map(|page| page.content.object);
            let index = content
                .and_then(|content| {
                    row.notebook
                        .insert_page_menu(&content, &kid("tx"), None, 0)
                        .ok()
                })
                .and_then(|id| row.notebook.page_num(id).ok())
                .map_or(-1, |index| index as i64);
            let now = format!("parented-child:{index}:{}", row.pages());
            row.step(now);
        }),
        ("prepend", |row| {
            let index = row
                .notebook
                .prepend_page(&kid("a"), &kid("ta"))
                .ok()
                .and_then(|id| row.notebook.page_num(id).ok())
                .map_or(-1, |index| index as i64);
            let now = format!("{index}:{}", row.pages());
            row.step(now);
            let id = row
                .notebook
                .prepend_page(&kid("b"), NotebookTabLabel::Automatic)
                .ok();
            let index = id
                .and_then(|id| row.notebook.page_num(id).ok())
                .map_or(-1, |index| index as i64);
            let text = id
                .and_then(|id| row.notebook.tab_label_text(id).ok().flatten())
                .unwrap_or_else(|| "null".to_owned());
            let now = format!("{index}:{}/{text}", row.pages());
            row.step(now);
            let empty = Notebook::with_class(Rc::new(LogBook(row.log.clone())));
            let sink = row.log.clone();
            empty.connect_switch_page(move |request| {
                push(
                    &sink,
                    format!("sig:switch-page({},{})", name(&request.page), request.index),
                )
            });
            let index = empty
                .prepend_page(&kid("e"), &kid("te"))
                .ok()
                .and_then(|id| empty.page_num(id).ok())
                .map_or(-1, |index| index as i64);
            row.step(format!("empty:{index}/{}", empty.current_page()));
        }),
        ("remove_reorder_switch", |row| {
            // GTK's remove_page(99) finds no page and removes nothing; -1 removes the last.
            if let Some(id) = row.id_at(99) {
                let _ = row.notebook.remove_page(id);
            }
            let now = format!("remove-far:{}", row.pages());
            row.step(now);
            let last = row.notebook.n_pages() as i32 - 1;
            if let Some(id) = row.id_at(last) {
                let _ = row.notebook.remove_page(id);
            }
            let now = format!("remove-last:{}", row.pages());
            row.step(now);
            let first = row.id_at(0);
            for (label, position) in [
                ("reorder-same", 0),
                ("reorder-end", -1),
                ("reorder-far", 99),
            ] {
                if let Some(id) = first {
                    let _ = row.notebook.reorder_page(id, position);
                }
                let now = format!("{label}:{}", row.pages());
                row.step(now);
            }
            let current = row.notebook.current_page();
            for (label, index) in [
                ("switch-current", current),
                ("switch-far", 99),
                ("switch-last", -1),
            ] {
                let _ = row.notebook.set_current_page(index);
                let now = format!("{label}:{}", row.pages());
                row.step(now);
            }
        }),
        ("actions", |row| {
            for offset in [0, 99, -99] {
                let result = row
                    .notebook
                    .activate_action(NotebookAction::ChangeCurrentPage(offset))
                    .unwrap_or(false);
                let now = format!("change({offset}):{}:{}", u8::from(result), row.pages());
                row.step(now);
            }
            for (label, last) in [("focus-last", true), ("focus-first", false)] {
                let result = row
                    .notebook
                    .activate_action(NotebookAction::FocusTab { last })
                    .unwrap_or(false);
                let now = format!("{label}:{}:{}", u8::from(result), row.pages());
                row.step(now);
            }
            let result = row
                .notebook
                .activate_action(NotebookAction::SelectPage { move_focus: true })
                .unwrap_or(false);
            let now = format!("select:{}:{}", u8::from(result), row.pages());
            row.step(now);
            let result = row
                .notebook
                .activate_action(NotebookAction::ReorderTab {
                    forward: true,
                    to_end: false,
                })
                .unwrap_or(false);
            let now = format!("reorder-unreorderable:{}:{}", u8::from(result), row.pages());
            row.step(now);
            let current = row.notebook.current_page().max(0);
            if let Some(id) = row.id_at(current) {
                let _ = row.notebook.set_tab_reorderable(id, true);
            }
            row.log.borrow_mut().clear();
            let result = row
                .notebook
                .activate_action(NotebookAction::ReorderTab {
                    forward: true,
                    to_end: true,
                })
                .unwrap_or(false);
            let now = format!("reorder-to-end:{}:{}", u8::from(result), row.pages());
            row.step(now);
            let _ = row.notebook.activate_action(NotebookAction::MoveFocusOut(
                WidgetFocusDirection::TabForward,
            ));
            let now = format!("move-focus-out:{}", row.pages());
            row.step(now);
        }),
        ("flags", |row| {
            let flags: [(&str, fn(&Notebook) -> bool, fn(&Notebook, bool)); 3] = [
                ("scrollable", Notebook::get_scrollable, |n, v| {
                    let _ = n.set_scrollable(v);
                }),
                ("show-border", Notebook::show_border, |n, v| {
                    let _ = n.set_show_border(v);
                }),
                ("show-tabs", Notebook::show_tabs, |n, v| {
                    let _ = n.set_show_tabs(v);
                }),
            ];
            for (label, get, set) in flags {
                let initial = get(&row.notebook);
                row.add(format!("{label}:{}", u8::from(initial)));
                for value in [!initial, !initial, initial] {
                    set(&row.notebook, value);
                    let names = row.steps.take();
                    row.add(format!("{}{names}", u8::from(get(&row.notebook))));
                }
            }
            row.step("");
        }),
        ("tab_pos", |row| {
            row.add(position_number(row.notebook.tab_position()));
            for position in [
                NotebookTabPosition::Left,
                NotebookTabPosition::Left,
                NotebookTabPosition::Right,
                NotebookTabPosition::Bottom,
                NotebookTabPosition::Top,
            ] {
                let _ = row.notebook.set_tab_position(position);
                let names = row.steps.take();
                row.add(format!(
                    "{}{names}",
                    position_number(row.notebook.tab_position())
                ));
            }
            row.step("");
        }),
        ("create_window", |row| {
            let target = Notebook::new();
            let notebook = row.notebook.clone();
            let emit = |row: &Row| create(row, &target);
            let now = format!("no-handlers:{}", emit(row));
            row.step(now);
            let log = row.log.clone();
            let a = notebook.connect_create_window(move |request| {
                push(
                    &log,
                    format!("h1({},{},{})", name(&request.page), request.x, request.y),
                );
                None
            });
            let log = row.log.clone();
            let c = notebook.connect_create_window(move |_| {
                push(&log, "h3".to_owned());
                None
            });
            let now = format!("all-null:{}", emit(row));
            row.step(now);
            notebook.disconnect_create_window(a);
            notebook.disconnect_create_window(c);
            let log = row.log.clone();
            let own: Rc<RefCell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
            let slot = own.clone();
            let weak = notebook.downgrade();
            let id = notebook.connect_create_window(move |_| {
                push(&log, "disconnect".to_owned());
                if let (Some(notebook), Some(id)) = (weak.upgrade(), *slot.borrow()) {
                    notebook.disconnect_create_window(id);
                }
                None
            });
            *own.borrow_mut() = Some(id);
            let log = row.log.clone();
            let c = notebook.connect_create_window(move |_| {
                push(&log, "h3".to_owned());
                None
            });
            let now = format!("self-disconnect:{}", emit(row));
            row.step(now);
            let now = format!("after-disconnect:{}", emit(row));
            row.step(now);
            notebook.disconnect_create_window(c);
            let log = row.log.clone();
            notebook.connect_create_window(move |request| {
                push(
                    &log,
                    format!("h1({},{},{})", name(&request.page), request.x, request.y),
                );
                None
            });
            let log = row.log.clone();
            let chosen = target.clone();
            notebook.connect_create_window(move |_| {
                push(&log, "h2".to_owned());
                Some(chosen.clone())
            });
            let log = row.log.clone();
            notebook.connect_create_window(move |_| {
                push(&log, "h3".to_owned());
                None
            });
            let now = format!("first-non-null:{}", emit(row));
            row.step(now);
        }),
        ("create_window_reenter", |row| {
            let target = Notebook::new();
            let notebook = row.notebook.clone();
            let log = row.log.clone();
            let weak = notebook.downgrade();
            let remover = notebook.connect_create_window(move |request| {
                push(&log, "remove".to_owned());
                if let Some(notebook) = weak.upgrade() {
                    let _ = notebook.remove_page(request.id);
                }
                None
            });
            let log = row.log.clone();
            notebook.connect_create_window(move |_| {
                push(&log, "h3".to_owned());
                None
            });
            let result = create(row, &target);
            let now = format!("remove-page:{result}:{}", row.pages());
            row.step(now);
            notebook.disconnect_create_window(remover);
            let log = row.log.clone();
            let weak = notebook.downgrade();
            notebook.connect_create_window(move |_| {
                push(&log, "destroy".to_owned());
                if let Some(notebook) = weak.upgrade() {
                    notebook.widget().destroy();
                }
                None
            });
            let page = row.id_at(0);
            let now = format!("destroy:{}", create_page(row, &target, page));
            row.step(now);
            let now = format!("after-destroy:{}", create_page(row, &target, page));
            row.step(now);
        }),
    ]
}

/// Drags page 1 out and drops it outside: create-window handlers, then the class, choose.
fn create(row: &Row, target: &Notebook) -> String {
    create_page(row, target, row.id_at(1))
}

/// The target notebook carries the name "target", which identifies it among returns.
fn create_page(row: &Row, target: &Notebook, page: Option<NotebookPageId>) -> String {
    let _ = target.widget().set_name(Some(TARGET_NAME));
    let Some(id) = page else {
        return "null".to_owned();
    };
    let _ = row.notebook.set_tab_detachable(id, true);
    let Ok(drag) = row.notebook.begin_tab_drag(id) else {
        return "null".to_owned();
    };
    match row.notebook.drop_tab_on_root(&drag, DROP_X, DROP_Y) {
        Ok(Some((destination, _)))
            if destination.widget().get_name() == target.widget().get_name() =>
        {
            "target".to_owned()
        }
        Ok(Some(_)) => "other".to_owned(),
        _ => "null".to_owned(),
    }
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (member_name, member) in members() {
                if !names.contains(&member_name)
                    || (phase == Phase::Destroyed && GTK_CRASH_ROWS.contains(&member_name))
                {
                    continue;
                }
                let log: Log = Rc::new(RefCell::new(Vec::new()));
                let notebook = Notebook::with_class(Rc::new(LogBook(log.clone())));
                for index in 0..3 {
                    notebook
                        .append_page(&kid(&format!("p{index}")), &kid(&format!("t{index}")))
                        .unwrap();
                }
                watch(&notebook, &log);
                let owned = OwnedWidget::new(notebook.clone());
                let placed = scene.place(&owned, phase);
                scene.settle_for(SETTLE);
                log.borrow_mut().clear();
                let mut row = Row {
                    notebook: notebook.clone(),
                    steps: Steps::new(Some(Notes::watch(&notebook.widget()))),
                    log,
                };
                member(&mut row);
                let got = row.steps.finish();
                drop(placed);
                let gtk = table.want(&format!("{}|{member_name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, member_name, gtk).to_owned()
                } else {
                    live_row(member_name, gtk)
                };
                sweep.check(member_name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

/// GTK's live row with the named HexTk rows above put in.
fn live_row(member: &str, gtk: &str) -> String {
    let steps: Vec<String> = gtk
        .split(' ')
        .map(|step| {
            if step.starts_with("parented-child:") {
                PARENTED_CHILD_ROW.to_owned()
            } else if member == "create_window" && step.starts_with("first-non-null:") {
                step.replace("h2]", &format!("h2,{DETACH_REMOVAL}]"))
            } else if step.starts_with("after-destroy:") {
                AFTER_DESTROY_ROW.to_owned()
            } else {
                step.to_owned()
            }
        })
        .collect();
    steps.join(" ")
}

#[test]
fn notebook_insert_and_prepend_class_handlers_take_edge_positions_like_gtk() {
    sweep_members("notebook insert and prepend", &["insert", "prepend"]);
}

#[test]
fn notebook_remove_reorder_and_switch_class_handlers_take_edges_like_gtk() {
    sweep_members(
        "notebook remove, reorder and switch",
        &["remove_reorder_switch"],
    );
}

#[test]
fn notebook_action_class_handlers_take_edges_without_focus_like_gtk() {
    sweep_members("notebook actions", &["actions"]);
}

#[test]
fn notebook_tab_setters_take_repeated_writes_and_notify_once_like_gtk() {
    sweep_members("notebook tab setters", &["flags", "tab_pos"]);
}

#[test]
fn notebook_create_window_dispatches_handlers_then_the_class_like_gtk() {
    sweep_members("notebook create-window", &["create_window"]);
}

#[test]
fn notebook_create_window_survives_reentrant_handlers_like_gtk() {
    sweep_members(
        "notebook create-window reentrancy",
        &["create_window_reenter"],
    );
}
