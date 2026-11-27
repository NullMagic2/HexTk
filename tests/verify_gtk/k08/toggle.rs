//! Module: hex_toolkit.tests.verify_gtk.k08.toggle
//! Purpose: Sweep GtkToggleButton and GtkCheckButton properties and members in every phase,
//! GtkRadioButton group scenarios, the three classes' constructors and their signals against
//! GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/toggle.out (V/probes/gtk-k08/toggle.c). A log
//! interleaves the widget's notify names ("n:active") with its toggled and clicked emissions;
//! radio rows tag each entry with the member (a, b, c of one group built a, b from a, c from
//! b). CheckButton has no generic property write, so only its members are swept.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal, destroyed_or};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::widget::{Button, ToggleButton, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/toggle.out");
const ACTIVATION_WAIT: Duration = Duration::from_millis(400);
const LOGGED_PROPERTIES: [&str; 4] = ["active", "inconsistent", "draw-indicator", "label"];
/// Destroyed rows under terminal destroy: the destroyed toggle and check refuse every write and
/// new handler (GTK's disposed widget takes them and runs handlers connected after dispose).
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("set_active", "0|[]"),
    ("toggled", "0|[]"),
    ("clicked", "0|[]"),
    ("clicked twice", "0|[]"),
    ("set_inconsistent", "0|[]"),
    ("inconsistent click", "0 0|[]"),
    ("activate", "false 0|[]"),
    ("set_label", "Go|[]"),
    ("set_mode", "<keep>"),
];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

/// Records the widget's toggle notifications and its toggled and clicked emissions.
fn watch(
    widget: &WidgetState,
    toggled: &dyn Fn(Rc<dyn Fn()>),
    clicked: &Button,
    who: Option<&'static str>,
) -> Log {
    let log = Log::default();
    let tag = move |name: &str| match who {
        Some(who) => format!("{who}:{name}"),
        None => name.to_owned(),
    };
    let sink = log.clone();
    widget.connect_notify(None, move |event| {
        if LOGGED_PROPERTIES.contains(&event.name) {
            sink.push(&tag(&format!("n:{}", event.name)));
        }
    });
    let sink = log.clone();
    toggled(Rc::new(move || sink.push(&tag("toggled"))));
    let sink = log.clone();
    let _ = clicked.connect_clicked(move |_| sink.push(&tag("clicked")));
    log
}

/// The swept widget: a toggle or a check, with uniform member access.
#[derive(Clone)]
enum Subject {
    Toggle(ToggleButton),
    Check(CheckButton),
}

impl Subject {
    fn make(class: &str) -> Self {
        match class {
            "toggle" => Self::Toggle(ToggleButton::new_with_label("Go")),
            _ => Self::Check(CheckButton::new_with_label("Go")),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Toggle(toggle) => OwnedWidget::new(toggle.clone()),
            Self::Check(check) => OwnedWidget::new(check.clone()),
        }
    }

    fn widget(&self) -> WidgetState {
        match self {
            Self::Toggle(toggle) => toggle.widget().clone(),
            Self::Check(check) => check.widget(),
        }
    }

    fn button(&self) -> Button {
        match self {
            Self::Toggle(toggle) => toggle.button(),
            Self::Check(check) => check.button(),
        }
    }

    fn watch(&self, who: Option<&'static str>) -> Log {
        let subject = self.clone();
        watch(
            &self.widget(),
            &move |hook| {
                let _ = match &subject {
                    Subject::Toggle(toggle) => toggle.connect_toggled(move |_| hook()),
                    Subject::Check(check) => check.connect_toggled(move |_| hook()),
                };
            },
            &self.button(),
            who,
        )
    }

    fn active(&self) -> bool {
        match self {
            Self::Toggle(toggle) => toggle.is_active(),
            Self::Check(check) => check.is_active(),
        }
    }

    fn inconsistent(&self) -> bool {
        match self {
            Self::Toggle(toggle) => toggle.get_inconsistent(),
            Self::Check(check) => check.presentation().inconsistent,
        }
    }

    fn mode(&self) -> bool {
        match self {
            Self::Toggle(toggle) => toggle.get_mode(),
            Self::Check(check) => check.presentation().draw_indicator,
        }
    }

    fn set_active(&self, active: bool) {
        let _ = match self {
            Self::Toggle(toggle) => toggle.set_active(active),
            Self::Check(check) => check.set_active(active),
        };
    }

    fn set_inconsistent(&self, value: bool) {
        let _ = match self {
            Self::Toggle(toggle) => toggle.set_inconsistent(value),
            Self::Check(check) => check.set_inconsistent(value),
        };
    }

    fn set_mode(&self, value: bool) {
        let _ = match self {
            Self::Toggle(toggle) => toggle.set_mode(value),
            Self::Check(check) => check.set_draw_indicator(value),
        };
    }
}

type Member = fn(&Subject, &Scene, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_active", |s, _, _| {
            s.set_active(true);
            s.set_active(true);
            b01(s.active()).to_owned()
        }),
        ("set_active off", |s, _, _| {
            s.set_active(false);
            b01(s.active()).to_owned()
        }),
        ("toggled", |s, _, _| {
            if let Subject::Toggle(toggle) = s {
                let _ = toggle.toggled();
            }
            b01(s.active()).to_owned()
        }),
        ("clicked", |s, _, _| {
            let _ = s.button().clicked();
            b01(s.active()).to_owned()
        }),
        ("clicked twice", |s, _, _| {
            let _ = s.button().clicked();
            let _ = s.button().clicked();
            b01(s.active()).to_owned()
        }),
        ("set_inconsistent", |s, _, _| {
            s.set_inconsistent(true);
            s.set_inconsistent(true);
            b01(s.inconsistent()).to_owned()
        }),
        ("set_mode", |s, _, _| {
            let before = s.mode();
            s.set_mode(!before);
            s.set_mode(!before);
            format!("{} {}", b01(before), b01(s.mode()))
        }),
        ("getters", |s, _, _| {
            format!(
                "{} {} {}",
                b01(s.active()),
                b01(s.inconsistent()),
                b01(s.mode())
            )
        }),
        ("inconsistent click", |s, _, log| {
            s.set_inconsistent(true);
            log.take();
            let _ = s.button().clicked();
            format!("{} {}", b01(s.active()), b01(s.inconsistent()))
        }),
        ("activate", |s, scene, _| {
            let activated = s.widget().activate().unwrap_or(false);
            scene.settle_for(ACTIVATION_WAIT);
            format!("{activated} {}", b01(s.active()))
        }),
        ("set_label", |s, _, _| {
            let _ = s.button().set_label("Stop");
            s.button().label()
        }),
    ]
}

/// The destroyed set_mode row keeps the class default (toggle 0, check 1) unchanged.
fn destroyed_mode(class: &str) -> String {
    let mode = if class == "toggle" { "0" } else { "1" };
    format!("{mode} {mode}|[]")
}

fn sweep_members(class: &'static str, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members() {
                if class == "check" && name == "toggled" {
                    continue;
                }
                let subject = Subject::make(class);
                let _placed = scene.place(&subject.owned(), phase);
                let log = subject.watch(None);
                let result = run(&subject, &scene, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("{class}.{}|{name}", phase.label()));
                let mut want = gtk.to_owned();
                if phase == Phase::Destroyed {
                    want = match destroyed_or(&DESTROYED_ROWS, name, gtk) {
                        "<keep>" => destroyed_mode(class),
                        row => row.to_owned(),
                    };
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn toggle_button_members_act_like_gtk_in_every_phase() {
    sweep_members("toggle", "toggle button members");
}

#[test]
fn check_button_members_act_like_gtk_in_every_phase() {
    sweep_members("check", "check button members");
}

#[test]
fn toggle_button_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("toggle button properties");
        let writes = [
            ("active", true),
            ("inconsistent", true),
            ("draw-indicator", true),
            ("draw-indicator", false),
        ];
        for phase in Phase::ALL {
            for (name, value) in writes {
                let subject = Subject::make("toggle");
                let Subject::Toggle(toggle) = &subject else {
                    unreachable!()
                };
                let _placed = scene.place(&subject.owned(), phase);
                let log = subject.watch(None);
                let read = || toggle.toggle_property(name).unwrap_or_default().to_string();
                let default = read();
                let _ = toggle.set_toggle_property(name, value);
                let after = read();
                let first = log.take();
                let _ = toggle.set_toggle_property(name, value);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("toggle.{}|prop:{name}={}", phase.label(), b01(value));
                let mut want = table.want(&key).to_owned();
                if phase == Phase::Destroyed {
                    want = crate::gtk_k08_support::refused(&want);
                }
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

/// One radio group: a, b from a, c from b, each with its tagged log.
struct Group {
    members: [RadioButton; 3],
    log: Log,
}

impl Group {
    fn build() -> Self {
        let a = RadioButton::new_with_label(None, "A").unwrap();
        let b = RadioButton::new_with_label_from_widget(Some(&a), "B").unwrap();
        let c = RadioButton::new_with_label_from_widget(Some(&b), "C").unwrap();
        Self {
            members: [a, b, c],
            log: Log::default(),
        }
    }

    fn watch(&self) {
        for (radio, who) in self.members.iter().zip(["a", "b", "c"]) {
            let log = self.log.clone();
            let tag = move |name: &str| format!("{who}:{name}");
            let sink = log.clone();
            radio.widget().connect_notify(None, move |event| {
                if LOGGED_PROPERTIES.contains(&event.name) {
                    sink.push(&tag(&format!("n:{}", event.name)));
                }
            });
            let sink = log.clone();
            let _ = radio.connect_toggled(move |_| sink.push(&tag("toggled")));
            let sink = log.clone();
            let _ = radio.connect_clicked(move |_| sink.push(&tag("clicked")));
            let sink = log.clone();
            radio.connect_group_changed(move |_| sink.push(&tag("group-changed")));
        }
    }

    fn who(&self, radio: &RadioButton) -> &'static str {
        ["a", "b", "c"]
            .into_iter()
            .zip(&self.members)
            .find(|(_, member)| member.id() == radio.id())
            .map_or("x", |(who, _)| who)
    }

    fn group_of(&self, radio: &RadioButton) -> String {
        radio
            .members()
            .map(|members| {
                members
                    .iter()
                    .filter_map(|member| member.upgrade())
                    .map(|member| self.who(&member))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn row(&self) -> String {
        let [a, b, c] = &self.members;
        format!(
            "{} {} {} {}{}{}|{}",
            self.group_of(a),
            self.group_of(b),
            self.group_of(c),
            b01(a.is_active()),
            b01(b.is_active()),
            b01(c.is_active()),
            self.log.take()
        )
    }
}

#[test]
fn radio_groups_select_regroup_and_survive_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("radio groups");
        let mut check = |name: &str, group: &Group| {
            let want = table.want(&format!("radio|{name}"));
            sweep.check(name, "radio", group.row().as_str(), want);
        };
        let group = Group::build();
        check("built", &group);
        group.watch();
        let [a, b, c] = &group.members;
        let _ = b.set_active(true);
        check("set_active b", &group);
        let _ = b.set_active(false);
        check("set_active b off", &group);
        let _ = b.button().clicked();
        check("clicked active b", &group);
        let _ = c.button().clicked();
        check("clicked c", &group);

        let group = Group::build();
        group.watch();
        let [a2, b, _] = &group.members;
        let _ = b.set_group(None);
        check("set_group b null", &group);
        let _ = b.set_group(Some(&a2.get_group().unwrap()));
        check("set_group b back", &group);
        let _ = b.set_group(Some(&b.get_group().unwrap()));
        check("set_group b own", &group);

        let group = Group::build();
        group.watch();
        let [a3, b, c] = &group.members;
        let _ = c.join_group(None);
        check("join_group c null", &group);
        let _ = c.join_group(Some(a3));
        check("join_group c a", &group);
        let _ = c.join_group(Some(c));
        check("join_group c c", &group);
        let _ = b.set_group_property(None);
        check("prop group b null", &group);
        let _ = b.set_group_property(Some(a3));
        check("prop group b a", &group);

        let group = Group::build();
        group.watch();
        let [_, b, c] = &group.members;
        let _ = b.set_active(true);
        group.log.take();
        b.widget().destroy();
        check("destroy active b", &group);
        let _ = c.set_active(true);
        check("after destroy set c", &group);

        let group = Group::build();
        group.watch();
        group.members[0].widget().destroy();
        check("destroy first a", &group);

        let group = Group::build();
        group.watch();
        let [a4, _, c] = &group.members;
        let _ = a4.join_group(Some(c));
        check("join_group a c", &group);
        let _ = a4.set_inconsistent(true);
        let _ = a4.button().clicked();
        check("clicked active inconsistent a", &group);
        let _ = (a, a2);
        sweep.finish();
    });
}

fn constructed(
    label: Option<String>,
    button: &Button,
    active: bool,
    mode: bool,
    group: i32,
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        label.as_deref().unwrap_or("null"),
        b01(button.use_underline()),
        b01(active),
        b01(mode),
        group,
        if button.get_child().is_some() {
            "child"
        } else {
            "null"
        }
    )
}

fn toggle_row(toggle: &ToggleButton) -> String {
    let button = toggle.button();
    constructed(
        button.label_option(),
        &button,
        toggle.is_active(),
        toggle.get_mode(),
        -1,
    )
}

fn check_row(check: &CheckButton) -> String {
    let button = check.button();
    let mode = check.presentation().draw_indicator;
    constructed(button.label_option(), &button, check.is_active(), mode, -1)
}

fn radio_row(radio: &RadioButton) -> String {
    let button = radio.button();
    let group = radio.members().map_or(0, |members| members.len()) as i32;
    let mode = radio.presentation().draw_indicator;
    constructed(
        button.label_option(),
        &button,
        radio.is_active(),
        mode,
        group,
    )
}

#[test]
fn toggle_check_and_radio_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("toggle constructors");
        let first = RadioButton::new_with_label(None, "A").unwrap();
        let rows: Vec<(&str, String)> = vec![
            ("toggle new", toggle_row(&ToggleButton::new_empty())),
            (
                "toggle new_with_label",
                toggle_row(&ToggleButton::new_with_label("Go")),
            ),
            (
                "toggle new_with_mnemonic",
                toggle_row(&ToggleButton::new_with_mnemonic("_Go")),
            ),
            ("check new", check_row(&CheckButton::new_empty())),
            (
                "check new_with_label",
                check_row(&CheckButton::new_with_label("Go")),
            ),
            (
                "check new_with_mnemonic",
                check_row(&CheckButton::new_with_mnemonic("_Go")),
            ),
            (
                "radio new",
                radio_row(&RadioButton::new_in_group(None).unwrap()),
            ),
            (
                "radio new_with_label",
                radio_row(&RadioButton::new_with_label(None, "Go").unwrap()),
            ),
            (
                "radio new_with_mnemonic",
                radio_row(&RadioButton::new_with_mnemonic(None, "_Go").unwrap()),
            ),
            (
                "radio new_from_widget null",
                radio_row(&RadioButton::new_from_widget(None).unwrap()),
            ),
            (
                "radio new_with_label_from_widget null",
                radio_row(&RadioButton::new_with_label_from_widget(None, "Go").unwrap()),
            ),
            (
                "radio new_with_mnemonic_from_widget null",
                radio_row(&RadioButton::new_with_mnemonic_from_widget(None, "_Go").unwrap()),
            ),
        ];
        let joined = [
            RadioButton::new_from_widget(Some(&first)).unwrap(),
            RadioButton::new_with_label_from_widget(Some(&first), "Go").unwrap(),
            RadioButton::new_with_mnemonic_from_widget(Some(&first), "_Go").unwrap(),
        ];
        let names = [
            "radio new_from_widget",
            "radio new_with_label_from_widget",
            "radio new_with_mnemonic_from_widget",
        ];
        for (name, got) in rows {
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        // GTK prints each row right after construction; the group then holds 2, 3 and 4.
        for (index, (name, radio)) in names.iter().zip(&joined).enumerate() {
            let button = radio.button();
            let row = constructed(
                button.label_option(),
                &button,
                radio.is_active(),
                radio.presentation().draw_indicator,
                index as i32 + 2,
            );
            sweep.check(
                name,
                "ctor",
                row.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        assert_eq!(
            first.members().unwrap().len(),
            4,
            "the shared group holds all four"
        );
        sweep.finish();
    });
}

fn toggled_case(subject: &Subject) -> SignalCase {
    let (connect, disconnect, trigger) = (subject.clone(), subject.clone(), subject.clone());
    SignalCase {
        widget: subject.widget(),
        connect: Box::new(move |hook| match &connect {
            Subject::Toggle(toggle) => toggle.connect_toggled(move |_| hook()).ok(),
            Subject::Check(check) => check.connect_toggled(move |_| hook()).ok(),
        }),
        disconnect: Rc::new(move |id| match &disconnect {
            Subject::Toggle(toggle) => toggle.disconnect_toggled(id),
            Subject::Check(check) => check.disconnect(id),
        }),
        trigger: Box::new(move || {
            let _ = trigger.button().clicked();
        }),
    }
}

#[test]
fn toggle_check_and_radio_signals_dispatch_and_die_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("toggle signals");
        for (name, class) in [("toggled", "toggle"), ("check toggled", "check")] {
            let subject = Subject::make(class);
            let _placed = scene.place(&subject.owned(), Phase::Mapped);
            check_signal(&mut sweep, &table, name, &toggled_case(&subject));
        }
        let other = RadioButton::new_with_label(None, "O").unwrap();
        for name in ["radio toggled", "group-changed"] {
            let radio = RadioButton::new_with_label(None, "Go").unwrap();
            let _placed = scene.place(&OwnedWidget::new(radio.clone()), Phase::Mapped);
            let (connect, disconnect, trigger) = (radio.clone(), radio.clone(), radio.clone());
            let other = other.clone();
            let group = name == "group-changed";
            let case = SignalCase {
                widget: radio.widget(),
                connect: Box::new(move |hook| {
                    if connect.widget().is_destroyed() {
                        return None;
                    }
                    if group {
                        Some(connect.connect_group_changed(move |_| hook()))
                    } else {
                        connect.connect_toggled(move |_| hook()).ok()
                    }
                }),
                disconnect: Rc::new(move |id| disconnect.disconnect(id)),
                trigger: Box::new(move || {
                    if !group {
                        let _ = trigger.button().clicked();
                    } else if trigger.members().map_or(0, |m| m.len()) > 1 {
                        let _ = trigger.set_group(None);
                    } else {
                        let _ = trigger.join_group(Some(&other));
                    }
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}
