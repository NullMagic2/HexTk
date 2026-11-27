//! Module: hex_toolkit.tests.verify_gtk.k09.flowbox
//! Purpose: Sweep GtkFlowBox and GtkFlowBoxChild members, selection signals, properties,
//! keybinding signals, guarded inputs and constructors against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/flowbox.out (V/probes/gtk-k09/flowbox.c). Each row builds
//! a fresh flow box holding the named children fa, fb and fc, places it in the phase and logs
//! notify names and the signals ("rows-changed", "activated:fb", "select-all"). GTK's disposed
//! flow box keeps taking children, selection and policy writes (and crashes on some); terminal
//! destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::flow_box::{FlowBox, FlowBoxAction, FlowBoxChild, FlowBoxMovementStep};
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/flowbox.out");
const PROPS: [&str; 7] = [
    "selection-mode",
    "activate-on-single-click",
    "homogeneous",
    "column-spacing",
    "row-spacing",
    "min-children-per-line",
    "max-children-per-line",
];
/// GTK's disposed flow box keeps taking children, selections and policy; terminal destroy
/// refuses them (its children were destroyed with it).
const DESTROYED_ROWS: [(&str, &str); 14] = [
    ("insert", "1 1 0 0 0 0 7 | - | - -1|[]"),
    ("insert plain", "1 1 0 0 0 0 7 | - | - bare -9|[]"),
    ("select_child", "1 1 0 0 0 0 7 | - | - 0|[]"),
    ("unselect_child", "1 1 0 0 0 0 7 | - | -|[]"),
    ("select_all", "1 1 0 0 0 0 7 | - | -|[]"),
    ("unselect_all", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_selection_mode", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_selection_mode none", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_activate_on_single_click", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_homogeneous", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_column_spacing", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_row_spacing", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_min_children_per_line", "1 1 0 0 0 0 7 | - | -|[]"),
    ("set_max_children_per_line", "1 1 0 0 0 0 7 | - | -|[]"),
];
/// GTK crashes on these destroyed rows; terminal destroy alone defines them.
const CRASHED_ROWS: [(&str, &str); 3] = [
    ("remove", "1 1 0 0 0 0 7 | - | - orphan|[]"),
    ("set_sort_func", "1 1 0 0 0 0 7 | - | - -1|[]"),
    ("child get_index", "-1 -1 -1 0|[]"),
];

fn child(name: &'static str) -> FlowBoxChild {
    let c = FlowBoxChild::new();
    c.widget().set_name(Some(name)).unwrap();
    c.widget().show().unwrap();
    c
}

struct Subject {
    flow: FlowBox,
    kids: [FlowBoxChild; 4],
    owned: OwnedWidget,
}

impl Subject {
    fn make() -> Self {
        let flow = FlowBox::new();
        let kids = [child("fa"), child("fb"), child("fc"), child("fd")];
        for c in &kids[..3] {
            flow.insert(OwnedWidget::new(c.clone()), -1).unwrap();
        }
        let owned = OwnedWidget::new(flow.clone());
        Self { flow, kids, owned }
    }

    fn watch(&self, log: &Log) {
        watch(&self.flow.widget(), &PROPS, log);
        let sink = log.clone();
        self.flow
            .connect_selected_children_changed(move |_| sink.push("rows-changed"));
        let sink = log.clone();
        self.flow.connect_child_activated(move |c| {
            sink.push(&format!("activated:{}", c.widget().get_name()));
        });
        let sink = log.clone();
        self.flow
            .connect_select_all(move |_| sink.push("select-all"));
        let sink = log.clone();
        self.flow
            .connect_unselect_all(move |_| sink.push("unselect-all"));
        log.take();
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

fn join(names: Vec<String>) -> String {
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn state(f: &FlowBox) -> String {
    let selected = join(
        f.selected_children()
            .iter()
            .map(|c| c.widget().get_name().to_string())
            .collect(),
    );
    format!(
        "{} {} {} {} {} {} {} | {selected} | {}",
        mode_code(f.selection_mode()),
        b01(f.activate_on_single_click()),
        b01(f.homogeneous()),
        f.column_spacing(),
        f.row_spacing(),
        f.min_children_per_line(),
        f.max_children_per_line(),
        public_kids(&f.widget())
    )
}

fn visible(f: &FlowBox) -> String {
    join(
        f.children()
            .iter()
            .filter(|c| c.widget().is_child_visible())
            .map(|c| c.widget().get_name().to_string())
            .collect(),
    )
}

fn drop_fb() -> Rc<hex_toolkit::flow_box::FlowBoxFilterCallback> {
    Rc::new(|c: &FlowBoxChild| c.widget().get_name().as_ref() != "fb")
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("insert", |s, _| {
            let _ = s.flow.insert(OwnedWidget::new(s.kids[3].clone()), 1);
            format!("{} {}", state(&s.flow), s.kids[3].index())
        }),
        ("insert plain", |s, log| {
            let d = kid("d", log);
            let r = s.flow.insert(d.clone(), -1);
            let wrapped = d
                .widget_state()
                .container_parent()
                .is_some_and(|p| p.get_name().as_ref() == "GtkFlowBoxChild");
            let index = r.ok().map_or(-9, |c| c.index());
            format!(
                "{} {} {index}",
                state(&s.flow),
                if wrapped { "wrapped" } else { "bare" }
            )
        }),
        ("remove", |s, _| {
            let _ = s.flow.remove(&s.kids[1]);
            let parent = s.kids[1].widget().container_parent();
            format!(
                "{} {}",
                state(&s.flow),
                if parent.is_some() {
                    "parented"
                } else {
                    "orphan"
                }
            )
        }),
        ("select_child", |s, _| {
            let _ = s.flow.select_child(&s.kids[1]);
            let _ = s.flow.select_child(&s.kids[1]);
            format!("{} {}", state(&s.flow), b01(s.kids[1].is_selected()))
        }),
        ("unselect_child", |s, log| {
            let _ = s.flow.select_child(&s.kids[1]);
            log.take();
            let _ = s.flow.unselect_child(&s.kids[1]);
            let _ = s.flow.unselect_child(&s.kids[1]);
            state(&s.flow)
        }),
        ("select_all", |s, log| {
            let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            log.take();
            let _ = s.flow.select_all();
            let _ = s.flow.select_all();
            state(&s.flow)
        }),
        ("select_all single", |s, _| {
            let _ = s.flow.select_all();
            state(&s.flow)
        }),
        ("unselect_all", |s, log| {
            let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.flow.select_all();
            log.take();
            let _ = s.flow.unselect_all();
            let _ = s.flow.unselect_all();
            state(&s.flow)
        }),
        ("set_selection_mode", |s, _| {
            let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            state(&s.flow)
        }),
        ("set_selection_mode none", |s, log| {
            let _ = s.flow.select_child(&s.kids[1]);
            log.take();
            let _ = s.flow.set_selection_mode(ListSelectionMode::None);
            state(&s.flow)
        }),
        ("set_activate_on_single_click", |s, _| {
            let _ = s.flow.set_activate_on_single_click(false);
            let _ = s.flow.set_activate_on_single_click(false);
            state(&s.flow)
        }),
        ("set_homogeneous", |s, _| {
            let _ = s.flow.set_homogeneous(true);
            let _ = s.flow.set_homogeneous(true);
            state(&s.flow)
        }),
        ("set_column_spacing", |s, _| {
            let _ = s.flow.set_column_spacing(3);
            let _ = s.flow.set_column_spacing(3);
            state(&s.flow)
        }),
        ("set_row_spacing", |s, _| {
            let _ = s.flow.set_row_spacing(4);
            let _ = s.flow.set_row_spacing(4);
            state(&s.flow)
        }),
        ("set_min_children_per_line", |s, _| {
            let _ = s.flow.set_min_children_per_line(2);
            let _ = s.flow.set_min_children_per_line(2);
            state(&s.flow)
        }),
        ("set_max_children_per_line", |s, _| {
            let _ = s.flow.set_max_children_per_line(5);
            let _ = s.flow.set_max_children_per_line(5);
            state(&s.flow)
        }),
        ("get_child_at_index", |s, _| {
            let at = |i: i32| wname(s.flow.child_at_index(i).map(|c| c.widget()).as_ref());
            format!("{} {} {}", at(1), at(-1), at(9))
        }),
        ("set_filter_func", |s, _| {
            let _ = s.flow.set_filter_func(Some(drop_fb()));
            format!("{} {}", state(&s.flow), visible(&s.flow))
        }),
        ("set_sort_func", |s, _| {
            let _ = s
                .flow
                .set_sort_func(Some(Rc::new(|a: &FlowBoxChild, b: &FlowBoxChild| {
                    b.widget().get_name().cmp(&a.widget().get_name())
                })));
            format!("{} {}", state(&s.flow), s.kids[0].index())
        }),
        ("selected_foreach", |s, log| {
            let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.flow.select_all();
            log.take();
            let mut count = 0;
            s.flow.selected_foreach(|_, _| count += 1);
            count.to_string()
        }),
        ("set_adjustments", |s, _| {
            let a = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
            let _ = s.flow.set_hadjustment(Some(a.clone()));
            let _ = s.flow.set_vadjustment(Some(a));
            "set".to_owned()
        }),
        ("child changed", |s, log| {
            let _ = s.flow.set_filter_func(Some(drop_fb()));
            log.take();
            let c = &s.kids[1];
            let _ = c.widget().set_name(Some("fx"));
            let _ = c.changed();
            let shown = visible(&s.flow);
            let _ = c.widget().set_name(Some("fb"));
            shown
        }),
        ("child get_index", |s, _| {
            format!(
                "{} {} {} {}",
                s.kids[0].index(),
                s.kids[2].index(),
                s.kids[3].index(),
                b01(s.kids[0].is_selected())
            )
        }),
        ("child activate", |s, _| {
            let _ = s.kids[1].activate();
            state(&s.flow)
        }),
        ("getters", |s, _| state(&s.flow)),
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
                let s = Subject::make();
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let got = format!("{}|{}", run(&s, &log), log.take());
                let gtk = table.want(&format!("fb.{}|{name}", phase.label()));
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
fn flow_box_children_and_selection_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "insert",
            "insert plain",
            "remove",
            "select_child",
            "unselect_child",
            "select_all",
            "select_all single",
            "unselect_all",
            "set_selection_mode",
            "set_selection_mode none",
            "selected_foreach",
            "get_child_at_index",
            "getters",
        ],
        "flow box children and selection",
    );
}

#[test]
fn flow_box_layout_policy_and_callback_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_activate_on_single_click",
            "set_homogeneous",
            "set_column_spacing",
            "set_row_spacing",
            "set_min_children_per_line",
            "set_max_children_per_line",
            "set_filter_func",
            "set_sort_func",
            "set_adjustments",
            "child changed",
            "child get_index",
            "child activate",
        ],
        "flow box policy",
    );
}

fn show(f: &FlowBox, name: &str) -> String {
    match name {
        "selection-mode" => ["none", "single", "browse", "multiple"]
            [mode_code(f.selection_mode()) as usize]
            .to_owned(),
        "activate-on-single-click" => f.activate_on_single_click().to_string(),
        "homogeneous" => f.homogeneous().to_string(),
        "column-spacing" => f.column_spacing().to_string(),
        "row-spacing" => f.row_spacing().to_string(),
        "min-children-per-line" => f.min_children_per_line().to_string(),
        _ => f.max_children_per_line().to_string(),
    }
}

fn write(f: &FlowBox, name: &str) {
    let _ = match name {
        "selection-mode" => f.set_selection_mode(ListSelectionMode::Multiple),
        "activate-on-single-click" => f.set_activate_on_single_click(false),
        "homogeneous" => f.set_homogeneous(true),
        "column-spacing" => f.set_column_spacing(6),
        "row-spacing" => f.set_row_spacing(7),
        "min-children-per-line" => f.set_min_children_per_line(3),
        _ => f.set_max_children_per_line(4),
    };
}

#[test]
fn flow_box_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("flow box properties");
        for phase in Phase::ALL {
            for name in PROPS {
                let log = Log::default();
                let s = Subject::make();
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let default = show(&s.flow, name);
                write(&s.flow, name);
                let first = log.take();
                write(&s.flow, name);
                let got = format!("{default}|{}|{first}|{}", show(&s.flow, name), log.take());
                let gtk = table.want(&format!("fb.{}|prop:{name}", phase.label()));
                let refused = crate::gtk_k08_support::refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn flow_case(s: &Subject, name: &str) -> SignalCase {
    let flow = s.flow.clone();
    let kids = s.kids.clone();
    let (p, q) = (flow.clone(), flow.clone());
    let kind = name.to_owned();
    let trigger: Box<dyn Fn()> = match name {
        "child-activated" => {
            let fb = kids[1].clone();
            Box::new(move || {
                let _ = fb.activate();
            })
        }
        "selected-children-changed" => {
            let f = flow.clone();
            Box::new(move || {
                let first = f
                    .selected_children()
                    .first()
                    .is_some_and(|c| c.same_child(&kids[0]));
                let _ = f.select_child(if first { &kids[1] } else { &kids[0] });
            })
        }
        "select-all" => {
            let f = flow.clone();
            Box::new(move || {
                let _ = f.emit_select_all();
            })
        }
        "unselect-all" => {
            let f = flow.clone();
            Box::new(move || {
                let _ = f.emit_unselect_all();
            })
        }
        other => {
            let action = match other {
                "activate-cursor-child" => FlowBoxAction::ActivateCursorChild,
                "toggle-cursor-child" => FlowBoxAction::ToggleCursorChild,
                _ => FlowBoxAction::MoveCursor,
            };
            let f = flow.clone();
            Box::new(move || {
                let _ = f.emit_cursor_action(
                    action,
                    FlowBoxMovementStep::DisplayLines,
                    1,
                    false,
                    false,
                );
            })
        }
    };
    SignalCase {
        widget: flow.widget(),
        connect: Box::new(move |hook: Hook| {
            Some(match kind.as_str() {
                "child-activated" => p.connect_child_activated(move |_| hook()),
                "selected-children-changed" => p.connect_selected_children_changed(move |_| hook()),
                "select-all" => p.connect_select_all(move |_| hook()),
                "unselect-all" => p.connect_unselect_all(move |_| hook()),
                "activate-cursor-child" => {
                    p.connect_cursor_action(FlowBoxAction::ActivateCursorChild, move |_| hook())
                }
                "toggle-cursor-child" => {
                    p.connect_cursor_action(FlowBoxAction::ToggleCursorChild, move |_| hook())
                }
                _ => p.connect_cursor_action(FlowBoxAction::MoveCursor, move |_| hook()),
            })
        }),
        disconnect: Rc::new(move |id| q.disconnect(id)),
        trigger,
    }
}

#[test]
fn flow_box_and_child_signals_dispatch_and_die_with_their_owner_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("flow box signals");
        for name in [
            "child-activated",
            "selected-children-changed",
            "select-all",
            "unselect-all",
            "activate-cursor-child",
            "toggle-cursor-child",
            "move-cursor",
        ] {
            let s = Subject::make();
            let _placed = scene.place(&s.owned, Phase::Mapped);
            if name.contains("select-all") {
                let _ = s.flow.set_selection_mode(ListSelectionMode::Multiple);
            }
            check_signal(&mut sweep, &table, name, &flow_case(&s, name));
        }
        let s = Subject::make();
        let _placed = scene.place(&s.owned, Phase::Mapped);
        let fb = s.kids[1].clone();
        let (p, q, r) = (fb.clone(), fb.clone(), fb.clone());
        let case = SignalCase {
            widget: fb.widget(),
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
fn flow_box_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("flow box limits");
        let log = Log::default();
        let s = Subject::make();
        s.watch(&log);
        let mut row = |name: &str, got: String| {
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let _ = s.flow.insert(OwnedWidget::new(s.kids[3].clone()), 99);
        row(
            "insert 99",
            format!("{} {}|{}", state(&s.flow), s.kids[3].index(), log.take()),
        );
        let _ = s.flow.set_max_children_per_line(0);
        row(
            "max children 0",
            format!("{}|{}", state(&s.flow), log.take()),
        );
        let _ = s.flow.set_min_children_per_line(9);
        row(
            "min above max",
            format!("{}|{}", state(&s.flow), log.take()),
        );
        let _ = s.flow.set_selection_mode(ListSelectionMode::Browse);
        row(
            "selection browse",
            format!("{}|{}", state(&s.flow), log.take()),
        );
        let _ = s.flow.unselect_all();
        row(
            "unselect_all browse",
            format!("{}|{}", state(&s.flow), log.take()),
        );
        let _ = s.flow.set_selection_mode(ListSelectionMode::None);
        log.take();
        let _ = s.flow.select_child(&s.kids[1]);
        row(
            "select mode none",
            format!("{}|{}", state(&s.flow), log.take()),
        );
        let lone = child("lone");
        row(
            "unparented child",
            format!(
                "{} {}|{}",
                lone.index(),
                b01(lone.is_selected()),
                log.take()
            ),
        );
        let _ = lone.changed();
        row(
            "unparented child changed",
            format!("{}|{}", lone.index(), log.take()),
        );
        let e = FlowBox::new();
        let _e_owned = OwnedWidget::new(e.clone());
        watch(&e.widget(), &PROPS, &log);
        let _ = e.select_all();
        let _ = e.unselect_all();
        let at = wname(e.child_at_index(0).map(|c| c.widget()).as_ref());
        row("empty", format!("{} {at}|{}", state(&e), log.take()));
        let fresh = FlowBox::new();
        let _f = OwnedWidget::new(fresh.clone());
        sweep.check(
            "box new",
            "ctor",
            state(&fresh).as_str(),
            table.want("ctor|box new"),
        );
        let c = FlowBoxChild::new();
        let got = format!(
            "{} {} {}",
            c.index(),
            b01(c.is_selected()),
            b01(c.widget().can_focus())
        );
        sweep.check(
            "child new",
            "ctor",
            got.as_str(),
            table.want("ctor|child new"),
        );
        sweep.finish();
    });
}
