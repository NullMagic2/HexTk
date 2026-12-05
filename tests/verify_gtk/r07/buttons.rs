//! Module: hex_toolkit.tests.verify_gtk.r07.buttons
//! Purpose: Sweep the button family against GTK 3.24: constructors in every phase, Button actions
//! on an insensitive or repeated button, caption setters repeated, getters on every button class,
//! the toggled, group-changed, activate-link and value-changed class handlers, LinkButton uri and
//! visited, MenuButton direction, popover and align widget, ScaleButton adjustment and icons.
//! Created: 2026-11-28
//! Architecture: probes/buttons3.out (V/probes/gtk2-r07/buttons3.c, C subclasses logging their
//! class handlers). Link buttons use a class whose activate_link never chains to the launcher,
//! so no URI is opened. Rows compare as "log|state" in the probe's notation.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuItem};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{ImageError, ImageIconProvider, ImageIconRequest, ImagePixels};
use hex_toolkit::link_button::{LinkButton, LinkButtonClass};
use hex_toolkit::menu_button::{MenuButton, MenuButtonDirection, MenuButtonProperty};
use hex_toolkit::radio_button::{RadioButton, RadioButtonClass, RadioGroupChange};
use hex_toolkit::scale_button::{ScaleButton, ScaleButtonClass};
use hex_toolkit::widget::{
    Button, ButtonAction, ButtonImagePosition, ButtonRelief, ToggleButton, ToggleButtonClass,
    WidgetState,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/buttons3.out");
const KEY_FIELDS: usize = 2;
const URI_X: &str = "http://example.invalid/x";
const URI_A: &str = "http://example.invalid/a";
const STOCK_OK: &str = "gtk-ok";
/// GTK_ICON_SIZE_BUTTON, the scale button's icon size.
const ICON_SIZE_BUTTON: i32 = 4;
const ICON_NAME: &str = "edit-copy";
/// Terminal destroy: a destroyed button's image and relief reads fail closed to "no image" and
/// the normal relief; GTK's disposed button still reports the image it held and its relief.
const DESTROYED_READS: [(&str, &str); 2] = [(" img=set ", " img=null "), (" r=2 ", " r=0 ")];
/// GTK crashes in gtk_scale_button_set_icons with an empty icon array (isolated probe row).
const GTK_CRASH: &str = "crash";

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

/// No icon theme: the image keeps its icon name without pixels, as GTK's unthemed image.
struct NoIcons;

impl ImageIconProvider for NoIcons {
    fn load(&self, _request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        Ok(None)
    }
}

struct NoLaunch(Log);

impl LinkButtonClass for NoLaunch {
    fn activate_link(&self, link: &LinkButton) -> bool {
        self.0
            .push(format!("vf:activate-link:{}", u8::from(link.get_visited())));
        true
    }
}

struct ToggleRecorder(Log);

impl ToggleButtonClass for ToggleRecorder {
    fn toggled(&self, toggle: &ToggleButton) {
        self.0
            .push(format!("vf:toggled:{}", u8::from(toggle.is_active())));
    }
}

struct RadioRecorder(Log);

impl RadioButtonClass for RadioRecorder {
    fn group_changed(&self, radio: &RadioButton, _change: &RadioGroupChange) {
        let members = radio
            .get_group()
            .and_then(|group| group.members())
            .map_or(0, |m| m.len());
        self.0.push(format!("vf:group-changed:{members}"));
    }
}

struct ScaleRecorder(Log);

impl ScaleButtonClass for ScaleRecorder {
    fn value_changed(&self, _button: &ScaleButton, value: f64) {
        self.0.push(format!("vf:value-changed:{value:.3}"));
    }
}

/// One subject of the button family with the extras the probe prints for its class.
enum Subject {
    Button(Button),
    Toggle(ToggleButton),
    Check(CheckButton),
    Radio(RadioButton),
    Link(LinkButton),
}

impl Subject {
    fn button(&self) -> Button {
        match self {
            Self::Button(b) => b.clone(),
            Self::Toggle(t) => t.button(),
            Self::Check(c) => c.button(),
            Self::Radio(r) => r.button(),
            Self::Link(l) => l.button().clone(),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Button(b) => OwnedWidget::new(b.clone()),
            Self::Toggle(t) => OwnedWidget::new(t.clone()),
            Self::Check(c) => OwnedWidget::new(c.clone()),
            Self::Radio(r) => OwnedWidget::new(r.clone()),
            Self::Link(l) => OwnedWidget::new(l.clone()),
        }
    }

    fn state(&self) -> String {
        let b = self.button();
        let relief = match b.relief() {
            ButtonRelief::Normal => 0,
            ButtonRelief::Half => 1,
            ButtonRelief::None => 2,
        };
        let mut text = format!(
            "{} u={} img={} r={relief} f={} s={} p={}",
            b.label_option().unwrap_or_else(|| "null".to_owned()),
            u8::from(b.use_underline()),
            if b.get_image().is_some() {
                "set"
            } else {
                "null"
            },
            u8::from(b.focus_on_click()),
            u8::from(b.always_show_image()),
            position(b.image_position())
        );
        let toggle = match self {
            Self::Toggle(t) => Some((t.is_active(), t.get_inconsistent(), t.get_mode())),
            Self::Check(c) => {
                let p = c.presentation();
                Some((c.is_active(), p.inconsistent, p.draw_indicator))
            }
            Self::Radio(r) => {
                let p = r.presentation();
                Some((r.is_active(), p.inconsistent, p.draw_indicator))
            }
            _ => None,
        };
        if let Some((active, inconsistent, mode)) = toggle {
            text.push_str(&format!(
                " a={} i={} m={}",
                u8::from(active),
                u8::from(inconsistent),
                u8::from(mode)
            ));
        }
        if let Self::Radio(r) = self {
            let members = r
                .get_group()
                .and_then(|group| group.members())
                .map_or(0, |m| m.len());
            text.push_str(&format!(" g={members}"));
        }
        if let Self::Link(l) = self {
            text.push_str(&format!(
                " uri={} v={}",
                l.get_uri(),
                u8::from(l.get_visited())
            ));
        }
        text
    }
}

fn position(value: ButtonImagePosition) -> i32 {
    match value {
        ButtonImagePosition::Left => 0,
        ButtonImagePosition::Right => 1,
        ButtonImagePosition::Top => 2,
        ButtonImagePosition::Bottom => 3,
    }
}

fn link(uri: &str, label: &str, log: &Log) -> LinkButton {
    LinkButton::with_class(uri, Some(label), Rc::new(NoLaunch(log.clone()))).unwrap()
}

fn made(index: usize, source: &RadioButton) -> Subject {
    match index {
        0 => Subject::Button(Button::new_empty()),
        1 => Subject::Button(Button::new_with_label("L")),
        2 => Subject::Button(Button::new_with_mnemonic("_M")),
        3 => Subject::Button(
            Button::new_from_icon_name(Some(ICON_NAME), IconSize::MENU, Rc::new(NoIcons)).unwrap(),
        ),
        4 => Subject::Button(Button::new_from_stock(STOCK_OK).unwrap()),
        5 => Subject::Toggle(ToggleButton::new_with_mnemonic("_T")),
        6 => Subject::Check(CheckButton::new_with_mnemonic("_C")),
        7 => Subject::Radio(RadioButton::new_with_label(None, "R").unwrap()),
        8 => Subject::Radio(RadioButton::new_with_mnemonic(None, "_R").unwrap()),
        9 => Subject::Radio(RadioButton::new_from_widget(Some(source)).unwrap()),
        10 => Subject::Radio(RadioButton::new_with_label_from_widget(Some(source), "R2").unwrap()),
        11 => {
            Subject::Radio(RadioButton::new_with_mnemonic_from_widget(Some(source), "_R3").unwrap())
        }
        _ => Subject::Link(link(URI_X, "Link", &Log::default())),
    }
}

const CTORS: [&str; 13] = [
    "Button new",
    "Button new_with_label",
    "Button new_with_mnemonic",
    "Button new_from_icon_name",
    "Button new_from_stock",
    "ToggleButton new_with_mnemonic",
    "CheckButton new_with_mnemonic",
    "RadioButton new_with_label",
    "RadioButton new_with_mnemonic",
    "RadioButton new_from_widget",
    "RadioButton new_with_label_from_widget",
    "RadioButton new_with_mnemonic_from_widget",
    "LinkButton new_with_label",
];

#[test]
fn button_family_constructors_keep_their_state_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("button constructors in every phase");
        for (index, name) in CTORS.into_iter().enumerate() {
            for phase in Phase::ALL {
                let source = RadioButton::new("src");
                let subject = made(index, &source);
                let _placed = scene.place(&subject.owned(), phase);
                let got = subject.state();
                let key = format!("ctor|{name} {}", phase.label());
                let mut want = table.want(&key).to_owned();
                if phase == Phase::Destroyed {
                    for (gtk, hex) in DESTROYED_READS {
                        want = want.replace(gtk, hex);
                    }
                }
                sweep.check(&key, "ctor", got, want);
            }
        }
        sweep.finish();
    });
}

fn watch(widget: &WidgetState, log: &Log) {
    let sink = log.clone();
    let _ = widget.connect_notify(None, move |event| sink.push(format!("n:{}", event.name)));
}

fn watch_actions(button: &Button, log: &Log) {
    let sink = log.clone();
    let _ = button.connect_clicked(move |_| sink.push("clicked"));
    for (action, name) in [
        (ButtonAction::Pressed, "pressed"),
        (ButtonAction::Released, "released"),
        (ButtonAction::Enter, "enter"),
        (ButtonAction::Leave, "leave"),
    ] {
        let sink = log.clone();
        let _ = button.connect_action(action, move |_| sink.push(name));
    }
}

#[test]
fn button_actions_setters_and_class_getters_follow_gtk_at_their_limits() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("button actions and setters at their limits");
        let mut row = |key: &str, got: String| {
            sweep.check(key, "row", got.as_str(), table.want(key));
        };
        let log = Log::default();
        let b = Button::new("Go");
        watch(b.widget(), &log);
        watch_actions(&b, &log);
        let _ = b.widget().set_sensitive(false);
        log.take();
        let _ = b.clicked();
        row("act|clicked insensitive", log.take());
        let _ = b.pressed();
        let _ = b.released();
        row("act|pressed insensitive", log.take());
        let _ = b.enter();
        let _ = b.leave();
        row("act|enter insensitive", log.take());
        let _ = b.widget().set_sensitive(true);
        log.take();
        let _ = b.pressed();
        let _ = b.pressed();
        let _ = b.released();
        row("act|pressed twice", log.take());
        let _ = b.enter();
        let _ = b.enter();
        let _ = b.pressed();
        let _ = b.released();
        row("act|enter twice then press", log.take());
        let _ = b.released();
        row("act|released unpressed", log.take());
        let _ = b.leave();
        let _ = b.leave();
        row("act|leave twice", log.take());
        for (case, value) in [false, false, true, true].into_iter().enumerate() {
            let _ = b.set_focus_on_click(value);
            let got = format!("{}|{}", u8::from(b.focus_on_click()), log.take());
            row(&format!("set|set_focus_on_click {case}"), got);
        }
        for (case, value) in [true, true, false, false].into_iter().enumerate() {
            let _ = b.set_always_show_image(value);
            let got = format!("{}|{}", u8::from(b.always_show_image()), log.take());
            row(&format!("set|set_always_show_image {case}"), got);
        }
        use ButtonImagePosition as P;
        for (case, value) in [P::Left, P::Top, P::Top, P::Bottom, P::Right, P::Left]
            .into_iter()
            .enumerate()
        {
            let _ = b.set_image_position(value);
            let got = format!("{}|{}", position(b.image_position()), log.take());
            row(&format!("set|set_image_position {case}"), got);
        }
        let kinds = [
            ("ToggleButton", Subject::Toggle(ToggleButton::new_empty())),
            ("CheckButton", Subject::Check(CheckButton::new_empty())),
            (
                "RadioButton",
                Subject::Radio(RadioButton::new_in_group(None).unwrap()),
            ),
            (
                "LinkButton",
                Subject::Link(
                    LinkButton::with_class(
                        "http://example.invalid/",
                        None,
                        Rc::new(NoLaunch(log.clone())),
                    )
                    .unwrap(),
                ),
            ),
            ("Button", Subject::Button(Button::new_empty())),
        ];
        for (name, subject) in kinds {
            row(&format!("get|{name}"), subject.state());
        }
        sweep.finish();
    });
}

#[test]
fn toggle_radio_and_link_class_handlers_follow_gtk_at_their_limits() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("toggle, radio and link class handlers");
        let mut row = |key: &str, got: String| {
            sweep.check(key, "row", got.as_str(), table.want(key));
        };
        let log = Log::default();
        let t = ToggleButton::new("T");
        t.set_class(Some(Rc::new(ToggleRecorder(log.clone()))))
            .unwrap();
        watch(t.button().widget(), &log);
        watch_actions(&t.button(), &log);
        let sink = log.clone();
        let _ = t.connect_toggled(move |_| sink.push("toggled"));
        log.take();
        let state = |t: &ToggleButton| Subject::Toggle(t.clone()).state();
        let _ = t.set_active(false);
        row(
            "tog|set_active same",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.toggled();
        row(
            "tog|toggled direct",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.set_inconsistent(true);
        row(
            "tog|set_inconsistent",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.set_active(true);
        row(
            "tog|set_active inconsistent",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.button().clicked();
        row(
            "tog|clicked inconsistent",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.set_mode(false);
        row(
            "tog|set_mode false same",
            format!("{}|{}", log.take(), state(&t)),
        );
        let _ = t.set_mode(true);
        row("tog|set_mode true", format!("{}|{}", log.take(), state(&t)));

        let log = Log::default();
        let a = RadioButton::new("A");
        let b = RadioButton::new("B");
        for radio in [&a, &b] {
            radio.set_class(Some(Rc::new(RadioRecorder(log.clone()))));
            watch(radio.button().widget(), &log);
            watch_actions(&radio.button(), &log);
        }
        log.take();
        let _ = b.join_group(Some(&a));
        row("radio|join", log.take());
        let _ = b.join_group(Some(&a));
        row("radio|join again", log.take());
        let _ = b.set_group(None);
        row("radio|leave", log.take());
        let _ = b.set_group(None);
        row("radio|leave alone", log.take());
        let _ = a.join_group(Some(&a));
        row("radio|join self", log.take());
        let _ = a.join_group(Some(&b));
        log.take();
        b.widget().destroy();
        row("radio|member destroyed", log.take());

        let log = Log::default();
        let l = link(URI_A, "A", &log);
        watch(l.button().widget(), &log);
        watch_actions(l.button(), &log);
        log.take();
        let state = |l: &LinkButton| Subject::Link(l.clone()).state();
        let _ = l.button().clicked();
        row("link|clicked", format!("{}|{}", log.take(), state(&l)));
        let _ = l.set_visited(true);
        row("link|set_visited", format!("{}|{}", log.take(), state(&l)));
        let _ = l.set_visited(true);
        row(
            "link|set_visited again",
            format!("{}|{}", log.take(), state(&l)),
        );
        let _ = l.button().clicked();
        row(
            "link|clicked visited",
            format!("{}|{}", log.take(), state(&l)),
        );
        let _ = l.set_uri(URI_A);
        row("link|set_uri same", format!("{}|{}", log.take(), state(&l)));
        let _ = l.set_visited(true);
        log.take();
        let _ = l.set_uri("");
        row(
            "link|set_uri empty",
            format!("{}|{}", log.take(), state(&l)),
        );
        let _ = l.set_uri("file:///nonexistent/b");
        row("link|set_uri file", format!("{}|{}", log.take(), state(&l)));
        let _ = l.set_visited(false);
        row(
            "link|set_visited false",
            format!("{}|{}", log.take(), state(&l)),
        );
        sweep.finish();
    });
}

/// MenuButton reports its own properties through its change signal and widget properties
/// (sensitive) through the widget notify; both feed the log with GTK's names.
fn watch_menu(m: &MenuButton, log: &Log) {
    let sink = log.clone();
    m.connect_changed(move |property| {
        let name = match property {
            MenuButtonProperty::Popup => "popup",
            MenuButtonProperty::Popover => "popover",
            MenuButtonProperty::Direction => "direction",
            MenuButtonProperty::AlignWidget => "align-widget",
            MenuButtonProperty::MenuModel => "menu-model",
            MenuButtonProperty::UsePopover => "use-popover",
        };
        sink.push(format!("n:{name}"));
    });
    let sink = log.clone();
    let own = [
        "popup",
        "popover",
        "direction",
        "align-widget",
        "menu-model",
        "use-popover",
    ];
    let _ = m.widget().connect_notify(None, move |event| {
        if !own.contains(&event.name) {
            sink.push(format!("n:{}", event.name));
        }
    });
}

fn direction(value: MenuButtonDirection) -> i32 {
    match value {
        MenuButtonDirection::Up => 0,
        MenuButtonDirection::Down => 1,
        MenuButtonDirection::Left => 2,
        MenuButtonDirection::Right => 3,
        MenuButtonDirection::None => 4,
    }
}

fn menu_model() -> ApplicationMenu {
    let item = ApplicationMenuItem {
        label: "Item".to_owned(),
        action: None,
        submenu: None,
    };
    ApplicationMenu::new(Some("r07-menu"), vec![item]).unwrap()
}

#[test]
fn menu_and_scale_buttons_follow_gtk_at_their_limits_and_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("menu and scale buttons");
        let mut row = |key: &str, got: String| {
            sweep.check(key, "row", got.as_str(), table.want(key));
        };
        let log = Log::default();
        let m = MenuButton::new();
        watch_menu(&m, &log);
        log.take();
        use MenuButtonDirection as D;
        for (case, value) in [D::Down, D::Up, D::Up, D::Left, D::Right, D::None, D::Down]
            .into_iter()
            .enumerate()
        {
            let _ = m.set_direction(value);
            let got = format!("{}|{}", direction(m.get_direction()), log.take());
            row(&format!("menu|set_direction {case}"), got);
        }
        let set = |present: bool| if present { "set" } else { "null" };
        row(
            "menu|get_popup none",
            format!(
                "{}|{}",
                set(m.get_popup().is_some()),
                set(m.get_popover().is_some())
            ),
        );
        for (case, value) in [false, false, true, true].into_iter().enumerate() {
            let _ = m.set_use_popover(value);
            let got = format!("{}|{}", u8::from(m.get_use_popover()), log.take());
            row(&format!("menu|set_use_popover {case}"), got);
        }
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let mb = MenuButton::new();
            let placed = scene.place(&OwnedWidget::new(mb.clone()), phase);
            watch_menu(&mb, &log);
            log.take();
            let _ = mb.set_menu_model(Some(&menu_model()));
            let got = format!(
                "{}|popup={} popover={}",
                log.take(),
                set(mb.get_popup().is_some()),
                set(mb.get_popover().is_some())
            );
            row(&format!("menu|set_menu_model {}", phase.label()), got);
            let toplevel = placed.window().map(|window| window.widget());
            let _ = mb.set_align_widget(toplevel.as_ref());
            let got = format!("{}|{}", log.take(), set(mb.get_align_widget().is_some()));
            row(&format!("menu|align-widget {}", phase.label()), got);
        }
        let log = Log::default();
        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 2.0, 20.0, 0.0).unwrap();
        let sb = ScaleButton::with_class(
            ICON_SIZE_BUTTON,
            adjustment,
            &[],
            None,
            Rc::new(ScaleRecorder(log.clone())),
        )
        .unwrap();
        watch(&sb.widget(), &log);
        log.take();
        // HexTk's scale button always owns live minus, plus and popup parts (GTK: non-NULL).
        let parts = [
            sb.get_minus_button().widget().is_destroyed(),
            sb.get_plus_button().widget().is_destroyed(),
            sb.get_popup().widget().is_destroyed(),
        ];
        let names = ["minus", "plus", "popup"];
        let got: Vec<&str> = parts
            .iter()
            .zip(names)
            .map(|(destroyed, name)| if *destroyed { "null" } else { name })
            .collect();
        row("sb|parts", got.join(" "));
        let _ = sb.set_value(0.0);
        row("sb|set_value same", log.take());
        let _ = sb.set_value(500.0);
        row(
            "sb|set_value high",
            format!("{} {:.3}", log.take(), sb.get_value()),
        );
        let _ = sb.set_value(-5.0);
        row(
            "sb|set_value low",
            format!("{} {:.3}", log.take(), sb.get_value()),
        );
        let _ = sb.set_adjustment(Some(sb.get_adjustment()));
        row("sb|set_adjustment same", log.take());
        let _ = sb.set_adjustment(Some(
            Adjustment::new(30.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap(),
        ));
        let a = sb.get_adjustment();
        let got = format!("{} {:.3} {:.3}", log.take(), a.get_value(), sb.get_value());
        row("sb|set_adjustment clamped value", got);
        let _ = sb.set_adjustment(None);
        let a = sb.get_adjustment();
        let got = format!(
            "{} {:.3} {:.3} {:.3}",
            log.take(),
            a.get_value(),
            a.get_lower(),
            a.get_upper()
        );
        row("sb|set_adjustment null", got);
        let icons: Vec<String> = [
            "audio-volume-muted",
            "audio-volume-high",
            "audio-volume-low",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let _ = sb.set_icons(&icons);
        let first = log.take();
        let _ = sb.set_icons(&icons);
        row("sb|set_icons three", format!("{first} {}", log.take()));
        assert_eq!(
            table.want("sb|set_icons empty"),
            GTK_CRASH,
            "GTK crashes on no icons"
        );
        let _ = sb.set_icons(&[]);
        assert!(
            sb.get_adjustment().get_upper() >= 0.0,
            "an empty icon list is safe"
        );
        sweep.finish();
    });
}
