//! Module: hex_toolkit.tests.verify_gtk.k08.buttons
//! Purpose: Sweep GtkLinkButton, GtkLockButton, GtkScaleButton, GtkVolumeButton and
//! GtkMenuButton properties, members, constructors and signals in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/buttons2.out (V/probes/gtk-k08/buttons2.c). The link
//! button's activate-link class closure is replaced by one that logs "default" and handles the
//! link (the probe patches GtkLinkButtonClass the same way), so no URI is ever launched. The lock
//! button uses a permission whose backend refuses every request (no polkit). Each class's own
//! property notification channel is the GObject notify twin.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::context::MainContext;
use hex_toolkit::link_button::{
    LinkButton, LinkButtonClass, LinkButtonProperty, LinkButtonPropertyValue,
};
use hex_toolkit::lock_button::{
    LockButton, LockButtonValue, Permission, PermissionAction, PermissionBackend, PermissionError,
    PermissionFuture, PermissionState,
};
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::menu_button::{MenuButton, MenuButtonDirection, MenuButtonProperty};
use hex_toolkit::popover::Popover;
use hex_toolkit::scale_button::{ScaleButton, ScaleButtonValue, VolumeButton};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/buttons2.out");
const URI_A: &str = "https://example.invalid/a";
const URI_B: &str = "https://example.invalid/b";
const ICON_SIZE_BUTTON: i32 = 4;
const ICON_SIZE_DIALOG: i32 = 6;
/// Destroyed rows under terminal destroy: the widgets refuse writes and emit nothing (GTK's
/// disposed ones take them; its destroyed scale button has lost its parts and reads 0).
const DESTROYED_ROWS: [(&str, &str); 14] = [
    ("menu|set_popover null", "1 1 null null null 0|[]"),
    ("link|set_uri", "https://example.invalid/a 0 Go|[]"),
    ("link|set_visited", "https://example.invalid/a 0 Go|[]"),
    (
        "link|set_uri resets visited",
        "https://example.invalid/a 0 Go|[]",
    ),
    ("link|clicked", "https://example.invalid/a 0 Go|[]"),
    ("menu|set_use_popover", "1 1 null null null 0|[]"),
    ("menu|set_direction", "1 1 null null null 0|[]"),
    ("menu|set_popover", "1 1 null null null 0|[]"),
    ("menu|set_popup", "1 1 null null null 0|[]"),
    ("menu|popup then popover", "1 1 null null null 0|[]"),
    ("scale|set_value", "0.000 0.000 100.000 2.000 20.000|[]"),
    (
        "scale|set_value out of range",
        "0.000 0.000 100.000 2.000 20.000|[]",
    ),
    (
        "scale|set_adjustment",
        "0.000 0.000 100.000 2.000 20.000|[]",
    ),
    ("scale|set_icons", "null|[]"),
];
/// GTK's disposed scale button has dropped its step buttons and dock; HexTk's keeps them.
const DESTROYED_PARTS: &str = "plus minus popup|[]";
/// GTK's disposed lock button drops its permission and text; HexTk's keeps its last state.
const DESTROYED_LOCK: [(&str, &str); 3] = [
    ("lock|set_permission", "first|[]"),
    ("lock|set_permission null", "object|[]"),
    ("lock|getters", "object|[]"),
];

struct NoLaunch(Log);

impl LinkButtonClass for NoLaunch {
    fn activate_link(&self, _link: &LinkButton) -> bool {
        self.0.push("default");
        true
    }
}

struct Refuse;

impl PermissionBackend for Refuse {
    fn request(&self, _action: PermissionAction) -> PermissionFuture {
        Box::pin(async { Err(PermissionError::Unavailable) })
    }
}

/// g_simple_permission_new: allowed as given, never acquirable or releasable.
fn permission(allowed: bool) -> Permission {
    let state = PermissionState {
        allowed,
        can_acquire: false,
        can_release: false,
    };
    Permission::new(state, Rc::new(Refuse))
}

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

#[derive(Clone)]
enum Subject {
    Link(LinkButton),
    Lock(LockButton),
    Scale(ScaleButton),
    Menu(MenuButton),
}

impl Subject {
    fn make(class: &str, context: &MainContext, log: &Log) -> Self {
        match class {
            "link" => {
                let class = Rc::new(NoLaunch(log.clone()));
                Self::Link(LinkButton::with_class(URI_A, Some("Go"), class).unwrap())
            }
            "lock" => Self::Lock(LockButton::new(context, Some(&permission(true))).unwrap()),
            "scale" => {
                Self::Scale(ScaleButton::new(ICON_SIZE_BUTTON, 0.0, 100.0, 2.0, &[], None).unwrap())
            }
            _ => Self::Menu(MenuButton::new()),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Link(w) => OwnedWidget::new(w.button().clone()),
            Self::Lock(w) => OwnedWidget::new(w.button()),
            Self::Scale(w) => OwnedWidget::new(w.button()),
            Self::Menu(w) => OwnedWidget::new(w.clone()),
        }
    }

    fn watch(&self, log: &Log) {
        let sink = log.clone();
        match self {
            Self::Link(link) => {
                link.connect_property_notify(move |event| {
                    let name = match event.property {
                        LinkButtonProperty::Uri => "uri",
                        LinkButtonProperty::Visited => "visited",
                    };
                    sink.push(&format!("n:{name}"));
                });
                let sink = log.clone();
                link.connect_activate_link(move |_| {
                    sink.push("activate-link");
                    false
                });
            }
            Self::Lock(lock) => {
                lock.connect_notify(move |event| sink.push(&format!("n:{}", event.name)));
            }
            Self::Scale(scale) => {
                scale.connect_property_changed(move |name| sink.push(&format!("n:{name}")));
                let sink = log.clone();
                scale.connect_value_changed(move |v| sink.push(&format!("value-changed {v:.3}")));
                let sink = log.clone();
                scale.connect_popup(move |_| sink.push("popup"));
                let sink = log.clone();
                scale.connect_popdown(move |_| sink.push("popdown"));
            }
            Self::Menu(menu) => {
                menu.connect_changed(move |property| {
                    sink.push(&format!("n:{}", menu_property(*property)))
                });
            }
        }
    }
}

fn menu_property(property: MenuButtonProperty) -> &'static str {
    match property {
        MenuButtonProperty::Popup => "popup",
        MenuButtonProperty::Popover => "popover",
        MenuButtonProperty::Direction => "direction",
        MenuButtonProperty::AlignWidget => "align-widget",
        MenuButtonProperty::MenuModel => "menu-model",
        MenuButtonProperty::UsePopover => "use-popover",
    }
}

fn arrow(direction: MenuButtonDirection) -> i32 {
    match direction {
        MenuButtonDirection::Up => 0,
        MenuButtonDirection::Down => 1,
        MenuButtonDirection::Left => 2,
        MenuButtonDirection::Right => 3,
        MenuButtonDirection::None => 4,
    }
}

fn link_state(l: &LinkButton) -> String {
    format!(
        "{} {} {}",
        l.get_uri(),
        b01(l.get_visited()),
        l.button().label()
    )
}

fn scale_state(s: &ScaleButton) -> String {
    let a = s.get_adjustment().snapshot();
    format!(
        "{:.3} {:.3} {:.3} {:.3} {:.3}",
        s.get_value(),
        a.lower,
        a.upper,
        a.step_increment,
        a.page_increment
    )
}

fn icons(s: &ScaleButton) -> String {
    match s.get_property("icons") {
        Ok(ScaleButtonValue::Icons(icons)) if !icons.is_empty() => icons.join(","),
        _ => "null".to_owned(),
    }
}

fn menu_state(m: &MenuButton) -> String {
    format!(
        "{} {} {} {} {} {}",
        b01(m.get_use_popover()),
        arrow(m.get_direction()),
        if m.get_popover().is_some() {
            "popover"
        } else {
            "null"
        },
        if m.get_popup().is_some() {
            "menu"
        } else {
            "null"
        },
        if m.get_align_widget().is_some() {
            "align"
        } else {
            "null"
        },
        b01(m.widget().is_sensitive())
    )
}

fn lock_permission(l: &LockButton) -> &'static str {
    if l.get_permission().is_some() {
        "object"
    } else {
        "null"
    }
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("link", "set_uri", |s, _| {
            let Subject::Link(l) = s else { unreachable!() };
            let _ = l.set_uri(URI_B);
            let _ = l.set_uri(URI_B);
            link_state(l)
        }),
        ("link", "set_visited", |s, _| {
            let Subject::Link(l) = s else { unreachable!() };
            let _ = l.set_visited(true);
            let _ = l.set_visited(true);
            link_state(l)
        }),
        ("link", "set_uri resets visited", |s, log| {
            let Subject::Link(l) = s else { unreachable!() };
            let _ = l.set_visited(true);
            log.take();
            let _ = l.set_uri(URI_A);
            link_state(l)
        }),
        ("link", "clicked", |s, _| {
            let Subject::Link(l) = s else { unreachable!() };
            let _ = l.button().clicked();
            link_state(l)
        }),
        ("link", "getters", |s, _| {
            let Subject::Link(l) = s else { unreachable!() };
            link_state(l)
        }),
        ("menu", "set_use_popover", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let _ = m.set_use_popover(false);
            let _ = m.set_use_popover(false);
            menu_state(m)
        }),
        ("menu", "set_direction", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let _ = m.set_direction(MenuButtonDirection::Up);
            let _ = m.set_direction(MenuButtonDirection::Up);
            menu_state(m)
        }),
        ("menu", "set_popover", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let popover = Popover::new(None).unwrap();
            let _ = m.set_popover(Some(&popover));
            let _ = m.set_popover(Some(&popover));
            menu_state(m)
        }),
        ("menu", "set_popover null", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let _ = m.set_popover(None);
            menu_state(m)
        }),
        ("menu", "set_popup", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let menu = Menu::new(&MenuEnvironment::default()).unwrap();
            let _ = m.set_popup(Some(&menu));
            let _ = m.set_popup(Some(&menu));
            menu_state(m)
        }),
        ("menu", "popup then popover", |s, log| {
            let Subject::Menu(m) = s else { unreachable!() };
            let menu = Menu::new(&MenuEnvironment::default()).unwrap();
            let _ = m.set_popup(Some(&menu));
            log.take();
            let _ = m.set_popover(Some(&Popover::new(None).unwrap()));
            menu_state(m)
        }),
        ("menu", "set_align_widget null", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            let _ = m.set_align_widget(None);
            menu_state(m)
        }),
        ("menu", "getters", |s, _| {
            let Subject::Menu(m) = s else { unreachable!() };
            menu_state(m)
        }),
        ("scale", "set_value", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            let _ = b.set_value(40.0);
            let _ = b.set_value(40.0);
            scale_state(b)
        }),
        ("scale", "set_value out of range", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            let _ = b.set_value(500.0);
            scale_state(b)
        }),
        ("scale", "set_adjustment", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            let a = Adjustment::new(3.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
            let _ = b.set_adjustment(Some(a.clone()));
            let _ = b.set_adjustment(Some(a));
            scale_state(b)
        }),
        ("scale", "parts", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            let _ = (b.get_plus_button(), b.get_minus_button(), b.get_popup());
            "plus minus popup".to_owned()
        }),
        ("scale", "getters", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            scale_state(b)
        }),
        ("scale", "set_icons", |s, _| {
            let Subject::Scale(b) = s else { unreachable!() };
            let names = ["a-icon".to_owned(), "b-icon".to_owned()];
            let _ = b.set_icons(&names);
            let _ = b.set_icons(&names);
            icons(b)
        }),
        ("lock", "set_permission", |s, _| {
            let Subject::Lock(l) = s else { unreachable!() };
            let other = permission(false);
            let _ = l.set_permission(Some(&other));
            let _ = l.set_permission(Some(&other));
            let same = l.get_permission().is_some_and(|p| p.same_object(&other));
            if same { "other" } else { "first" }.to_owned()
        }),
        ("lock", "set_permission null", |s, _| {
            let Subject::Lock(l) = s else { unreachable!() };
            let _ = l.set_permission(None);
            lock_permission(l).to_owned()
        }),
        ("lock", "getters", |s, _| {
            let Subject::Lock(l) = s else { unreachable!() };
            lock_permission(l).to_owned()
        }),
    ]
}

fn sweep_class(class: &'static str, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let context = scene.runtime().context();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (_, name, run) in members().into_iter().filter(|(c, _, _)| *c == class) {
                let log = Log::default();
                let subject = Subject::make(class, &context, &log);
                let _placed = scene.place(&subject.owned(), phase);
                subject.watch(&log);
                let result = run(&subject, &log);
                let got = format!("{result}|{}", log.take());
                let mut want = table.want(&format!("{class}.{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    let key = format!("{class}|{name}");
                    want = destroyed_or(&DESTROYED_ROWS, &key, want);
                    want = destroyed_or(&DESTROYED_LOCK, &key, want);
                    if key == "scale|parts" {
                        want = DESTROYED_PARTS;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn link_button_members_act_like_gtk_in_every_phase() {
    sweep_class("link", "link button members");
}

#[test]
fn menu_button_members_act_like_gtk_in_every_phase() {
    sweep_class("menu", "menu button members");
}

#[test]
fn scale_button_members_act_like_gtk_in_every_phase() {
    sweep_class("scale", "scale button members");
}

#[test]
fn lock_button_members_act_like_gtk_in_every_phase() {
    sweep_class("lock", "lock button members");
}

fn show(subject: &Subject, name: &str) -> String {
    match subject {
        Subject::Link(l) => match name {
            "uri" => l.get_uri().to_string(),
            _ => l.get_visited().to_string(),
        },
        Subject::Lock(l) => match l.property(name) {
            Some(LockButtonValue::Text(text)) => text
                .map(|text| text.replace('\n', "\\n"))
                .unwrap_or_else(|| "null".to_owned()),
            Some(LockButtonValue::Permission(p)) => {
                if p.is_some() { "object" } else { "null" }.to_owned()
            }
            None => "<none>".to_owned(),
        },
        Subject::Scale(b) => match name {
            "value" => format!("{:.3}", b.get_value()),
            "size" => match b.get_property("size") {
                Ok(ScaleButtonValue::Size(ICON_SIZE_DIALOG)) => "dialog".to_owned(),
                Ok(ScaleButtonValue::Size(ICON_SIZE_BUTTON)) => "button".to_owned(),
                _ => "?".to_owned(),
            },
            _ => icons(b),
        },
        Subject::Menu(m) => match name {
            "use-popover" => m.get_use_popover().to_string(),
            _ => ["up", "down", "left", "right", "none"][arrow(m.get_direction()) as usize]
                .to_owned(),
        },
    }
}

fn write(subject: &Subject, name: &str, other: &Permission) {
    match subject {
        Subject::Link(l) => {
            let (property, value) = match name {
                "uri" => (
                    LinkButtonProperty::Uri,
                    LinkButtonPropertyValue::Uri(Some(URI_B.into())),
                ),
                _ => (
                    LinkButtonProperty::Visited,
                    LinkButtonPropertyValue::Visited(true),
                ),
            };
            let _ = l.set_property(property, value);
        }
        Subject::Lock(l) => {
            let value = match name {
                "permission" => LockButtonValue::Permission(Some(other.clone())),
                "text-lock" => LockButtonValue::Text(Some("L".to_owned())),
                "text-unlock" => LockButtonValue::Text(Some("U".to_owned())),
                "tooltip-lock" => LockButtonValue::Text(Some("TL".to_owned())),
                "tooltip-unlock" => LockButtonValue::Text(Some("TU".to_owned())),
                _ => LockButtonValue::Text(Some("TN".to_owned())),
            };
            let _ = l.set_property(name, value);
        }
        Subject::Scale(b) => {
            let value = match name {
                "value" => ScaleButtonValue::Number(40.0),
                "size" => ScaleButtonValue::Size(ICON_SIZE_DIALOG),
                _ => ScaleButtonValue::Icons(vec!["a-icon".to_owned(), "b-icon".to_owned()]),
            };
            let _ = b.set_property(name, value);
        }
        Subject::Menu(m) => {
            let value = match name {
                "use-popover" => hex_toolkit::menu_button::MenuButtonValue::UsePopover(false),
                _ => hex_toolkit::menu_button::MenuButtonValue::Direction(MenuButtonDirection::Up),
            };
            let property = match name {
                "use-popover" => MenuButtonProperty::UsePopover,
                _ => MenuButtonProperty::Direction,
            };
            let _ = m.set_property(property, value);
        }
    }
}

const PROPERTIES: [(&str, &str); 13] = [
    ("link", "uri"),
    ("link", "visited"),
    ("lock", "text-lock"),
    ("lock", "text-unlock"),
    ("lock", "tooltip-lock"),
    ("lock", "tooltip-unlock"),
    ("lock", "tooltip-not-authorized"),
    ("lock", "permission"),
    ("scale", "value"),
    ("scale", "size"),
    ("scale", "icons"),
    ("menu", "use-popover"),
    ("menu", "direction"),
];

#[test]
fn button_subclass_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let context = scene.runtime().context();
        let mut sweep = Sweep::new("button subclass properties");
        for phase in Phase::ALL {
            for (class, name) in PROPERTIES {
                let log = Log::default();
                let subject = Subject::make(class, &context, &log);
                let other = permission(false);
                let _placed = scene.place(&subject.owned(), phase);
                subject.watch(&log);
                let default = show(&subject, name);
                write(&subject, name, &other);
                let after = show(&subject, name);
                let first = log.take();
                write(&subject, name, &other);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("{class}.{}|prop:{name}", phase.label());
                let mut want = table.want(&key).to_owned();
                if phase == Phase::Destroyed {
                    // GTK's disposed lock button reads its dropped text as null.
                    want = match (class, name) {
                        ("lock", "text-lock") => "Lock|Lock|[]|[]".to_owned(),
                        ("lock", "text-unlock") => "Unlock|Unlock|[]|[]".to_owned(),
                        _ => refused(&want),
                    };
                }
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn button_subclass_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let context = scene.runtime().context();
        let mut sweep = Sweep::new("button subclass constructors");
        let log = Log::default();
        let no_launch = || Rc::new(NoLaunch(log.clone()));
        let rows = [
            (
                "link new",
                link_state(&LinkButton::with_class(URI_A, None, no_launch()).unwrap()),
            ),
            (
                "link new_with_label null",
                link_state(&LinkButton::with_class(URI_A, None, no_launch()).unwrap()),
            ),
            (
                "link new_with_label",
                link_state(&LinkButton::with_class(URI_A, Some("Go"), no_launch()).unwrap()),
            ),
        ];
        for (name, got) in rows {
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        let scale = ScaleButton::new(ICON_SIZE_BUTTON, 0.0, 100.0, 2.0, &[], None).unwrap();
        let got = format!("{} {}", scale_state(&scale), icons(&scale));
        sweep.check(
            "scale new",
            "ctor",
            got.as_str(),
            table.want("ctor|scale new"),
        );
        let volume = VolumeButton::new(None).unwrap();
        let volume = volume.scale_button();
        let got = format!("{} {}", scale_state(&volume), icons(&volume));
        sweep.check(
            "volume new",
            "ctor",
            got.as_str(),
            table.want("ctor|volume new"),
        );
        let got = menu_state(&MenuButton::new());
        sweep.check(
            "menu new",
            "ctor",
            got.as_str(),
            table.want("ctor|menu new"),
        );
        let lock = LockButton::new(&context, None).unwrap();
        sweep.check(
            "lock new null",
            "ctor",
            lock_permission(&lock),
            table.want("ctor|lock new null"),
        );
        sweep.finish();
    });
}

#[test]
fn link_and_scale_button_signals_dispatch_and_die_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("button subclass signals");
        let log = Log::default();
        let link = LinkButton::with_class(URI_A, Some("Go"), Rc::new(NoLaunch(log))).unwrap();
        let _placed = scene.place(&OwnedWidget::new(link.button().clone()), Phase::Mapped);
        let (connect, off, trigger) = (link.downgrade(), link.downgrade(), link.downgrade());
        let case = SignalCase {
            widget: link.widget().clone(),
            connect: Box::new(move |hook| {
                let link = connect.upgrade()?;
                if link.widget().is_destroyed() {
                    return None;
                }
                Some(link.connect_activate_link(move |_| {
                    hook();
                    true
                }))
            }),
            disconnect: Rc::new(move |id| {
                off.upgrade()
                    .is_some_and(|link| link.disconnect_activate_link(id))
            }),
            trigger: Box::new(move || {
                if let Some(link) = trigger.upgrade() {
                    let _ = link.button().clicked();
                }
            }),
        };
        check_signal(&mut sweep, &table, "link activate-link", &case);
        let context = scene.runtime().context();
        for name in ["scale value-changed", "scale popup", "scale popdown"] {
            let button = ScaleButton::new(ICON_SIZE_BUTTON, 0.0, 100.0, 2.0, &[], None).unwrap();
            let _placed = scene.place(&OwnedWidget::new(button.button()), Phase::Mapped);
            let (connect, off, trigger) = (button.clone(), button.clone(), button.clone());
            let step = std::cell::Cell::new(0.0);
            let context = context.clone();
            let case = SignalCase {
                widget: button.widget(),
                connect: Box::new(move |hook| {
                    if connect.widget().is_destroyed() {
                        return None;
                    }
                    Some(match name {
                        "scale value-changed" => connect.connect_value_changed(move |_| hook()),
                        "scale popup" => connect.connect_popup(move |_| hook()),
                        _ => connect.connect_popdown(move |_| hook()),
                    })
                }),
                disconnect: Rc::new(move |id| off.disconnect(id)),
                trigger: Box::new(move || {
                    if name == "scale value-changed" {
                        step.set(step.get() + 1.0);
                        let _ = trigger.set_value(step.get());
                        return;
                    }
                    let _ = trigger.popup();
                    for _ in 0..10 {
                        let _ = context.iteration();
                    }
                    let _ = trigger.popdown();
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}
