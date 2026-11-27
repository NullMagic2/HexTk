//! Module: hex_toolkit.tests.verify_gtk.k09.listbox
//! Purpose: Sweep GtkListBox and GtkListBoxRow members, selection signals, properties,
//! keybinding signals, guarded inputs and constructors against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/listbox.out (V/probes/gtk-k09/listbox.c). Each row builds
//! a fresh list box holding the named rows ra, rb and rc, places it in the phase and logs the
//! list's notify names, the rows' activatable/selectable notifies ("n:rb:activatable") and the
//! list signals ("selected:rb", "rows-changed", "activated:rb", "select-all"). GTK's disposed
//! list box keeps taking writes (crashing on some); terminal destroy refuses them (named rows
//! below). GTK's unguarded select of another list's row is left out (see the batch report).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::list_box::{ListBox, ListBoxAction, ListBoxMovementStep, ListBoxRow};
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::widget::WidgetStateFlags;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/listbox.out");
const LIST_PROPS: [&str; 2] = ["selection-mode", "activate-on-single-click"];
/// GTK's disposed list box keeps taking rows, selections and policy; terminal destroy refuses
/// them (and a destroyed list's rows were destroyed with it, so they refuse too).
const DESTROYED_ROWS: [(&str, &str); 16] = [
    ("select_all", "1 1 | null - | -|[]"),
    ("unselect_all", "1 1 | null - | -|[]"),
    ("drag_highlight_row", "0 0|[]"),
    ("insert", "1 1 | null - | - -1|[]"),
    ("prepend", "1 1 | null - | - -1|[]"),
    ("insert plain", "1 1 | null - | - bare -9|[]"),
    ("select_row", "1 1 | null - | - 0|[]"),
    ("unselect_row", "1 1 | null - | -|[]"),
    ("set_selection_mode", "1 1 | null - | -|[]"),
    ("set_selection_mode none", "1 1 | null - | -|[]"),
    ("set_activate_on_single_click", "1 1 | null - | -|[]"),
    ("set_placeholder", "1 1 | null - | - orphan 1|[]"),
    ("row set_activatable", "1 1|[]"),
    ("row set_selectable", "1 1 1 1 | null - | -|[]"),
    ("set_adjustment", "null null|[]"),
    ("prop:row", "true|true|[]|[]"),
];
/// GTK crashes on these destroyed rows; terminal destroy alone defines them.
const CRASHED_ROWS: [(&str, &str); 4] = [
    ("remove", "1 1 | null - | - orphan|[]"),
    ("remove selected", "1 1 | null - | - 0|[]"),
    ("set_sort_func", "1 1 | null - | - -1|[]"),
    ("row get_index", "-1 -1 -1 1|[]"),
];
/// GTK parents a row that already sits in another list (after warning "Can't set a parent on
/// widget which has a parent"); HexTk refuses the double admission. The later rows follow.
const MISUSE_ROWS: [(&str, &str); 6] = [
    ("insert row of another list", "1 1 | null - | ra,rb,rc|[]"),
    ("insert 99", "1 1 | null - | ra,rb,rc,rd 3|[]"),
    (
        "set_selection_mode browse",
        "2 1 | null - | ra,rb,rc,rd|[n:selection-mode]",
    ),
    ("unselect_all browse", "2 1 | null - | ra,rb,rc,rd|[]"),
    ("drag_unhighlight_row none", "0 1 | null - | ra,rb,rc,rd|[]"),
    ("set_placeholder null", "0 1 | null - | ra,rb,rc,rd|[]"),
];

fn row(name: &'static str, log: &Log) -> ListBoxRow {
    let row = ListBoxRow::new();
    row.widget().set_name(Some(name)).unwrap();
    row.widget().show().unwrap();
    let sink = log.clone();
    row.widget().connect_notify(None, move |event| {
        if matches!(event.name, "activatable" | "selectable") {
            sink.push(&format!("n:{name}:{}", event.name));
        }
    });
    row
}

struct Subject {
    list: ListBox,
    rows: [ListBoxRow; 4],
    owned: OwnedWidget,
}

impl Subject {
    fn make(log: &Log) -> Self {
        let list = ListBox::new();
        let rows = [
            row("ra", log),
            row("rb", log),
            row("rc", log),
            row("rd", log),
        ];
        for r in &rows[..3] {
            list.insert(OwnedWidget::new(r.clone()), -1).unwrap();
        }
        let owned = OwnedWidget::new(list.clone());
        Self { list, rows, owned }
    }

    fn watch(&self, log: &Log) {
        watch(&self.list.widget(), &LIST_PROPS, log);
        let sink = log.clone();
        self.list.connect_row_selected(move |r| {
            let name = wname(r.as_ref().map(|r| r.widget()).as_ref());
            sink.push(&format!("selected:{name}"));
        });
        let sink = log.clone();
        self.list
            .connect_selected_rows_changed(move |_| sink.push("rows-changed"));
        let sink = log.clone();
        self.list.connect_row_activated(move |r| {
            sink.push(&format!("activated:{}", r.widget().get_name()));
        });
        self.list.connect_select_all(log.hook_ref("select-all"));
        self.list.connect_unselect_all(log.hook_ref("unselect-all"));
        log.take();
    }
}

trait HookRef {
    fn hook_ref(&self, name: &'static str) -> Box<dyn Fn(&ListBox)>;
}

impl HookRef for Log {
    fn hook_ref(&self, name: &'static str) -> Box<dyn Fn(&ListBox)> {
        let log = self.clone();
        Box::new(move |_| log.push(name))
    }
}

fn mode_code(mode: ListSelectionMode) -> i32 {
    match mode {
        ListSelectionMode::None => 0,
        ListSelectionMode::Single => 1,
        ListSelectionMode::Browse => 2,
        ListSelectionMode::Multiple => 3,
    }
}

fn selected(list: &ListBox) -> String {
    let names: Vec<String> = list
        .selected_rows()
        .iter()
        .map(|r| r.widget().get_name().to_string())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn visible_rows(list: &ListBox) -> String {
    let names: Vec<String> = list
        .rows()
        .iter()
        .filter(|r| r.widget().is_child_visible())
        .map(|r| r.widget().get_name().to_string())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn state(list: &ListBox) -> String {
    format!(
        "{} {} | {} {} | {}",
        mode_code(list.selection_mode()),
        b01(list.activate_on_single_click()),
        wname(list.selected_row().map(|r| r.widget()).as_ref()),
        selected(list),
        public_kids(&list.widget())
    )
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("insert", |s, _| {
            let _ = s.list.insert(OwnedWidget::new(s.rows[3].clone()), 1);
            format!("{} {}", state(&s.list), s.rows[3].index())
        }),
        ("prepend", |s, _| {
            let _ = s.list.prepend(OwnedWidget::new(s.rows[3].clone()));
            format!("{} {}", state(&s.list), s.rows[3].index())
        }),
        ("insert plain", |s, log| {
            let d = kid("d", log);
            let r = s.list.insert(d.clone(), -1);
            let wrapped = d
                .widget_state()
                .container_parent()
                .is_some_and(|p| p.get_name().as_ref() == "GtkListBoxRow");
            let index = r.ok().map_or(-9, |r| r.index());
            let shape = if wrapped { "wrapped" } else { "bare" };
            format!("{} {shape} {index}", state(&s.list))
        }),
        ("remove", |s, _| {
            let _ = s.list.remove(&s.rows[1]);
            let parent = s.rows[1].widget().container_parent();
            let shape = if parent.is_some() {
                "parented"
            } else {
                "orphan"
            };
            format!("{} {shape}", state(&s.list))
        }),
        ("remove selected", |s, log| {
            let _ = s.list.select_row(Some(&s.rows[1]));
            log.take();
            let _ = s.list.remove(&s.rows[1]);
            format!("{} {}", state(&s.list), b01(s.rows[1].is_selected()))
        }),
        ("select_row", |s, _| {
            let _ = s.list.select_row(Some(&s.rows[1]));
            let _ = s.list.select_row(Some(&s.rows[1]));
            format!("{} {}", state(&s.list), b01(s.rows[1].is_selected()))
        }),
        ("select_row null", |s, log| {
            let _ = s.list.select_row(Some(&s.rows[1]));
            log.take();
            let _ = s.list.select_row(None);
            state(&s.list)
        }),
        ("unselect_row", |s, log| {
            let _ = s.list.select_row(Some(&s.rows[1]));
            log.take();
            let _ = s.list.unselect_row(&s.rows[1]);
            let _ = s.list.unselect_row(&s.rows[1]);
            state(&s.list)
        }),
        ("select_all", |s, log| {
            let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            log.take();
            let _ = s.list.select_all();
            let _ = s.list.select_all();
            state(&s.list)
        }),
        ("select_all single", |s, _| {
            let _ = s.list.select_all();
            state(&s.list)
        }),
        ("unselect_all", |s, log| {
            let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.list.select_all();
            log.take();
            let _ = s.list.unselect_all();
            let _ = s.list.unselect_all();
            state(&s.list)
        }),
        ("set_selection_mode", |s, _| {
            let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            state(&s.list)
        }),
        ("set_selection_mode none", |s, log| {
            let _ = s.list.select_row(Some(&s.rows[1]));
            log.take();
            let _ = s.list.set_selection_mode(ListSelectionMode::None);
            state(&s.list)
        }),
        ("set_activate_on_single_click", |s, _| {
            s.list.set_activate_on_single_click(false);
            s.list.set_activate_on_single_click(false);
            state(&s.list)
        }),
        ("get_row_at_index", |s, _| {
            let at = |i: i32| wname(s.list.row_at_index(i).map(|r| r.widget()).as_ref());
            format!("{} {} {}", at(1), at(-1), at(9))
        }),
        ("set_placeholder", |s, log| {
            let p = kid("p", log);
            let _ = s.list.set_placeholder(Some(p.clone()));
            let w = p.widget_state();
            let shape = if w.container_parent().is_some() {
                "parented"
            } else {
                "orphan"
            };
            format!("{} {shape} {}", state(&s.list), b01(w.is_child_visible()))
        }),
        ("set_filter_func", |s, _| {
            let _ = s.list.set_filter_func(Some(Rc::new(|r: &ListBoxRow| {
                r.widget().get_name().as_ref() != "rb"
            })));
            format!("{} {}", state(&s.list), visible_rows(&s.list))
        }),
        ("set_filter_func null", |s, log| {
            let _ = s.list.set_filter_func(Some(Rc::new(|r: &ListBoxRow| {
                r.widget().get_name().as_ref() != "rb"
            })));
            log.take();
            let _ = s.list.set_filter_func(None);
            format!("{} {}", state(&s.list), visible_rows(&s.list))
        }),
        ("set_sort_func", |s, _| {
            let _ = s
                .list
                .set_sort_func(Some(Rc::new(|a: &ListBoxRow, b: &ListBoxRow| {
                    b.widget().get_name().cmp(&a.widget().get_name())
                })));
            format!("{} {}", state(&s.list), s.rows[0].index())
        }),
        ("set_header_func", |s, _| {
            let called = Rc::new(Cell::new(false));
            let flag = called.clone();
            let _ = s.list.set_header_func(Some(Rc::new(
                move |r: &ListBoxRow, before: Option<&ListBoxRow>| {
                    flag.set(true);
                    if before.is_some() && r.header().is_none() {
                        let h = hex_toolkit::Label::new("H");
                        h.widget().set_name(Some("h")).unwrap();
                        let _ = r.set_header(Some(OwnedWidget::new(h)));
                    }
                },
            )));
            let header = |i: usize| wname(s.rows[i].header().map(|h| h.widget_state()).as_ref());
            let called = if called.get() { "called" } else { "idle" };
            format!("{} {} {called}", header(0), header(1))
        }),
        ("drag_highlight_row", |s, _| {
            let _ = s.list.drag_highlight_row(&s.rows[1]);
            let flags = |r: &ListBoxRow| {
                r.widget()
                    .get_state_flags()
                    .contains(WidgetStateFlags::DROP_ACTIVE)
            };
            let on = flags(&s.rows[1]);
            let _ = s.list.drag_unhighlight_row();
            format!("{} {}", b01(on), b01(flags(&s.rows[1])))
        }),
        ("selected_foreach", |s, log| {
            let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.list.select_all();
            log.take();
            s.list.selected_foreach(|_, _| {}).to_string()
        }),
        ("set_adjustment", |s, _| {
            let before = if s.list.adjustment().is_some() {
                "adj"
            } else {
                "null"
            };
            let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
            s.list.set_adjustment(Some(adjustment.clone()));
            let after = match s.list.adjustment() {
                Some(a) if a.same_owner(&adjustment) => "set",
                Some(_) => "other",
                None => "null",
            };
            format!("{before} {after}")
        }),
        ("row set_activatable", |s, _| {
            let r = &s.rows[1];
            let _ = r.set_activatable(false);
            let _ = r.set_activatable(false);
            format!("{} {}", b01(r.activatable()), b01(r.selectable()))
        }),
        ("row set_selectable", |s, log| {
            let r = &s.rows[1];
            let _ = s.list.select_row(Some(r));
            log.take();
            let _ = r.set_selectable(false);
            let _ = r.set_selectable(false);
            format!(
                "{} {} {}",
                b01(r.activatable()),
                b01(r.selectable()),
                state(&s.list)
            )
        }),
        ("row changed", |s, log| {
            let _ = s.list.set_filter_func(Some(Rc::new(|r: &ListBoxRow| {
                r.widget().get_name().as_ref() != "rb"
            })));
            log.take();
            let r = &s.rows[1];
            let _ = r.widget().set_name(Some("rx"));
            let _ = r.changed();
            let shown = visible_rows(&s.list);
            let _ = r.widget().set_name(Some("rb"));
            shown
        }),
        ("row set_header", |s, log| {
            let h = kid("h", log);
            let _ = s.rows[1].set_header(Some(h.clone()));
            let parent = h.widget_state().container_parent();
            let shape = match parent {
                Some(p) if p.get_name().as_ref() == "rb" => "row",
                Some(_) => "other",
                None => "orphan",
            };
            format!(
                "{} {shape}",
                wname(s.rows[1].header().map(|h| h.widget_state()).as_ref())
            )
        }),
        ("row get_index", |s, _| {
            format!(
                "{} {} {} {}",
                s.rows[0].index(),
                s.rows[2].index(),
                s.rows[3].index(),
                b01(s.rows[0].is_selected())
            )
        }),
        ("row activate", |s, _| {
            let _ = s.rows[1].activate();
            state(&s.list)
        }),
        ("getters", |s, _| state(&s.list)),
    ]
}

fn sweep_members(names: &'static [&'static str], title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let result = run(&s, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("lb.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    let crashed = destroyed_or(&CRASHED_ROWS, name, gtk);
                    destroyed_or(&DESTROYED_ROWS, name, crashed)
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
fn list_box_row_admission_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "insert",
            "prepend",
            "insert plain",
            "remove",
            "remove selected",
            "get_row_at_index",
            "getters",
        ],
        "list box rows",
    );
}

#[test]
fn list_box_selection_members_select_and_signal_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "select_row",
            "select_row null",
            "unselect_row",
            "select_all",
            "select_all single",
            "unselect_all",
            "set_selection_mode",
            "set_selection_mode none",
            "selected_foreach",
        ],
        "list box selection",
    );
}

#[test]
fn list_box_policy_and_callback_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_activate_on_single_click",
            "set_placeholder",
            "set_filter_func",
            "set_filter_func null",
            "set_sort_func",
            "set_header_func",
            "drag_highlight_row",
            "set_adjustment",
        ],
        "list box policy",
    );
}

#[test]
fn list_box_row_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "row set_activatable",
            "row set_selectable",
            "row changed",
            "row set_header",
            "row get_index",
            "row activate",
        ],
        "list box row members",
    );
}

#[test]
fn list_box_and_row_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("list box properties");
        for phase in Phase::ALL {
            for name in LIST_PROPS {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let show = |l: &ListBox| match name {
                    "selection-mode" => ["none", "single", "browse", "multiple"]
                        [mode_code(l.selection_mode()) as usize]
                        .to_owned(),
                    _ => l.activate_on_single_click().to_string(),
                };
                let write = |l: &ListBox| match name {
                    "selection-mode" => {
                        let _ = l.set_selection_mode(ListSelectionMode::Multiple);
                    }
                    _ => l.set_activate_on_single_click(false),
                };
                let default = show(&s.list);
                write(&s.list);
                let first = log.take();
                write(&s.list);
                let got = format!("{default}|{}|{first}|{}", show(&s.list), log.take());
                let gtk = table.want(&format!("lb.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            for name in ["activatable", "selectable"] {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let r = &s.rows[1];
                let show = |r: &ListBoxRow| match name {
                    "activatable" => r.activatable().to_string(),
                    _ => r.selectable().to_string(),
                };
                let write = |r: &ListBoxRow| {
                    let _ = match name {
                        "activatable" => r.set_activatable(false),
                        _ => r.set_selectable(false),
                    };
                };
                let default = show(r);
                write(r);
                let first = log.take();
                write(r);
                let got = format!("{default}|{}|{first}|{}", show(r), log.take());
                let gtk = table.want(&format!("row.{}|prop:{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, "prop:row", gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn list_case(s: &Subject, name: &str) -> SignalCase {
    let list = s.list.clone();
    let rows = s.rows.clone();
    let (p, q) = (list.clone(), list.clone());
    let kind = name.to_owned();
    let trigger: Box<dyn Fn()> = match name {
        "row-activated" => {
            let rb = rows[1].clone();
            Box::new(move || {
                let _ = rb.activate();
            })
        }
        "row-selected" | "selected-rows-changed" => {
            let l = list.clone();
            Box::new(move || {
                let selected = l.selected_row();
                let next = if selected.is_some_and(|r| r.same_row(&rows[0])) {
                    &rows[1]
                } else {
                    &rows[0]
                };
                let _ = l.select_row(Some(next));
            })
        }
        "select-all" => {
            let l = list.clone();
            Box::new(move || {
                let _ = l.emit_select_all();
            })
        }
        "unselect-all" => {
            let l = list.clone();
            Box::new(move || {
                let _ = l.emit_unselect_all();
            })
        }
        other => {
            let action = match other {
                "activate-cursor-row" => ListBoxAction::ActivateCursorRow,
                "toggle-cursor-row" => ListBoxAction::ToggleCursorRow,
                _ => ListBoxAction::MoveCursor,
            };
            let l = list.clone();
            Box::new(move || {
                let _ = l.emit_cursor_action(
                    action,
                    ListBoxMovementStep::DisplayLines,
                    1,
                    false,
                    false,
                );
            })
        }
    };
    SignalCase {
        widget: list.widget(),
        connect: Box::new(move |hook: Hook| {
            let id = match kind.as_str() {
                "row-activated" => p.connect_row_activated(move |_| hook()),
                "row-selected" => p.connect_row_selected(move |_| hook()),
                "selected-rows-changed" => p.connect_selected_rows_changed(move |_| hook()),
                "select-all" => p.connect_select_all(move |_| hook()),
                "unselect-all" => p.connect_unselect_all(move |_| hook()),
                "activate-cursor-row" => {
                    p.connect_cursor_action(ListBoxAction::ActivateCursorRow, move |_| hook())
                }
                "toggle-cursor-row" => {
                    p.connect_cursor_action(ListBoxAction::ToggleCursorRow, move |_| hook())
                }
                _ => p.connect_cursor_action(ListBoxAction::MoveCursor, move |_| hook()),
            };
            Some(id)
        }),
        disconnect: Rc::new(move |id| q.disconnect(id)),
        trigger,
    }
}

#[test]
fn list_box_and_row_signals_dispatch_and_die_with_their_owner_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("list box signals");
        let names = [
            "row-activated",
            "row-selected",
            "selected-rows-changed",
            "select-all",
            "unselect-all",
            "activate-cursor-row",
            "toggle-cursor-row",
            "move-cursor",
        ];
        for name in names {
            let log = Log::default();
            let s = Subject::make(&log);
            let _placed = scene.place(&s.owned, Phase::Mapped);
            if matches!(name, "select-all" | "unselect-all") {
                let _ = s.list.set_selection_mode(ListSelectionMode::Multiple);
            }
            check_signal(&mut sweep, &table, name, &list_case(&s, name));
        }
        let log = Log::default();
        let s = Subject::make(&log);
        let _placed = scene.place(&s.owned, Phase::Mapped);
        let rb = s.rows[1].clone();
        let (p, q, r) = (rb.clone(), rb.clone(), rb.clone());
        let case = SignalCase {
            widget: rb.widget(),
            connect: Box::new(move |hook: Hook| Some(p.connect_activate(move |_| hook()))),
            disconnect: Rc::new(move |id| q.disconnect_activate(id)),
            trigger: Box::new(move || {
                let _ = r.activate();
            }),
        };
        check_signal(&mut sweep, &table, "activate", &case);
        sweep.finish();
    });
}

#[test]
fn list_box_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("list box limits");
        let log = Log::default();
        let s = Subject::make(&log);
        s.watch(&log);
        let other = Subject::make(&log);
        log.take();
        let mut row_check = |name: &str, got: String| {
            let gtk = table.want(&format!("boundary|{name}"));
            let want = destroyed_or(&MISUSE_ROWS, name, gtk);
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let refused = s
            .list
            .insert(OwnedWidget::new(other.rows[0].clone()), 0)
            .is_err();
        assert!(refused, "a row of another list is refused");
        row_check(
            "insert row of another list",
            format!("{}|{}", state(&s.list), log.take()),
        );
        let _ = s.list.insert(OwnedWidget::new(s.rows[3].clone()), 99);
        let got = format!("{} {}|{}", state(&s.list), s.rows[3].index(), log.take());
        row_check("insert 99", got);
        let _ = s.list.set_selection_mode(ListSelectionMode::Browse);
        row_check(
            "set_selection_mode browse",
            format!("{}|{}", state(&s.list), log.take()),
        );
        let _ = s.list.unselect_all();
        row_check(
            "unselect_all browse",
            format!("{}|{}", state(&s.list), log.take()),
        );
        let _ = s.list.set_selection_mode(ListSelectionMode::None);
        log.take();
        let _ = s.list.select_row(Some(&s.rows[1]));
        let got = format!("{}|{}", state(&s.list), log.take());
        // The GTK row lists ra twice (the misused insert); compare the selection fields only.
        let want = table.want("boundary|select_row mode none");
        sweep.check(
            "select_row mode none",
            "boundary",
            got.split(" | ")
                .take(2)
                .collect::<Vec<_>>()
                .join(" | ")
                .as_str(),
            want.split(" | ")
                .take(2)
                .collect::<Vec<_>>()
                .join(" | ")
                .as_str(),
        );
        let mut row_check = |name: &str, got: String| {
            let gtk = table.want(&format!("boundary|{name}"));
            let want = destroyed_or(&MISUSE_ROWS, name, gtk);
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let _ = s.list.drag_unhighlight_row();
        row_check(
            "drag_unhighlight_row none",
            format!("{}|{}", state(&s.list), log.take()),
        );
        let _ = s.list.set_placeholder(None);
        row_check(
            "set_placeholder null",
            format!("{}|{}", state(&s.list), log.take()),
        );
        let lone = row("lone", &log);
        let header = wname(lone.header().map(|h| h.widget_state()).as_ref());
        let got = format!(
            "{} {} {header}|{}",
            lone.index(),
            b01(lone.is_selected()),
            log.take()
        );
        row_check("unparented row", got);
        let _ = lone.changed();
        row_check(
            "unparented row changed",
            format!("{}|{}", lone.index(), log.take()),
        );
        let e = ListBox::new();
        let _e_owned = OwnedWidget::new(e.clone());
        watch(&e.widget(), &LIST_PROPS, &log);
        let _ = e.select_all();
        let _ = e.unselect_all();
        let got = format!(
            "{} {} {}|{}",
            state(&e),
            wname(e.row_at_index(0).map(|r| r.widget()).as_ref()),
            wname(e.selected_row().map(|r| r.widget()).as_ref()),
            log.take()
        );
        row_check("empty", got);
        let fresh = ListBox::new();
        let _owned = OwnedWidget::new(fresh.clone());
        sweep.check(
            "list new",
            "ctor",
            state(&fresh).as_str(),
            table.want("ctor|list new"),
        );
        let r = ListBoxRow::new();
        let got = format!(
            "{} {} {} {}",
            b01(r.activatable()),
            b01(r.selectable()),
            r.index(),
            b01(r.widget().can_focus())
        );
        sweep.check("row new", "ctor", got.as_str(), table.want("ctor|row new"));
        sweep.finish();
    });
}
