//! Module: hex_toolkit.tests.verify_gtk.k08.controls
//! Purpose: Sweep GtkSwitch, GtkProgressBar, GtkLevelBar and GtkSpinner properties, members,
//! guarded inputs and signals in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/controls.out (V/probes/gtk-k08/controls.c). Each row runs
//! on a fresh widget placed in the phase; the log interleaves the widget's notify names
//! ("n:active") with the switch's state-set and activate and the level bar's offset-changed.
//! The probe turns gtk-enable-animations off around switch activation; HexTk's twin is the
//! switch's own animation policy.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::level_bar::{LevelBar, LevelBarMode, LevelBarPropertyValue};
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarEllipsize, ProgressBarValue};
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/controls.out");
/// Destroyed rows under terminal destroy: a destroyed control refuses every write, emits
/// nothing and keeps its last (default) state (GTK's disposed controls take the writes).
const DESTROYED_ROWS: [(&str, &str); 23] = [
    ("switch|set_active", "0 0|[]"),
    ("switch|set_state", "0 0|[]"),
    ("switch|state-set handled", "0 0|[]"),
    ("switch|activate", "0 0 0|[]"),
    ("progress|set_fraction", "0.000 0.100 null 0 0 0|[]"),
    ("progress|set_pulse_step", "0.000 0.100 null 0 0 0|[]"),
    ("progress|set_text", "0.000 0.100 null 0 0 0|[]"),
    ("progress|set_show_text", "0.000 0.100 null 0 0 0|[]"),
    ("progress|set_ellipsize", "0.000 0.100 null 0 0 0|[]"),
    ("progress|set_inverted", "0.000 0.100 null 0 0 0|[]"),
    ("progress|pulse then fraction", "0.000 0.100 null 0 0 0|[]"),
    (
        "level|set_value",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    (
        "level|set_min_value",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    (
        "level|set_max_value",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    (
        "level|set_mode",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    (
        "level|set_inverted",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    ("level|add_offset_value", "0 -1.000|[]"),
    (
        "level|replace offset",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    (
        "level|remove_offset_value",
        "0.000 0.000 1.000 0 0 0.250 0.750 1.000|[]",
    ),
    ("spinner|start", "0|[]"),
    ("spinner|stop", "0|[]"),
    ("progress|pulse", "<gtk>"),
    ("progress|set_text null", "<gtk>"),
];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

#[derive(Clone)]
enum Control {
    Switch(Switch),
    Progress(ProgressBar),
    Level(LevelBar),
    Spinner(Spinner),
}

impl Control {
    fn make(class: &str) -> Self {
        match class {
            "switch" => Self::Switch(Switch::new()),
            "progress" => Self::Progress(ProgressBar::new()),
            "level" => Self::Level(LevelBar::new()),
            _ => Self::Spinner(Spinner::new()),
        }
    }

    fn widget(&self) -> WidgetState {
        match self {
            Self::Switch(w) => w.widget(),
            Self::Progress(w) => w.widget(),
            Self::Level(w) => w.widget(),
            Self::Spinner(w) => w.widget(),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Switch(w) => OwnedWidget::new(w.clone()),
            Self::Progress(w) => OwnedWidget::new(w.clone()),
            Self::Level(w) => OwnedWidget::new(w.clone()),
            Self::Spinner(w) => OwnedWidget::new(w.clone()),
        }
    }

    /// Records notify names and class signals; the switch's state-set returns the handled flag.
    fn watch(&self, log: &Log, handled: &Rc<Cell<bool>>) {
        let sink = log.clone();
        self.widget()
            .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
        match self {
            Self::Switch(switch) => {
                let (sink, handled) = (log.clone(), handled.clone());
                switch.on_state_set(move |request| {
                    sink.push(&format!("state-set {}", b01(request.state)));
                    handled.get()
                });
                let sink = log.clone();
                switch.on_activated(move |_| sink.push("activate"));
            }
            Self::Level(bar) => {
                let sink = log.clone();
                bar.connect_offset_changed(move |change| {
                    let name = change.name.as_deref().unwrap_or("(null)");
                    sink.push(&format!("offset-changed {name}"));
                });
            }
            _ => {}
        }
    }
}

fn switch_state(s: &Switch) -> String {
    format!("{} {}", b01(s.is_active()), b01(s.state()))
}

fn ellipsize(value: ProgressBarEllipsize) -> i32 {
    match value {
        ProgressBarEllipsize::None => 0,
        ProgressBarEllipsize::Start => 1,
        ProgressBarEllipsize::Middle => 2,
        ProgressBarEllipsize::End => 3,
    }
}

fn progress_state(p: &ProgressBar) -> String {
    format!(
        "{:.3} {:.3} {} {} {} {}",
        p.fraction(),
        p.pulse_step(),
        p.text().unwrap_or_else(|| "null".to_owned()),
        b01(p.show_text()),
        ellipsize(p.ellipsize()),
        b01(p.inverted())
    )
}

fn level_state(l: &LevelBar) -> String {
    let offset = |name| l.get_offset_value(Some(name)).unwrap_or(-1.0);
    let mode = i32::from(l.mode() == LevelBarMode::Discrete);
    format!(
        "{:.3} {:.3} {:.3} {mode} {} {:.3} {:.3} {:.3}",
        l.value(),
        l.min_value(),
        l.max_value(),
        b01(l.inverted()),
        offset("low"),
        offset("high"),
        offset("full")
    )
}

type Member = fn(&Control, &Log, &Rc<Cell<bool>>) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("switch", "set_active", |c, _, _| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            let _ = s.set_active(true);
            let _ = s.set_active(true);
            switch_state(s)
        }),
        ("switch", "set_state", |c, _, _| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            let _ = s.set_state(true);
            let _ = s.set_state(true);
            switch_state(s)
        }),
        ("switch", "state-set handled", |c, _, handled| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            handled.set(true);
            let _ = s.set_active(true);
            handled.set(false);
            switch_state(s)
        }),
        ("switch", "activate", |c, _, _| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            s.set_animations_enabled(false);
            let activated = s.activate().is_ok();
            format!("{} {}", b01(activated), switch_state(s))
        }),
        ("switch", "getters", |c, _, _| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            switch_state(s)
        }),
        ("progress", "set_fraction", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_fraction(0.25);
            let _ = p.set_fraction(0.25);
            progress_state(p)
        }),
        ("progress", "set_pulse_step", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_pulse_step(0.5);
            let _ = p.set_pulse_step(0.5);
            progress_state(p)
        }),
        ("progress", "set_text", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_text(Some("Hi"));
            let _ = p.set_text(Some("Hi"));
            progress_state(p)
        }),
        ("progress", "set_text null", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_text(None);
            progress_state(p)
        }),
        ("progress", "set_show_text", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_show_text(true);
            let _ = p.set_show_text(true);
            progress_state(p)
        }),
        ("progress", "set_ellipsize", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_ellipsize(ProgressBarEllipsize::End);
            let _ = p.set_ellipsize(ProgressBarEllipsize::End);
            progress_state(p)
        }),
        ("progress", "set_inverted", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_inverted(true);
            let _ = p.set_inverted(true);
            progress_state(p)
        }),
        ("progress", "pulse", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.pulse(1);
            let _ = p.pulse(2);
            progress_state(p)
        }),
        ("progress", "pulse then fraction", |c, log, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.pulse(1);
            log.take();
            let _ = p.set_fraction(0.0);
            progress_state(p)
        }),
        ("progress", "getters", |c, _, _| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            progress_state(p)
        }),
        ("level", "set_value", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_value(0.5);
            let _ = l.set_value(0.5);
            level_state(l)
        }),
        ("level", "set_min_value", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_min_value(0.5);
            let _ = l.set_min_value(0.5);
            level_state(l)
        }),
        ("level", "set_max_value", |c, log, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_value(0.8);
            log.take();
            let _ = l.set_max_value(0.5);
            let _ = l.set_max_value(0.5);
            level_state(l)
        }),
        ("level", "set_mode", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_mode(LevelBarMode::Discrete);
            let _ = l.set_mode(LevelBarMode::Discrete);
            level_state(l)
        }),
        ("level", "set_inverted", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_inverted(true);
            let _ = l.set_inverted(true);
            level_state(l)
        }),
        ("level", "add_offset_value", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.add_offset_value(Some("x"), 0.3);
            let _ = l.add_offset_value(Some("x"), 0.3);
            let found = l.get_offset_value(Some("x"));
            format!("{} {:.3}", b01(found.is_some()), found.unwrap_or(-1.0))
        }),
        ("level", "replace offset", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.add_offset_value(Some("low"), 0.1);
            level_state(l)
        }),
        ("level", "remove_offset_value", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.remove_offset_value(Some("low"));
            level_state(l)
        }),
        ("level", "getters", |c, _, _| {
            let Control::Level(l) = c else { unreachable!() };
            level_state(l)
        }),
        ("spinner", "start", |c, _, _| {
            let Control::Spinner(s) = c else {
                unreachable!()
            };
            let _ = s.start();
            let _ = s.start();
            b01(s.is_running()).to_owned()
        }),
        ("spinner", "stop", |c, log, _| {
            let Control::Spinner(s) = c else {
                unreachable!()
            };
            let _ = s.start();
            log.take();
            let _ = s.stop();
            let _ = s.stop();
            b01(s.is_running()).to_owned()
        }),
        ("spinner", "getters", |c, _, _| {
            let Control::Spinner(s) = c else {
                unreachable!()
            };
            b01(s.is_running()).to_owned()
        }),
    ]
}

fn sweep_class(class: &'static str, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (_, name, run) in members().into_iter().filter(|(c, _, _)| *c == class) {
                let control = Control::make(class);
                let _placed = scene.place(&control.owned(), phase);
                let (log, handled) = (Log::default(), Rc::new(Cell::new(false)));
                control.watch(&log, &handled);
                let result = run(&control, &log, &handled);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("{class}.{}|{name}", phase.label()));
                let key = format!("{class}|{name}");
                let want = match DESTROYED_ROWS.iter().find(|(member, _)| *member == key) {
                    Some((_, row)) if phase == Phase::Destroyed && *row != "<gtk>" => row,
                    _ => gtk,
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn switch_members_act_like_gtk_in_every_phase() {
    sweep_class("switch", "switch members");
}

#[test]
fn progress_bar_members_act_like_gtk_in_every_phase() {
    sweep_class("progress", "progress bar members");
}

#[test]
fn level_bar_members_act_like_gtk_in_every_phase() {
    sweep_class("level", "level bar members");
}

#[test]
fn spinner_members_act_like_gtk_in_every_phase() {
    sweep_class("spinner", "spinner members");
}

fn show(control: &Control, name: &str) -> String {
    match control {
        Control::Switch(s) => s.property(name).unwrap_or_default().to_string(),
        Control::Spinner(s) => s.active_property().to_string(),
        Control::Progress(p) => match name {
            "fraction" => format!("{:.3}", p.fraction()),
            "pulse-step" => format!("{:.3}", p.pulse_step()),
            "text" => p.text().unwrap_or_else(|| "null".to_owned()),
            "show-text" => p.show_text().to_string(),
            "ellipsize" => {
                ["none", "start", "middle", "end"][ellipsize(p.ellipsize()) as usize].to_owned()
            }
            "inverted" => p.inverted().to_string(),
            _ => match p.orientation() {
                BoxOrientation::Horizontal => "horizontal".to_owned(),
                BoxOrientation::Vertical => "vertical".to_owned(),
            },
        },
        Control::Level(l) => match l.property(name) {
            Some(LevelBarPropertyValue::Number(value)) => format!("{value:.3}"),
            Some(LevelBarPropertyValue::Mode(LevelBarMode::Continuous)) => "continuous".to_owned(),
            Some(LevelBarPropertyValue::Mode(LevelBarMode::Discrete)) => "discrete".to_owned(),
            Some(LevelBarPropertyValue::Boolean(value)) => value.to_string(),
            None => "<none>".to_owned(),
        },
    }
}

fn write(control: &Control, name: &str) {
    match control {
        Control::Switch(s) => {
            let _ = s.set_property(name, true);
        }
        Control::Spinner(s) => {
            let _ = s.set_active_property(true);
        }
        Control::Progress(p) => {
            let value = match name {
                "fraction" => ProgressBarValue::Fraction(0.25),
                "pulse-step" => ProgressBarValue::PulseStep(0.5),
                "text" => ProgressBarValue::Text(Some("Hi".to_owned())),
                "show-text" => ProgressBarValue::ShowText(true),
                "ellipsize" => ProgressBarValue::Ellipsize(ProgressBarEllipsize::End),
                "inverted" => ProgressBarValue::Inverted(true),
                _ => ProgressBarValue::Orientation(BoxOrientation::Vertical),
            };
            let _ = p.set_property(value);
        }
        Control::Level(l) => {
            let value = match name {
                "value" => LevelBarPropertyValue::Number(0.5),
                "min-value" => LevelBarPropertyValue::Number(0.2),
                "max-value" => LevelBarPropertyValue::Number(0.5),
                "mode" => LevelBarPropertyValue::Mode(LevelBarMode::Discrete),
                _ => LevelBarPropertyValue::Boolean(true),
            };
            let _ = l.set_property(name, value);
        }
    }
}

const PROPERTIES: [(&str, &str); 15] = [
    ("switch", "active"),
    ("switch", "state"),
    ("progress", "fraction"),
    ("progress", "pulse-step"),
    ("progress", "text"),
    ("progress", "show-text"),
    ("progress", "ellipsize"),
    ("progress", "inverted"),
    ("progress", "orientation"),
    ("level", "value"),
    ("level", "min-value"),
    ("level", "max-value"),
    ("level", "mode"),
    ("level", "inverted"),
    ("spinner", "active"),
];

#[test]
fn control_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("control properties");
        for phase in Phase::ALL {
            for (class, name) in PROPERTIES {
                let control = Control::make(class);
                let _placed = scene.place(&control.owned(), phase);
                let (log, handled) = (Log::default(), Rc::new(Cell::new(false)));
                control.watch(&log, &handled);
                let default = show(&control, name);
                write(&control, name);
                let after = show(&control, name);
                let first = log.take();
                write(&control, name);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("{class}.{}|prop:{name}", phase.label());
                let mut want = table.want(&key).to_owned();
                if phase == Phase::Destroyed {
                    want = refused(&want);
                }
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

type Boundary = fn(&Control) -> String;

fn boundaries() -> Vec<(&'static str, Boundary)> {
    vec![
        ("progress set_fraction high", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_fraction(2.0);
            progress_state(p)
        }),
        ("progress set_fraction low", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_fraction(-1.0);
            progress_state(p)
        }),
        ("progress fraction prop high", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_property(ProgressBarValue::Fraction(2.0));
            progress_state(p)
        }),
        ("progress set_pulse_step high", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_pulse_step(2.0);
            progress_state(p)
        }),
        ("progress pulse-step prop high", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_property(ProgressBarValue::PulseStep(2.0));
            progress_state(p)
        }),
        ("progress set_text empty", |c| {
            let Control::Progress(p) = c else {
                unreachable!()
            };
            let _ = p.set_text(Some(""));
            progress_state(p)
        }),
        ("level set_min_value negative", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_min_value(-1.0);
            level_state(l)
        }),
        ("level set_max_value negative", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_max_value(-1.0);
            level_state(l)
        }),
        ("level set_value outside", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_value(2.0);
            level_state(l)
        }),
        ("level add_offset_value outside", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.add_offset_value(Some("x"), 1.5);
            level_state(l)
        }),
        ("level set_max_value clamps offsets", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.set_max_value(0.2);
            level_state(l)
        }),
        ("level remove missing offset", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.remove_offset_value(Some("nope"));
            level_state(l)
        }),
        ("level get missing offset", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let found = l.get_offset_value(Some("nope"));
            format!("{} {:.3}", b01(found.is_some()), found.unwrap_or(-7.0))
        }),
        ("level null offset name", |c| {
            let Control::Level(l) = c else { unreachable!() };
            let _ = l.add_offset_value(None, 0.4);
            let found = l.get_offset_value(None);
            format!("{} {:.3}", b01(found.is_some()), found.unwrap_or(-7.0))
        }),
        ("switch active prop false", |c| {
            let Control::Switch(s) = c else {
                unreachable!()
            };
            let _ = s.set_property("active", false);
            switch_state(s)
        }),
    ]
}

#[test]
fn control_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("control boundaries");
        for (name, run) in boundaries() {
            let class = name.split(' ').next().unwrap_or_default();
            let control = Control::make(class);
            let (log, handled) = (Log::default(), Rc::new(Cell::new(false)));
            control.watch(&log, &handled);
            let got = format!("{}|{}", run(&control), log.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        let scenarios: [(&str, fn(&Control, &Log) -> String); 2] = [
            ("level set_min_value above value", |c, log| {
                let Control::Level(l) = c else { unreachable!() };
                let _ = l.set_value(0.3);
                log.take();
                let _ = l.set_min_value(0.6);
                level_state(l)
            }),
            ("switch state then active", |c, log| {
                let Control::Switch(s) = c else {
                    unreachable!()
                };
                let _ = s.set_state(true);
                log.take();
                let _ = s.set_active(false);
                switch_state(s)
            }),
        ];
        for (name, run) in scenarios {
            let class = name.split(' ').next().unwrap_or_default();
            let control = Control::make(class);
            let (log, handled) = (Log::default(), Rc::new(Cell::new(false)));
            control.watch(&log, &handled);
            let got = format!("{}|{}", run(&control, &log), log.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        let bar = LevelBar::new_for_interval(2.0, 8.0).unwrap();
        let got = format!("{}|[]", level_state(&bar));
        let key = "boundary|level new_for_interval";
        sweep.check(key, "boundary", got.as_str(), table.want(key));
        sweep.finish();
    });
}

#[test]
fn switch_and_level_bar_signals_dispatch_and_die_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("control signals");
        for name in ["switch state-set", "switch activate"] {
            let switch = Switch::new();
            switch.set_animations_enabled(false);
            let _placed = scene.place(&OwnedWidget::new(switch.clone()), Phase::Mapped);
            let (connect, off, trigger) =
                (switch.downgrade(), switch.downgrade(), switch.downgrade());
            let state_set = name == "switch state-set";
            let case = SignalCase {
                widget: switch.widget(),
                connect: Box::new(move |hook| {
                    let switch = connect.upgrade()?;
                    if switch.widget().is_destroyed() {
                        return None;
                    }
                    Some(if state_set {
                        switch.on_state_set(move |_| {
                            hook();
                            false
                        })
                    } else {
                        switch.on_activated(move |_| hook())
                    })
                }),
                disconnect: Rc::new(move |id| off.upgrade().is_some_and(|s| s.disconnect(id))),
                trigger: Box::new(move || {
                    if let Some(switch) = trigger.upgrade() {
                        let _ = if state_set {
                            switch.set_active(!switch.is_active())
                        } else {
                            switch.activate()
                        };
                    }
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        let bar = LevelBar::new();
        let _placed = scene.place(&OwnedWidget::new(bar.clone()), Phase::Mapped);
        let (connect, off, trigger) = (bar.downgrade(), bar.downgrade(), bar.downgrade());
        let step = Rc::new(Cell::new(0));
        let case = SignalCase {
            widget: bar.widget(),
            connect: Box::new(move |hook| {
                let bar = connect.upgrade()?;
                if bar.widget().is_destroyed() {
                    return None;
                }
                Some(bar.connect_offset_changed(move |_| hook()))
            }),
            disconnect: Rc::new(move |id| {
                off.upgrade()
                    .is_some_and(|bar| bar.disconnect_offset_changed(id))
            }),
            trigger: Box::new(move || {
                step.set(step.get() + 1);
                if let Some(bar) = trigger.upgrade() {
                    let _ = bar.add_offset_value(Some("x"), f64::from(step.get() % 9) / 10.0);
                }
            }),
        };
        check_signal(&mut sweep, &table, "level offset-changed", &case);
        sweep.finish();
    });
}
