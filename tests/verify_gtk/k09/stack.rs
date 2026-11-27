//! Module: hex_toolkit.tests.verify_gtk.k09.stack
//! Purpose: Sweep GtkStack, GtkStackSwitcher and GtkStackSidebar members, child properties,
//! properties, guarded inputs and constructors in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/stack.out (V/probes/gtk-k09/stack.c). Each row builds a
//! fresh stack holding a (named "a", titled "A"), b (named "b") and c (unnamed), places it in
//! the phase and logs notify and child-notify names. GTK's disposed stack, switcher and
//! sidebar keep taking writes; terminal destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::stack::{
    Stack, StackChildId, StackChildProperty, StackChildPropertyValue, StackProperty,
    StackPropertyValue, StackTransitionType,
};
use hex_toolkit::stack_sidebar::StackSidebar;
use hex_toolkit::stack_switcher::StackSwitcher;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/stack.out");
const STACK_PROPS: [&str; 9] = [
    "homogeneous",
    "hhomogeneous",
    "vhomogeneous",
    "visible-child",
    "visible-child-name",
    "transition-duration",
    "transition-type",
    "transition-running",
    "interpolate-size",
];
const NAV_PROPS: [&str; 2] = ["stack", "icon-size"];
const DESTROYED: &str = "1 1 0 0 200 0 | null null | -|[]";
/// GTK's disposed stack keeps taking policy writes and pages; terminal destroy refuses them.
const DESTROYED_ROWS: [(&str, &str); 13] = [
    ("switcher|set_stack null", "null|[]"),
    ("sidebar|set_stack null", "null|[]"),
    ("set_homogeneous", DESTROYED),
    ("set_hhomogeneous", DESTROYED),
    ("set_vhomogeneous", DESTROYED),
    ("set_interpolate_size", DESTROYED),
    ("set_transition_type", DESTROYED),
    ("set_transition_duration", DESTROYED),
    ("add_named", "1 1 0 0 200 0 | null null | - null|[]"),
    ("add_titled", "1 1 0 0 200 0 | null null | - null|[]"),
    ("add", DESTROYED),
    ("switcher|set_stack", "null|[]"),
    ("sidebar|set_stack", "null|[]"),
];

struct Subject {
    stack: Stack,
    ids: Vec<StackChildId>,
    d: OwnedWidget,
    owned: OwnedWidget,
}

impl Subject {
    fn make(log: &Log) -> Self {
        let stack = Stack::new();
        let a = stack
            .add_titled(kid("a", log), "a".to_owned(), "A".to_owned())
            .unwrap();
        let b = stack.add_named(kid("b", log), "b".to_owned()).unwrap();
        let c = stack.add(kid("c", log)).unwrap();
        let owned = OwnedWidget::new(stack.clone());
        Self {
            stack,
            ids: vec![a, b, c],
            d: kid("d", log),
            owned,
        }
    }
}

fn transition_code(value: StackTransitionType) -> i32 {
    value as i32
}

fn state(stack: &Stack) -> String {
    let visible = stack.visible_child().map(|c| c.widget);
    format!(
        "{} {} {} {} {} {} | {} {} | {}",
        b01(stack.horizontal_homogeneous()),
        b01(stack.vertical_homogeneous()),
        b01(stack.interpolate_size()),
        transition_code(stack.transition_type()),
        stack.transition_duration(),
        b01(stack.transition_running()),
        wname(visible.as_ref()),
        stack
            .visible_child_name()
            .unwrap_or_else(|| "null".to_owned()),
        public_kids(&stack.widget())
    )
}

fn by_name(stack: &Stack, name: &str) -> String {
    wname(stack.child_by_name(name).map(|c| c.widget).as_ref())
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_visible_child", |s, _| {
            let _ = s.stack.set_visible_child(s.ids[1]);
            let _ = s.stack.set_visible_child(s.ids[1]);
            state(&s.stack)
        }),
        ("set_visible_child_name", |s, _| {
            let _ = s.stack.set_visible_child_name("b");
            let _ = s.stack.set_visible_child_name("b");
            state(&s.stack)
        }),
        ("set_visible_child_full", |s, _| {
            let _ = s
                .stack
                .set_visible_child_full("b", StackTransitionType::Crossfade);
            state(&s.stack)
        }),
        ("set_visible_child hidden", |s, log| {
            if let Some(b) = s.stack.snapshot().children.get(1) {
                let _ = b.widget.hide();
            }
            log.take();
            let _ = s.stack.set_visible_child(s.ids[1]);
            state(&s.stack)
        }),
        ("set_homogeneous", |s, _| {
            let _ = s.stack.set_homogeneous(false);
            let _ = s.stack.set_homogeneous(false);
            state(&s.stack)
        }),
        ("set_hhomogeneous", |s, _| {
            let axis = hex_toolkit::widget_layout::WidgetLayoutAxis::Horizontal;
            let _ = s.stack.set_axis_homogeneous(axis, false);
            let _ = s.stack.set_axis_homogeneous(axis, false);
            state(&s.stack)
        }),
        ("set_vhomogeneous", |s, _| {
            let axis = hex_toolkit::widget_layout::WidgetLayoutAxis::Vertical;
            let _ = s.stack.set_axis_homogeneous(axis, false);
            let _ = s.stack.set_axis_homogeneous(axis, false);
            state(&s.stack)
        }),
        ("set_interpolate_size", |s, _| {
            let _ = s.stack.set_interpolate_size(true);
            let _ = s.stack.set_interpolate_size(true);
            state(&s.stack)
        }),
        ("set_transition_type", |s, _| {
            let _ = s.stack.set_transition_type(StackTransitionType::Crossfade);
            let _ = s.stack.set_transition_type(StackTransitionType::Crossfade);
            state(&s.stack)
        }),
        ("set_transition_duration", |s, _| {
            let _ = s.stack.set_transition_duration(500);
            let _ = s.stack.set_transition_duration(500);
            state(&s.stack)
        }),
        ("add_named", |s, _| {
            let _ = s.stack.add_named(s.d.clone(), "d".to_owned());
            format!("{} {}", state(&s.stack), by_name(&s.stack, "d"))
        }),
        ("add_titled", |s, _| {
            let _ = s
                .stack
                .add_titled(s.d.clone(), "d".to_owned(), "D".to_owned());
            format!("{} {}", state(&s.stack), by_name(&s.stack, "d"))
        }),
        ("add", |s, _| {
            let _ = s.stack.add(s.d.clone());
            state(&s.stack)
        }),
        ("remove", |s, _| {
            let _ = s.stack.remove(s.ids[1]);
            state(&s.stack)
        }),
        ("remove visible", |s, _| {
            let _ = s.stack.remove(s.ids[0]);
            state(&s.stack)
        }),
        ("get_child_by_name", |s, _| {
            format!(
                "{} {} {}",
                by_name(&s.stack, "a"),
                by_name(&s.stack, "b"),
                by_name(&s.stack, "zz")
            )
        }),
        ("getters", |s, _| {
            format!("{} {}", b01(s.stack.homogeneous()), state(&s.stack))
        }),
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
                watch(&s.stack.widget(), &STACK_PROPS, &log);
                log.take();
                let result = run(&s, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("stack.{}|{name}", phase.label()));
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
fn stack_selection_members_switch_and_notify_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_visible_child",
            "set_visible_child_name",
            "set_visible_child_full",
            "set_visible_child hidden",
            "get_child_by_name",
            "getters",
        ],
        "stack selection",
    );
}

#[test]
fn stack_policy_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_homogeneous",
            "set_hhomogeneous",
            "set_vhomogeneous",
            "set_interpolate_size",
            "set_transition_type",
            "set_transition_duration",
        ],
        "stack policy",
    );
}

#[test]
fn stack_page_admission_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &["add_named", "add_titled", "add", "remove", "remove visible"],
        "stack pages",
    );
}

enum Nav {
    Switcher(StackSwitcher),
    Sidebar(StackSidebar),
}

impl Nav {
    fn make(class: &str) -> Self {
        match class {
            "switcher" => Self::Switcher(StackSwitcher::new().unwrap()),
            _ => Self::Sidebar(StackSidebar::new().unwrap()),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Switcher(w) => OwnedWidget::new(w.clone()),
            Self::Sidebar(w) => OwnedWidget::new(w.clone()),
        }
    }

    fn widget(&self) -> hex_toolkit::widget::WidgetState {
        match self {
            Self::Switcher(w) => w.widget(),
            Self::Sidebar(w) => w.widget(),
        }
    }

    fn set(&self, stack: Option<&Stack>) {
        match self {
            Self::Switcher(w) => {
                let _ = w.set_stack(stack);
            }
            Self::Sidebar(w) => {
                let _ = w.set_stack(stack);
            }
        }
    }

    fn get(&self) -> Option<Stack> {
        match self {
            Self::Switcher(w) => w.get_stack(),
            Self::Sidebar(w) => w.get_stack(),
        }
    }
}

#[test]
fn stack_switcher_and_sidebar_bind_stacks_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("stack switcher and sidebar");
        for phase in Phase::ALL {
            for class in ["switcher", "sidebar"] {
                for member in ["set_stack", "set_stack null", "getters"] {
                    let log = Log::default();
                    let nav = Nav::make(class);
                    let owned = nav.owned();
                    let _placed = scene.place(&owned, phase);
                    let s = Subject::make(&log);
                    watch(&nav.widget(), &NAV_PROPS, &log);
                    log.take();
                    match member {
                        "set_stack" => {
                            nav.set(Some(&s.stack));
                            nav.set(Some(&s.stack));
                        }
                        "set_stack null" => {
                            nav.set(Some(&s.stack));
                            log.take();
                            nav.set(None);
                        }
                        _ => {}
                    }
                    let bound = match nav.get() {
                        Some(stack)
                            if stack
                                .widget()
                                .owned_body()
                                .is_some_and(|o| o.shares_object_with(&s.owned)) =>
                        {
                            "stack"
                        }
                        Some(_) => "other",
                        None => "null",
                    };
                    let got = format!("{bound}|{}", log.take());
                    let gtk = table.want(&format!("{class}.{}|{member}", phase.label()));
                    let key = format!("{class}|{member}");
                    let want = if phase == Phase::Destroyed {
                        destroyed_or(&DESTROYED_ROWS, &key, gtk)
                    } else {
                        gtk
                    };
                    sweep.check(&key, phase.label(), got.as_str(), want);
                }
            }
        }
        sweep.finish();
    });
}

fn show_prop(stack: &Stack, name: &str) -> String {
    match name {
        "homogeneous" => stack.homogeneous().to_string(),
        "hhomogeneous" => stack.horizontal_homogeneous().to_string(),
        "vhomogeneous" => stack.vertical_homogeneous().to_string(),
        "transition-duration" => stack.transition_duration().to_string(),
        "transition-type" => match stack.transition_type() {
            StackTransitionType::None => "none",
            StackTransitionType::SlideLeft => "slide-left",
            _ => "?",
        }
        .to_owned(),
        "interpolate-size" => stack.interpolate_size().to_string(),
        _ => stack
            .visible_child_name()
            .unwrap_or_else(|| "null".to_owned()),
    }
}

fn write_prop(stack: &Stack, name: &str) {
    use StackPropertyValue as V;
    let (property, value) = match name {
        "homogeneous" => (StackProperty::Homogeneous, V::Boolean(false)),
        "hhomogeneous" => (StackProperty::HorizontalHomogeneous, V::Boolean(false)),
        "vhomogeneous" => (StackProperty::VerticalHomogeneous, V::Boolean(false)),
        "transition-duration" => (StackProperty::TransitionDuration, V::Milliseconds(300)),
        "transition-type" => (
            StackProperty::TransitionType,
            V::Transition(StackTransitionType::SlideLeft),
        ),
        "interpolate-size" => (StackProperty::InterpolateSize, V::Boolean(true)),
        _ => (
            StackProperty::VisibleChildName,
            V::Text(Some("b".to_owned())),
        ),
    };
    let _ = stack.set_property(property, value);
}

#[test]
fn stack_properties_and_child_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("stack properties");
        let props = [
            "homogeneous",
            "hhomogeneous",
            "vhomogeneous",
            "transition-duration",
            "transition-type",
            "interpolate-size",
            "visible-child-name",
        ];
        for phase in Phase::ALL {
            for name in props {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                watch(&s.stack.widget(), &STACK_PROPS, &log);
                log.take();
                let default = show_prop(&s.stack, name);
                write_prop(&s.stack, name);
                let first = log.take();
                write_prop(&s.stack, name);
                let after = show_prop(&s.stack, name);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let gtk = table.want(&format!("stack.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            let log = Log::default();
            let nav = StackSwitcher::new().unwrap();
            let owned = OwnedWidget::new(nav.clone());
            let _placed = scene.place(&owned, phase);
            watch(&nav.widget(), &NAV_PROPS, &log);
            let default = nav.icon_size();
            let _ = nav.set_icon_size(4);
            let first = log.take();
            let _ = nav.set_icon_size(4);
            let got = format!("{default}|{}|{first}|{}", nav.icon_size(), log.take());
            let gtk = table.want(&format!("switcher.{}|prop:icon-size", phase.label()));
            let refused = refused(gtk);
            let want = if phase == Phase::Destroyed {
                refused.as_str()
            } else {
                gtk
            };
            sweep.check("icon-size", phase.label(), got.as_str(), want);
            let children = [
                (
                    StackChildProperty::Name,
                    StackChildPropertyValue::Text(Some("x".to_owned())),
                ),
                (
                    StackChildProperty::Title,
                    StackChildPropertyValue::Text(Some("x".to_owned())),
                ),
                (
                    StackChildProperty::IconName,
                    StackChildPropertyValue::Text(Some("x".to_owned())),
                ),
                (
                    StackChildProperty::NeedsAttention,
                    StackChildPropertyValue::Boolean(true),
                ),
                (
                    StackChildProperty::Position,
                    StackChildPropertyValue::Position(0),
                ),
            ];
            for (property, value) in children {
                let name = property.name();
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                log.take();
                let key = format!("stack.{}|child:{name}", phase.label());
                let show = |v: StackChildPropertyValue| match v {
                    StackChildPropertyValue::Text(t) => t.unwrap_or_else(|| "null".to_owned()),
                    StackChildPropertyValue::Position(p) => p.to_string(),
                    StackChildPropertyValue::Boolean(b) => i32::from(b).to_string(),
                };
                let Ok(default) = s.stack.child_property(s.ids[1], property) else {
                    sweep.check(name, phase.label(), "unparented", table.want(&key));
                    continue;
                };
                let _ = s
                    .stack
                    .set_child_property(s.ids[1], property, value.clone());
                let first = log.take();
                let _ = s.stack.set_child_property(s.ids[1], property, value);
                let after = s.stack.child_property(s.ids[1], property).unwrap();
                let got = format!(
                    "{}|{}|{first}|{}|{}",
                    show(default),
                    show(after),
                    log.take(),
                    public_kids(&s.stack.widget())
                );
                sweep.check(name, phase.label(), got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

#[test]
fn stack_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("stack limits");
        let log = Log::default();
        let s = Subject::make(&log);
        watch(&s.stack.widget(), &STACK_PROPS, &log);
        log.take();
        let mut row = |name: &str, got: String| {
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let other = Stack::new();
        let stranger = other.add(kid("s", &log)).unwrap();
        log.take();
        let _ = s.stack.set_visible_child(stranger);
        row(
            "set_visible_child stranger",
            format!("{}|{}", state(&s.stack), log.take()),
        );
        let _ = s.stack.set_visible_child_name("zz");
        row(
            "set_visible_child_name missing",
            format!("{}|{}", state(&s.stack), log.take()),
        );
        let _ = s
            .stack
            .set_visible_child_full("zz", StackTransitionType::None);
        row(
            "set_visible_child_full missing",
            format!("{}|{}", state(&s.stack), log.take()),
        );
        let _ = s.stack.add_named(s.d.clone(), "a".to_owned());
        let got = format!(
            "{} {}|{}",
            state(&s.stack),
            by_name(&s.stack, "a"),
            log.take()
        );
        row("add_named duplicate", got);
        let _ = s.stack.set_transition_duration(u32::MAX);
        row(
            "set_transition_duration max",
            format!("{}|{}", state(&s.stack), log.take()),
        );
        let e = Stack::new();
        let _e_owned = OwnedWidget::new(e.clone());
        watch(&e.widget(), &STACK_PROPS, &log);
        row(
            "empty getters",
            format!("{} {}|{}", state(&e), by_name(&e, "a"), log.take()),
        );
        let fresh = Stack::new();
        let _owned = OwnedWidget::new(fresh.clone());
        let got = format!("{} {}", b01(fresh.homogeneous()), state(&fresh));
        sweep.check(
            "stack new",
            "ctor",
            got.as_str(),
            table.want("ctor|stack new"),
        );
        let switcher = StackSwitcher::new().unwrap();
        let got = format!(
            "{} {}",
            if switcher.get_stack().is_some() {
                "stack"
            } else {
                "null"
            },
            switcher.icon_size()
        );
        // The probe's last field is the switcher box's homogeneous flag, not public here.
        let want = table.want("ctor|switcher new").rsplit_once(' ').unwrap().0;
        sweep.check("switcher new", "ctor", got.as_str(), want);
        let sidebar = StackSidebar::new().unwrap();
        let got = if sidebar.get_stack().is_some() {
            "stack"
        } else {
            "null"
        };
        sweep.check("sidebar new", "ctor", got, table.want("ctor|sidebar new"));
        sweep.finish();
    });
}
