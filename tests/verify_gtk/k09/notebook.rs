//! Module: hex_toolkit.tests.verify_gtk.k09.notebook
//! Purpose: Sweep GtkNotebook members, page signals, properties, keybinding signals, class
//! handlers, guarded inputs and destruction against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/notebook.out (V/probes/gtk-k09/notebook.c). Each row
//! builds a fresh notebook holding the pages a, b and c with automatic tab labels, places it
//! in the phase and logs notify names, child-notify names and the page signals as
//! "switch:c:2", "added:d:3", "removed:b:1" and "reordered:c:0". GTK's disposed notebook keeps
//! taking pages and property writes (and crashes on set_scrollable and on a switch-page
//! destroy); terminal destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::Label;
use hex_toolkit::notebook::{
    Notebook, NotebookAction, NotebookClass, NotebookError, NotebookPageEvent,
    NotebookPageEventKind, NotebookPageId, NotebookProperty, NotebookPropertyValue,
    NotebookSwitchRequest, NotebookTabPosition,
};
use hex_toolkit::widget::WidgetFocusDirection;
use hex_toolkit::widget_box::WidgetBoxPack;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/notebook.out");
const PROPS: [&str; 7] = [
    "page",
    "show-tabs",
    "show-border",
    "scrollable",
    "tab-pos",
    "group-name",
    "enable-popup",
];
/// GTK's disposed notebook keeps taking pages, property writes and an action widget; terminal
/// destroy refuses them and the destroyed notebook stays empty and silent.
const DESTROYED_ROWS: [(&str, &str); 21] = [
    ("set_current_page", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_current_page -1", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_current_page 9", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("append_page", "-1 0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("prepend_page", "-1 0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("insert_page", "-1 0 -1 | 1 1 0 2 null 0 | - null|[]"),
    ("insert_page 99", "-1 0 -1 | 1 1 0 2 null 0 | - null|[]"),
    ("insert_page_menu", "-1 0 -1 | 1 1 0 2 null 0 | - null|[]"),
    (
        "append_page_menu",
        "-1 0 -1 | 1 1 0 2 null 0 | - null null|[]",
    ),
    (
        "prepend_page_menu",
        "-1 0 -1 | 1 1 0 2 null 0 | - null null|[]",
    ),
    ("set_show_tabs", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_show_border", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_scrollable", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_tab_pos", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_group_name", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("popup_enable", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("popup_disable", "0 -1 | 1 1 0 2 null 0 | -|[]"),
    ("set_action_widget", "null null orphan|[]"),
    ("prop:page", "-1|-1|[]|[]"),
    ("prop:show-tabs", "true|true|[]|[]"),
    ("prop:show-border", "true|true|[]|[]"),
];
/// GTK crashed on these destroyed rows (scrollable write, switch-page destroy-in-handler);
/// terminal destroy alone defines them.
const CRASHED_ROWS: [(&str, &str); 6] = [
    ("prop:scrollable", "false|false|[]|[]"),
    ("prop:tab-pos", "top|top|[]|[]"),
    ("prop:group-name", "null|null|[]|[]"),
    ("prop:enable-popup", "false|false|[]|[]"),
    ("signal|switch-page destroy", "1,0|"),
    ("signal|switch-page after", "0,0|"),
];
/// GTK appends a page whose content already is a page (after warning "Can't set a parent on
/// widget which has a parent"); HexTk refuses the double admission.
const MISUSE_ROWS: [(&str, &str); 1] = [(
    "append_page own child",
    "-1 3 0 | 1 1 0 2 null 0 | a,b,c|[]",
)];

struct Subject {
    nb: Notebook,
    ids: Vec<NotebookPageId>,
    d: OwnedWidget,
    owned: OwnedWidget,
}

fn page_log(nb: &Notebook, log: &Log) {
    let sink = log.clone();
    nb.connect_switch_page(move |r: &NotebookSwitchRequest| {
        sink.push(&format!(
            "switch:{}:{}",
            r.page.widget_state().get_name(),
            r.index
        ));
    });
    let sink = log.clone();
    nb.connect_page_event(move |e: &NotebookPageEvent| {
        let kind = match e.kind {
            NotebookPageEventKind::Added => "added",
            NotebookPageEventKind::Removed => "removed",
            NotebookPageEventKind::Reordered => "reordered",
        };
        sink.push(&format!(
            "{kind}:{}:{}",
            e.page.widget_state().get_name(),
            e.index
        ));
    });
}

impl Subject {
    fn make(log: &Log) -> Self {
        Self::with(Notebook::new(), log)
    }

    fn with(nb: Notebook, log: &Log) -> Self {
        let ids = ["a", "b", "c"]
            .into_iter()
            .map(|name| nb.append_page(&kid(name, log), None).unwrap())
            .collect();
        let owned = OwnedWidget::new(nb.clone());
        Self {
            nb,
            ids,
            d: kid("d", log),
            owned,
        }
    }

    fn watch(&self, log: &Log) {
        watch(&self.nb.widget(), &PROPS, log);
        page_log(&self.nb, log);
        log.take();
    }
}

fn tab_pos(value: NotebookTabPosition) -> i32 {
    match value {
        NotebookTabPosition::Left => 0,
        NotebookTabPosition::Right => 1,
        NotebookTabPosition::Top => 2,
        NotebookTabPosition::Bottom => 3,
    }
}

fn state(nb: &Notebook) -> String {
    format!(
        "{} {} | {} {} {} {} {} {} | {}",
        nb.n_pages(),
        nb.current_page(),
        b01(nb.show_tabs()),
        b01(nb.show_border()),
        b01(nb.get_scrollable()),
        tab_pos(nb.tab_position()),
        nb.group_name().unwrap_or_else(|| "null".to_owned()),
        b01(nb.popup_enabled()),
        public_kids(&nb.widget())
    )
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn named_label(text: &str, name: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().set_name(Some(name)).unwrap();
    OwnedWidget::new(label)
}

fn index(r: Result<NotebookPageId, NotebookError>, nb: &Notebook) -> i32 {
    r.ok()
        .and_then(|id| nb.page_num(id).ok())
        .map_or(-1, |i| i as i32)
}

fn d_id(s: &Subject) -> Option<NotebookPageId> {
    let snapshot = s.nb.snapshot();
    snapshot
        .pages
        .iter()
        .find(|p| p.content.object.shares_object_with(&s.d))
        .map(|p| p.id)
}

fn d_tab_text(s: &Subject) -> String {
    text(d_id(s).and_then(|id| s.nb.tab_label_text(id).ok().flatten()))
}

fn d_menu_text(s: &Subject) -> String {
    text(d_id(s).and_then(|id| s.nb.menu_label_text(id).ok().flatten()))
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_current_page", |s, _| {
            let _ = s.nb.set_current_page(2);
            let _ = s.nb.set_current_page(2);
            state(&s.nb)
        }),
        ("set_current_page -1", |s, _| {
            let _ = s.nb.set_current_page(-1);
            state(&s.nb)
        }),
        ("set_current_page 9", |s, _| {
            let _ = s.nb.set_current_page(9);
            state(&s.nb)
        }),
        ("next_page", |s, _| {
            let _ = s.nb.next_page();
            state(&s.nb)
        }),
        ("prev_page", |s, _| {
            let _ = s.nb.prev_page();
            state(&s.nb)
        }),
        ("next_page at end", |s, log| {
            let _ = s.nb.set_current_page(2);
            log.take();
            let _ = s.nb.next_page();
            state(&s.nb)
        }),
        ("append_page", |s, _| {
            let r = s.nb.append_page(&s.d, None);
            format!("{} {}", index(r, &s.nb), state(&s.nb))
        }),
        ("prepend_page", |s, _| {
            let r = s.nb.prepend_page(&s.d, None);
            format!("{} {}", index(r, &s.nb), state(&s.nb))
        }),
        ("insert_page", |s, _| {
            let r =
                s.nb.insert_page(&s.d, &OwnedWidget::new(Label::new("T")), 1);
            format!("{} {} {}", index(r, &s.nb), state(&s.nb), d_tab_text(s))
        }),
        ("insert_page 99", |s, _| {
            let r = s.nb.insert_page(&s.d, None, 99);
            format!("{} {} {}", index(r, &s.nb), state(&s.nb), d_tab_text(s))
        }),
        ("insert_page_menu", |s, _| {
            let menu = OwnedWidget::new(Label::new("M"));
            let r = s.nb.insert_page_menu(&s.d, None, Some(&menu), 1);
            format!("{} {} {}", index(r, &s.nb), state(&s.nb), d_menu_text(s))
        }),
        ("append_page_menu", |s, _| {
            let (tab, menu) = (
                OwnedWidget::new(Label::new("T")),
                OwnedWidget::new(Label::new("M")),
            );
            let r = s.nb.append_page_menu(&s.d, &tab, Some(&menu));
            let (t, m) = (d_tab_text(s), d_menu_text(s));
            format!("{} {} {t} {m}", index(r, &s.nb), state(&s.nb))
        }),
        ("prepend_page_menu", |s, _| {
            let r = s.nb.prepend_page_menu(&s.d, None, None);
            let (t, m) = (d_tab_text(s), d_menu_text(s));
            format!("{} {} {t} {m}", index(r, &s.nb), state(&s.nb))
        }),
        ("remove_page", |s, _| {
            let _ = s.nb.remove_page(s.ids[1]);
            state(&s.nb)
        }),
        ("remove_page current", |s, _| {
            let _ = s.nb.remove_page(s.ids[0]);
            state(&s.nb)
        }),
        ("remove_page -1", |s, _| {
            if let Some(page) = s.nb.nth_page(-1) {
                let _ = s.nb.remove_page(page.id);
            }
            state(&s.nb)
        }),
        ("reorder_child", |s, _| {
            let _ = s.nb.reorder_page(s.ids[2], 0);
            state(&s.nb)
        }),
        ("reorder_child current", |s, _| {
            let _ = s.nb.reorder_page(s.ids[0], -1);
            state(&s.nb)
        }),
        ("set_show_tabs", |s, _| {
            let _ = s.nb.set_show_tabs(false);
            let _ = s.nb.set_show_tabs(false);
            state(&s.nb)
        }),
        ("set_show_border", |s, _| {
            let _ = s.nb.set_show_border(false);
            let _ = s.nb.set_show_border(false);
            state(&s.nb)
        }),
        ("set_scrollable", |s, _| {
            let _ = s.nb.set_scrollable(true);
            let _ = s.nb.set_scrollable(true);
            state(&s.nb)
        }),
        ("set_tab_pos", |s, _| {
            let _ = s.nb.set_tab_position(NotebookTabPosition::Left);
            let _ = s.nb.set_tab_position(NotebookTabPosition::Left);
            state(&s.nb)
        }),
        ("set_group_name", |s, _| {
            let _ = s.nb.set_group_name(Some("g"));
            let _ = s.nb.set_group_name(Some("g"));
            state(&s.nb)
        }),
        ("popup_enable", |s, _| {
            let _ = s.nb.popup_enable();
            let _ = s.nb.popup_enable();
            state(&s.nb)
        }),
        ("popup_disable", |s, log| {
            let _ = s.nb.popup_enable();
            log.take();
            let _ = s.nb.popup_disable();
            let _ = s.nb.popup_disable();
            state(&s.nb)
        }),
        ("set_tab_label_text", |s, _| {
            let _ = s.nb.set_tab_label_text(s.ids[1], "B");
            let _ = s.nb.set_tab_label_text(s.ids[1], "B");
            text(s.nb.tab_label_text(s.ids[1]).ok().flatten())
        }),
        ("set_tab_label", |s, _| {
            let _ = s.nb.set_tab_label(s.ids[1], &named_label("L", "l"));
            let label = s.nb.get_tab_label(s.ids[1]).ok().flatten();
            format!(
                "{} {}",
                wname(label.map(|l| l.widget_state()).as_ref()),
                text(s.nb.tab_label_text(s.ids[1]).ok().flatten())
            )
        }),
        ("set_tab_label null", |s, log| {
            let _ = s.nb.set_tab_label_text(s.ids[1], "B");
            log.take();
            let _ = s.nb.set_tab_label(s.ids[1], None);
            text(s.nb.tab_label_text(s.ids[1]).ok().flatten())
        }),
        ("get_tab_label_text", |s, _| {
            let t = |i: usize| text(s.nb.tab_label_text(s.ids[i]).ok().flatten());
            format!("{} {} {}", t(0), t(1), t(2))
        }),
        ("set_menu_label_text", |s, _| {
            let _ = s.nb.set_menu_label_text(s.ids[1], Some("M"));
            let _ = s.nb.set_menu_label_text(s.ids[1], Some("M"));
            text(s.nb.menu_label_text(s.ids[1]).ok().flatten())
        }),
        ("set_menu_label", |s, _| {
            let _ = s.nb.set_menu_label(s.ids[1], Some(&named_label("M", "m")));
            let label = s.nb.menu_label(s.ids[1]).ok().flatten();
            format!(
                "{} {}",
                wname(label.map(|l| l.widget_state()).as_ref()),
                text(s.nb.menu_label_text(s.ids[1]).ok().flatten())
            )
        }),
        ("get_menu_label", |s, _| {
            let label = s.nb.menu_label(s.ids[1]).ok().flatten();
            format!(
                "{} {}",
                wname(label.map(|l| l.widget_state()).as_ref()),
                text(s.nb.menu_label_text(s.ids[1]).ok().flatten())
            )
        }),
        ("set_tab_reorderable", |s, _| {
            let _ = s.nb.set_tab_reorderable(s.ids[1], true);
            let _ = s.nb.set_tab_reorderable(s.ids[1], true);
            let get = |i: usize| s.nb.tab_reorderable(s.ids[i]).unwrap_or(false);
            format!("{} {}", b01(get(1)), b01(get(0)))
        }),
        ("set_tab_detachable", |s, _| {
            let _ = s.nb.set_tab_detachable(s.ids[1], true);
            let _ = s.nb.set_tab_detachable(s.ids[1], true);
            let get = |i: usize| s.nb.tab_detachable(s.ids[i]).unwrap_or(false);
            format!("{} {}", b01(get(1)), b01(get(0)))
        }),
        ("page_num", |s, _| {
            let num = |id: Option<NotebookPageId>| {
                id.and_then(|id| s.nb.page_num(id).ok())
                    .map_or(-1, |i| i as i32)
            };
            format!(
                "{} {} {}",
                num(Some(s.ids[2])),
                num(Some(s.ids[0])),
                num(d_id(s))
            )
        }),
        ("get_nth_page", |s, _| {
            let nth = |i: i32| wname(s.nb.nth_page(i).map(|p| p.content.widget).as_ref());
            format!("{} {} {}", nth(1), nth(-1), nth(9))
        }),
        ("set_action_widget", |s, _| {
            let _ = s.nb.set_action_widget(Some(&s.d), WidgetBoxPack::Start);
            let action = |pack| {
                wname(
                    s.nb.get_action_widget(pack)
                        .map(|w| w.widget_state())
                        .as_ref(),
                )
            };
            let parent = s.d.widget_state().container_parent();
            let parented = parent
                .and_then(|p| p.owned_body())
                .is_some_and(|p| p.shares_object_with(&s.owned));
            format!(
                "{} {} {}",
                action(WidgetBoxPack::Start),
                action(WidgetBoxPack::End),
                if parented { "parented" } else { "orphan" }
            )
        }),
        ("detach_tab", |s, _| {
            let _ = s.nb.detach_tab(s.ids[1]);
            state(&s.nb)
        }),
        ("get_tab_hborder", |s, _| {
            format!("{} {}", s.nb.get_tab_hborder(), s.nb.get_tab_vborder())
        }),
        ("getters", |s, _| state(&s.nb)),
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
                let gtk = table.want(&format!("nb.{}|{name}", phase.label()));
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
fn notebook_navigation_members_switch_and_notify_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_current_page",
            "set_current_page -1",
            "set_current_page 9",
            "next_page",
            "prev_page",
            "next_page at end",
            "page_num",
            "get_nth_page",
            "getters",
        ],
        "notebook navigation",
    );
}

#[test]
fn notebook_page_insertion_members_add_pages_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "append_page",
            "prepend_page",
            "insert_page",
            "insert_page 99",
            "insert_page_menu",
            "append_page_menu",
            "prepend_page_menu",
        ],
        "notebook insertion",
    );
}

#[test]
fn notebook_page_removal_reorder_and_detach_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "remove_page",
            "remove_page current",
            "remove_page -1",
            "reorder_child",
            "reorder_child current",
            "detach_tab",
        ],
        "notebook removal and reorder",
    );
}

#[test]
fn notebook_policy_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_show_tabs",
            "set_show_border",
            "set_scrollable",
            "set_tab_pos",
            "set_group_name",
            "popup_enable",
            "popup_disable",
            "set_action_widget",
            "get_tab_hborder",
        ],
        "notebook policy",
    );
}

#[test]
fn notebook_tab_and_menu_label_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_tab_label_text",
            "set_tab_label",
            "set_tab_label null",
            "get_tab_label_text",
            "set_menu_label_text",
            "set_menu_label",
            "get_menu_label",
            "set_tab_reorderable",
            "set_tab_detachable",
        ],
        "notebook tab labels",
    );
}

fn show_prop(nb: &Notebook, name: &str) -> String {
    match name {
        "page" => nb.current_page().to_string(),
        "show-tabs" => nb.show_tabs().to_string(),
        "show-border" => nb.show_border().to_string(),
        "scrollable" => nb.get_scrollable().to_string(),
        "tab-pos" => {
            ["left", "right", "top", "bottom"][tab_pos(nb.tab_position()) as usize].to_owned()
        }
        "group-name" => nb.group_name().unwrap_or_else(|| "null".to_owned()),
        _ => nb.popup_enabled().to_string(),
    }
}

fn write_prop(nb: &Notebook, name: &str) {
    use NotebookProperty as P;
    use NotebookPropertyValue as V;
    let (property, value) = match name {
        "page" => (P::Page, V::Page(1)),
        "show-tabs" => (P::ShowTabs, V::Boolean(false)),
        "show-border" => (P::ShowBorder, V::Boolean(false)),
        "scrollable" => (P::Scrollable, V::Boolean(true)),
        "tab-pos" => (P::TabPosition, V::TabPosition(NotebookTabPosition::Bottom)),
        "group-name" => (P::GroupName, V::Text(Some("g".to_owned()))),
        _ => (P::EnablePopup, V::Boolean(true)),
    };
    let _ = nb.set_property_value(property, value);
}

#[test]
fn notebook_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("notebook properties");
        for phase in Phase::ALL {
            for name in PROPS {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                s.watch(&log);
                let default = show_prop(&s.nb, name);
                write_prop(&s.nb, name);
                let first = log.take();
                write_prop(&s.nb, name);
                let after = show_prop(&s.nb, name);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("prop:{name}");
                let want = if phase == Phase::Destroyed {
                    let crashed = destroyed_or(&CRASHED_ROWS, &key, "?");
                    destroyed_or(&DESTROYED_ROWS, &key, crashed).to_owned()
                } else {
                    table
                        .want(&format!("nb.{}|{key}", phase.label()))
                        .to_owned()
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

fn page_case(nb: &Notebook, kind: Option<NotebookPageEventKind>) -> SignalCase {
    let (p, q) = (nb.clone(), nb.clone());
    let trigger_nb = nb.clone();
    let log = Log::default();
    let trigger: Box<dyn Fn()> = match kind {
        None => Box::new(move || {
            let next = if trigger_nb.current_page() == 0 { 1 } else { 0 };
            let _ = trigger_nb.set_current_page(next);
        }),
        Some(NotebookPageEventKind::Added) => Box::new(move || {
            let _ = trigger_nb.append_page(&kid("x", &log), None);
        }),
        Some(NotebookPageEventKind::Removed) => Box::new(move || {
            let _ = trigger_nb.append_page(&kid("x", &log), None);
            if let Some(page) = trigger_nb.nth_page(-1) {
                let _ = trigger_nb.remove_page(page.id);
            }
        }),
        Some(NotebookPageEventKind::Reordered) => Box::new(move || {
            if let Some(page) = trigger_nb.nth_page(0) {
                let _ = trigger_nb.reorder_page(page.id, 1);
            }
        }),
    };
    let disconnect: Rc<dyn Fn(_) -> bool> = match kind {
        None => Rc::new(move |id| q.disconnect_switch_page(id)),
        Some(_) => Rc::new(move |id| q.disconnect_page_event(id)),
    };
    SignalCase {
        widget: nb.widget(),
        connect: Box::new(move |hook: Hook| match kind {
            None => Some(p.connect_switch_page(move |_| hook())),
            Some(kind) => Some(p.connect_page_event(move |e| {
                if e.kind == kind {
                    hook();
                }
            })),
        }),
        disconnect,
        trigger,
    }
}

fn action_case(nb: &Notebook, action: NotebookAction) -> SignalCase {
    let (p, q, r) = (nb.clone(), nb.clone(), nb.clone());
    let same = move |other: &NotebookAction| {
        std::mem::discriminant(other) == std::mem::discriminant(&action)
    };
    SignalCase {
        widget: nb.widget(),
        connect: Box::new(move |hook: Hook| {
            Some(p.connect_action(move |a| {
                if same(a) {
                    hook();
                }
                false
            }))
        }),
        disconnect: Rc::new(move |id| q.disconnect_action(id)),
        trigger: Box::new(move || {
            let _ = r.activate_action(action);
        }),
    }
}

#[test]
fn notebook_signals_dispatch_and_die_with_the_notebook_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("notebook signals");
        let pages = [
            ("switch-page", None),
            ("page-added", Some(NotebookPageEventKind::Added)),
            ("page-removed", Some(NotebookPageEventKind::Removed)),
            ("page-reordered", Some(NotebookPageEventKind::Reordered)),
        ];
        for (name, kind) in pages {
            let log = Log::default();
            let s = Subject::make(&log);
            let _placed = scene.place(&s.owned, Phase::Mapped);
            let case = page_case(&s.nb, kind);
            if name == "switch-page" {
                assert_eq!(table.want("signal|switch-page"), "crash");
                for (step, got) in crate::gtk_k08_support::signal_steps(&case) {
                    let key = format!("signal|{name} {step}");
                    let probed = table.values(&key).first().copied().unwrap_or("?");
                    let want = destroyed_or(&CRASHED_ROWS, &key, probed);
                    sweep.check(name, step, format!("{got}|").as_str(), want);
                }
                continue;
            }
            check_signal(&mut sweep, &table, name, &case);
        }
        let actions = [
            ("change-current-page", NotebookAction::ChangeCurrentPage(1)),
            ("focus-tab", NotebookAction::FocusTab { last: false }),
            (
                "select-page",
                NotebookAction::SelectPage { move_focus: false },
            ),
            (
                "reorder-tab",
                NotebookAction::ReorderTab {
                    forward: true,
                    to_end: false,
                },
            ),
            (
                "move-focus-out",
                NotebookAction::MoveFocusOut(WidgetFocusDirection::TabForward),
            ),
        ];
        for (name, action) in actions {
            let log = Log::default();
            let s = Subject::make(&log);
            let _placed = scene.place(&s.owned, Phase::Mapped);
            check_signal(&mut sweep, &table, name, &action_case(&s.nb, action));
        }
        // Keybinding signal defaults on a mapped, unfocused notebook.
        let log = Log::default();
        let s = Subject::make(&log);
        let _placed = scene.place(&s.owned, Phase::Mapped);
        let mut emit = |name: &str, action: NotebookAction, extra: bool| {
            let r = s.nb.activate_action(action).unwrap_or(false);
            let mut got = format!("{}|{}", i32::from(r), s.nb.current_page());
            if extra {
                got = format!("{got} {}", public_kids(&s.nb.widget()));
            }
            sweep.check(
                name,
                "emit",
                got.as_str(),
                table.want(&format!("emit|{name}")),
            );
        };
        emit(
            "change-current-page 1",
            NotebookAction::ChangeCurrentPage(1),
            false,
        );
        emit(
            "change-current-page -2",
            NotebookAction::ChangeCurrentPage(-2),
            false,
        );
        emit(
            "focus-tab last",
            NotebookAction::FocusTab { last: true },
            false,
        );
        emit(
            "select-page",
            NotebookAction::SelectPage { move_focus: true },
            false,
        );
        let reorder = NotebookAction::ReorderTab {
            forward: true,
            to_end: false,
        };
        emit("reorder-tab", reorder, true);
        let _ = s.nb.set_show_tabs(false);
        emit(
            "change-current-page no tabs",
            NotebookAction::ChangeCurrentPage(1),
            false,
        );
        sweep.finish();
    });
}

/// A NotebookClass subclass whose handlers log and chain to the defaults.
struct LoggingNotebook(Log);

fn page_name(event: &NotebookPageEvent) -> String {
    format!("{}:{}", event.page.widget_state().get_name(), event.index)
}

impl NotebookClass for LoggingNotebook {
    fn insert_page(
        &self,
        notebook: &Notebook,
        content: &OwnedWidget,
        tab: &OwnedWidget,
        position: i32,
    ) -> Result<NotebookPageId, NotebookError> {
        let name = content.widget_state().get_name();
        self.0.push(&format!("class-insert:{name}:{position}"));
        notebook.insert_page_default(content, tab, position)
    }

    fn switch_page(
        &self,
        notebook: &Notebook,
        request: &NotebookSwitchRequest,
    ) -> Result<(), NotebookError> {
        let name = request.page.widget_state().get_name();
        self.0
            .push(&format!("class-switch:{name}:{}", request.index));
        notebook.switch_page_default(request.id)
    }

    fn page_added(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        self.0.push(&format!("class-added:{}", page_name(event)));
        Ok(())
    }

    fn page_removed(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        self.0.push(&format!("class-removed:{}", page_name(event)));
        Ok(())
    }

    fn page_reordered(&self, _: &Notebook, event: &NotebookPageEvent) -> Result<(), NotebookError> {
        self.0
            .push(&format!("class-reordered:{}", page_name(event)));
        Ok(())
    }

    fn change_current_page(&self, notebook: &Notebook, offset: i32) -> Result<bool, NotebookError> {
        self.0.push(&format!("class-change:{offset}"));
        notebook.change_current_page_default(offset)
    }

    fn focus_tab(&self, notebook: &Notebook, last: bool) -> Result<bool, NotebookError> {
        self.0.push("class-focus-tab");
        notebook.focus_tab_default(last)
    }

    fn select_page(&self, notebook: &Notebook, move_focus: bool) -> Result<bool, NotebookError> {
        self.0.push("class-select");
        notebook.select_page_default(move_focus)
    }

    fn move_focus_out(
        &self,
        notebook: &Notebook,
        direction: WidgetFocusDirection,
    ) -> Result<(), NotebookError> {
        self.0.push("class-move-focus-out");
        notebook.move_focus_out_default(direction)
    }

    fn reorder_tab(
        &self,
        notebook: &Notebook,
        forward: bool,
        to_end: bool,
    ) -> Result<bool, NotebookError> {
        self.0.push("class-reorder-tab");
        notebook.reorder_tab_default(forward, to_end)
    }
}

#[test]
fn notebook_class_handlers_run_after_the_page_signals_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("notebook vfuncs");
        let log = Log::default();
        let nb = Notebook::with_class(Rc::new(LoggingNotebook(log.clone())));
        page_log(&nb, &log);
        let owned = OwnedWidget::new(nb.clone());
        let (a, b) = (kid("a", &log), kid("b", &log));
        let row = |name: &str, sweep: &mut Sweep| {
            let want = table.want(&format!("vfunc|{name}"));
            sweep.check(name, "vfunc", log.take().as_str(), want);
        };
        log.take();
        let a_id = nb.append_page(&a, None).unwrap();
        row("append first", &mut sweep);
        nb.append_page(&b, None).unwrap();
        row("append second", &mut sweep);
        let _placed = scene.place(&owned, Phase::Mapped);
        log.take();
        let _ = nb.set_current_page(1);
        row("set_current_page", &mut sweep);
        let _ = nb.reorder_page(a_id, 1);
        row("reorder_child", &mut sweep);
        let first = nb.nth_page(0).unwrap().id;
        let _ = nb.remove_page(first);
        row("remove_page", &mut sweep);
        let _ = nb.activate_action(NotebookAction::ChangeCurrentPage(1));
        row("change-current-page", &mut sweep);
        let _ = nb.activate_action(NotebookAction::SelectPage { move_focus: false });
        row("select-page", &mut sweep);
        let _ = nb.activate_action(NotebookAction::FocusTab { last: false });
        row("focus-tab", &mut sweep);
        let reorder = NotebookAction::ReorderTab {
            forward: true,
            to_end: false,
        };
        let _ = nb.activate_action(reorder);
        row("reorder-tab", &mut sweep);
        let out = NotebookAction::MoveFocusOut(WidgetFocusDirection::TabForward);
        let _ = nb.activate_action(out);
        row("move-focus-out", &mut sweep);
        sweep.finish();
    });
}

#[test]
fn notebook_inputs_at_their_limits_destruction_and_constructor_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("notebook limits");
        let log = Log::default();
        let s = Subject::make(&log);
        s.watch(&log);
        let other = Notebook::new();
        let stranger = other.append_page(&kid("s", &log), None).unwrap();
        log.take();
        let row = |name: &str, got: String, sweep: &mut Sweep| {
            let gtk = table.want(&format!("boundary|{name}"));
            let want = destroyed_or(&MISUSE_ROWS, name, gtk);
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let num = s.nb.page_num(stranger).map_or(-1, |i| i as i32);
        row(
            "page_num stranger",
            format!("{num}|{}", log.take()),
            &mut sweep,
        );
        // GTK's index 7 names no page; HexTk's ids cannot name a missing one.
        row(
            "remove_page 7",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let _ = s.nb.reorder_page(stranger, 0);
        row(
            "reorder_child stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let label = s.nb.get_tab_label(stranger).ok().flatten();
        let got = format!(
            "{}|{}",
            wname(label.map(|l| l.widget_state()).as_ref()),
            log.take()
        );
        row("get_tab_label stranger", got, &mut sweep);
        let got = format!(
            "{}|{}",
            text(s.nb.tab_label_text(stranger).ok().flatten()),
            log.take()
        );
        row("get_tab_label_text stranger", got, &mut sweep);
        let _ = s.nb.set_tab_label_text(stranger, "X");
        row(
            "set_tab_label_text stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let got = format!(
            "{}|{}",
            text(s.nb.menu_label_text(stranger).ok().flatten()),
            log.take()
        );
        row("get_menu_label_text stranger", got, &mut sweep);
        let _ = s.nb.set_menu_label_text(stranger, Some("X"));
        row(
            "set_menu_label_text stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let got = b01(s.nb.tab_reorderable(stranger).unwrap_or(false));
        row(
            "get_tab_reorderable stranger",
            format!("{got}|{}", log.take()),
            &mut sweep,
        );
        let _ = s.nb.set_tab_reorderable(stranger, true);
        row(
            "set_tab_reorderable stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let got = b01(s.nb.tab_detachable(stranger).unwrap_or(false));
        row(
            "get_tab_detachable stranger",
            format!("{got}|{}", log.take()),
            &mut sweep,
        );
        let _ = s.nb.set_tab_detachable(stranger, true);
        row(
            "set_tab_detachable stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let _ = s.nb.detach_tab(stranger);
        row(
            "detach_tab stranger",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let _ = s.nb.set_current_page(1);
        log.take();
        let _ = s.nb.prev_page();
        let _ = s.nb.prev_page();
        row(
            "prev_page at start",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let _ = s.nb.set_group_name(Some(""));
        row(
            "set_group_name empty",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let _ = s.nb.set_group_name(None);
        row(
            "set_group_name null",
            format!("{}|{}", state(&s.nb), log.take()),
            &mut sweep,
        );
        let e = Notebook::new();
        let _e_owned = OwnedWidget::new(e.clone());
        watch(&e.widget(), &PROPS, &log);
        page_log(&e, &log);
        log.take();
        let _ = e.next_page();
        let _ = e.prev_page();
        let _ = e.set_current_page(0);
        row(
            "empty navigation",
            format!("{}|{}", state(&e), log.take()),
            &mut sweep,
        );
        let nth = |i: i32| wname(e.nth_page(i).map(|p| p.content.widget).as_ref());
        row(
            "empty get_nth_page",
            format!("{} {}|{}", nth(0), nth(-1), log.take()),
            &mut sweep,
        );
        if let Some(page) = e.nth_page(-1) {
            let _ = e.remove_page(page.id);
        }
        row(
            "empty remove_page -1",
            format!("{}|{}", state(&e), log.take()),
            &mut sweep,
        );
        let _ = e.set_action_widget(None, WidgetBoxPack::End);
        let action = wname(
            e.get_action_widget(WidgetBoxPack::End)
                .map(|w| w.widget_state())
                .as_ref(),
        );
        row(
            "set_action_widget null",
            format!("{action}|{}", log.take()),
            &mut sweep,
        );
        let o = Subject::make(&log);
        o.watch(&log);
        let a = o.nb.nth_page(0).unwrap().content.object;
        let r = index(o.nb.append_page(&a, None), &o.nb);
        row(
            "append_page own child",
            format!("{r} {}|{}", state(&o.nb), log.take()),
            &mut sweep,
        );

        let d = Subject::make(&log);
        let _placed = scene.place(&d.owned, Phase::Mapped);
        let _ = d.nb.set_current_page(1);
        d.watch(&log);
        d.nb.widget().destroy();
        let got = format!("{}|{}", state(&d.nb), log.take());
        sweep.check(
            "destroy",
            "with pages",
            got.as_str(),
            table.want("destroy|with pages"),
        );

        let fresh = Notebook::new();
        let _owned = OwnedWidget::new(fresh.clone());
        let got = format!(
            "{} {} {}",
            state(&fresh),
            fresh.get_tab_hborder(),
            fresh.get_tab_vborder()
        );
        sweep.check("new", "ctor", got.as_str(), table.want("ctor|new"));
        sweep.finish();
    });
}
