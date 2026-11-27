//! Module: hex_toolkit.tests.verify_gtk.k08.button
//! Purpose: Sweep the GtkButton properties, members, guarded inputs, constructors and signals
//! against GTK 3.24 in every lifecycle phase.
//! Created: 2026-11-23
//! Architecture: Each row runs on a fresh Button::new("Go"), the twin of
//! gtk_button_new_with_label (probes/button.out from V/probes/gtk-k08/button.c). Member rows
//! print "result|notify|signals", where signals are the clicked, activate, pressed, released,
//! enter and leave emissions recorded from after placing.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k08_support::{
    KEY_FIELDS, Log, SignalCase, check_signal, destroyed_or, flag, refused, text,
};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::image::Image;
use hex_toolkit::widget::{
    Button, ButtonAction, ButtonImagePosition, ButtonPropertyValue, ButtonRelief,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/button.out");
/// GTK's activation timeout (250 ms) plus slack, as the probe's spin_ms(400).
const ACTIVATION_WAIT: Duration = Duration::from_millis(400);
/// Destroyed rows under terminal destroy: the button refuses writes and new handlers (GTK's
/// disposed button takes the writes, and handlers connected after dispose still run).
const DESTROYED_ROWS: [(&str, &str); 17] = [
    ("set_label", "Go|[]|[]"),
    ("set_label null", "Go|[]|[]"),
    ("set_use_underline", "false|[]|[]"),
    ("set_use_stock", "false Go|[]|[]"),
    ("set_image", "other|[]|[]"),
    ("set_image null", "null|[]|[]"),
    ("set_image_position", "left|[]|[]"),
    ("set_always_show_image", "false|[]|[]"),
    ("set_relief", "normal|[]|[]"),
    ("set_alignment", "0.500 0.500|[]|[]"),
    ("set_focus_on_click", "true|[]|[]"),
    ("clicked", "-|[]|[]"),
    ("pressed released", "-|[]|[]"),
    ("enter pressed released", "-|[]|[]"),
    ("enter leave", "-|[]|[]"),
    ("activate", "false [] []|[]|[]"),
    ("activate insensitive", "false|[]|[]"),
];

fn relief_nick(relief: ButtonRelief) -> &'static str {
    match relief {
        ButtonRelief::Normal => "normal",
        ButtonRelief::Half => "half",
        ButtonRelief::None => "none",
    }
}

fn position_nick(position: ButtonImagePosition) -> &'static str {
    match position {
        ButtonImagePosition::Left => "left",
        ButtonImagePosition::Right => "right",
        ButtonImagePosition::Top => "top",
        ButtonImagePosition::Bottom => "bottom",
    }
}

fn show(value: Option<ButtonPropertyValue>) -> String {
    use ButtonPropertyValue as V;
    match value {
        Some(V::String(value)) => value,
        Some(V::NullableString(value)) => text(value.as_deref()),
        Some(V::Bool(value)) => flag(value),
        Some(V::Fraction(value)) => format!("{value:.3}"),
        Some(V::Image(value)) => if value.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::ImageWidget(value)) => if value.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::ImagePosition(position)) => position_nick(position).to_owned(),
        Some(V::Relief(relief)) => relief_nick(relief).to_owned(),
        Some(V::ActionTarget(_)) => "target".to_owned(),
        None => "<none>".to_owned(),
    }
}

type Sample = fn(&Image) -> ButtonPropertyValue;

fn properties() -> Vec<(&'static str, Sample)> {
    use ButtonPropertyValue as V;
    vec![
        ("label", |_| V::String("Stop".to_owned())),
        ("use-underline", |_| V::Bool(true)),
        ("use-stock", |_| V::Bool(true)),
        ("image", |image| V::Image(Some(image.clone()))),
        ("image-position", |_| {
            V::ImagePosition(ButtonImagePosition::Top)
        }),
        ("always-show-image", |_| V::Bool(true)),
        ("relief", |_| V::Relief(ButtonRelief::None)),
        ("xalign", |_| V::Fraction(0.25)),
        ("yalign", |_| V::Fraction(0.75)),
    ]
}

fn button() -> Button {
    Button::new("Go")
}

/// Records the six action signals of the button into the log, in emission order.
fn record_signals(button: &Button, log: &Log) {
    let _ = button.connect_clicked({
        let hook = log.hook("clicked");
        move |_| hook()
    });
    for (action, name) in [
        (ButtonAction::Activate, "activate"),
        (ButtonAction::Pressed, "pressed"),
        (ButtonAction::Released, "released"),
        (ButtonAction::Enter, "enter"),
        (ButtonAction::Leave, "leave"),
    ] {
        let hook = log.hook(name);
        let _ = button.connect_action(action, move |_| hook());
    }
}

fn getters(b: &Button) -> String {
    format!(
        "{} {} {} {} {} {} {:.3} {:.3} {}",
        text(b.label_option().as_deref()),
        b.use_underline(),
        b.get_use_stock(),
        if b.get_image().is_some() {
            "object"
        } else {
            "null"
        },
        position_nick(b.image_position()),
        b.always_show_image(),
        b.xalign(),
        b.yalign(),
        relief_nick(b.relief())
    )
}

type Member = fn(&Button, &Scene, &Log, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_label", |b, _, _, _| text(b.label_option().as_deref())),
        ("set_label", |b, _, _, _| {
            let _ = b.set_label("Stop");
            let _ = b.set_label("Stop");
            text(b.label_option().as_deref())
        }),
        ("set_label null", |b, _, _, _| {
            let _ = b.set_label_option(None);
            text(b.label_option().as_deref())
        }),
        ("set_use_underline", |b, _, _, _| {
            let _ = b.set_use_underline(true);
            let _ = b.set_use_underline(true);
            flag(b.use_underline())
        }),
        ("set_use_stock", |b, _, _, _| {
            let _ = b.set_use_stock(true);
            let _ = b.set_use_stock(true);
            format!(
                "{} {}",
                b.get_use_stock(),
                text(b.label_option().as_deref())
            )
        }),
        ("set_image", |b, _, _, _| {
            let image = Image::new();
            let _ = b.set_image(Some(&image));
            let _ = b.set_image(Some(&image));
            let same = b
                .image()
                .is_some_and(|current| same_widget(&current.widget(), &image.widget()));
            if same { "same" } else { "other" }.to_owned()
        }),
        ("set_image null", |b, _, _, _| {
            let _ = b.set_image(None);
            if b.get_image().is_some() {
                "object"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_image_position", |b, _, _, _| {
            let _ = b.set_image_position(ButtonImagePosition::Top);
            let _ = b.set_image_position(ButtonImagePosition::Top);
            position_nick(b.image_position()).to_owned()
        }),
        ("set_always_show_image", |b, _, _, _| {
            let _ = b.set_always_show_image(true);
            let _ = b.set_always_show_image(true);
            flag(b.always_show_image())
        }),
        ("set_relief", |b, _, _, _| {
            let _ = b.set_relief(ButtonRelief::None);
            let _ = b.set_relief(ButtonRelief::None);
            relief_nick(b.relief()).to_owned()
        }),
        ("set_alignment", |b, _, _, _| {
            let _ = b.set_alignment(0.25, 0.75);
            let _ = b.set_alignment(0.25, 0.75);
            format!("{:.3} {:.3}", b.xalign(), b.yalign())
        }),
        ("set_focus_on_click", |b, _, _, _| {
            let _ = b.set_focus_on_click(false);
            let _ = b.set_focus_on_click(false);
            flag(b.focus_on_click())
        }),
        ("get_event_window", |b, _, _, _| {
            if b.get_event_window().is_some() {
                "window"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("getters", |b, _, _, _| getters(b)),
        ("clicked", |b, _, _, _| {
            let _ = b.clicked();
            "-".to_owned()
        }),
        ("pressed released", |b, _, _, _| {
            let _ = b.pressed();
            let _ = b.released();
            "-".to_owned()
        }),
        ("enter pressed released", |b, _, _, _| {
            let _ = b.enter();
            let _ = b.pressed();
            let _ = b.released();
            "-".to_owned()
        }),
        ("enter leave", |b, _, _, _| {
            let _ = b.enter();
            let _ = b.leave();
            "-".to_owned()
        }),
        ("activate", |b, scene, log, _| {
            let activated = b.widget().activate().unwrap_or(false);
            let first = log.take();
            scene.settle_for(ACTIVATION_WAIT);
            format!("{activated} {first} {}", log.take())
        }),
        ("activate insensitive", |b, scene, _, notes| {
            let _ = b.widget().set_sensitive(false);
            notes.take();
            let activated = b.widget().activate().unwrap_or(false);
            scene.settle_for(ACTIVATION_WAIT);
            activated.to_string()
        }),
    ]
}

#[test]
fn button_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("button properties");
        for phase in Phase::ALL {
            for (name, sample) in properties() {
                let button = button();
                let image = Image::new();
                let _placed = scene.place(&OwnedWidget::new(button.clone()), phase);
                let notes = Notes::watch(button.widget());
                let default = show(button.property(name));
                let _ = button.set_property(name, sample(&image));
                let after = show(button.property(name));
                let first = notes.take();
                let _ = button.set_property(name, sample(&image));
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let mut want = table
                    .want(&format!("{}|prop:{name}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed {
                    want = refused(&want);
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let button = button();
                let _placed = scene.place(&OwnedWidget::new(button.clone()), phase);
                let notes = Notes::watch(button.widget());
                let log = Log::default();
                record_signals(&button, &log);
                let result = run(&button, &scene, &log, &notes);
                let got = format!("{result}|{}|{}", notes.take(), log.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    want = destroyed_or(&DESTROYED_ROWS, name, want);
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn button_caption_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "button caption",
        &[
            "get_label",
            "set_label",
            "set_label null",
            "set_use_underline",
            "set_use_stock",
            "getters",
        ],
    );
}

#[test]
fn button_image_and_style_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "button image and style",
        &[
            "set_image",
            "set_image null",
            "set_image_position",
            "set_always_show_image",
            "set_relief",
            "set_alignment",
            "set_focus_on_click",
            "get_event_window",
        ],
    );
}

#[test]
fn button_action_members_emit_like_gtk_in_every_phase() {
    sweep_members(
        "button actions",
        &[
            "clicked",
            "pressed released",
            "enter pressed released",
            "enter leave",
        ],
    );
}

#[test]
fn button_keyboard_activation_clicks_after_the_timeout_like_gtk() {
    sweep_members("button activation", &["activate", "activate insensitive"]);
}

type Boundary = fn(&Button, &Notes) -> String;

fn child_kind(b: &Button) -> String {
    match b.get_child() {
        Some(child) if child.downcast_ref::<hex_toolkit::widget::Label>().is_some() => {
            "GtkLabel".to_owned()
        }
        Some(_) => "GtkAlignment".to_owned(),
        None => "null".to_owned(),
    }
}

fn boundaries() -> Vec<(&'static str, Boundary)> {
    use ButtonPropertyValue as V;
    vec![
        ("set_alignment out of range", |b, _| {
            let _ = b.set_alignment(-1.0, 2.0);
            format!("{:.3} {:.3}", b.xalign(), b.yalign())
        }),
        ("align props out of range", |b, _| {
            let _ = b.set_property("xalign", V::Fraction(2.0));
            let _ = b.set_property("yalign", V::Fraction(-1.0));
            format!("{:.3} {:.3}", b.xalign(), b.yalign())
        }),
        ("set_label empty", |b, _| {
            let _ = b.set_label("");
            format!("'{}' {}", text(b.label_option().as_deref()), child_kind(b))
        }),
        ("set_relief half", |b, _| {
            let _ = b.set_relief(ButtonRelief::Half);
            relief_nick(b.relief()).to_owned()
        }),
        ("set_relief half from none", |b, notes| {
            let _ = b.set_relief(ButtonRelief::None);
            notes.take();
            let _ = b.set_relief(ButtonRelief::Half);
            relief_nick(b.relief()).to_owned()
        }),
        ("use_stock unknown", |b, _| {
            let _ = b.set_label("no-such-stock");
            let _ = b.set_use_stock(true);
            format!("{} {}", text(b.label_option().as_deref()), child_kind(b))
        }),
        ("set_image other", |b, notes| {
            let (one, two) = (Image::new(), Image::new());
            let _ = b.set_image(Some(&one));
            notes.take();
            let _ = b.set_image(Some(&two));
            let second = b
                .image()
                .is_some_and(|image| same_widget(&image.widget(), &two.widget()));
            let kept = one.widget().has_container_parent();
            format!(
                "{} {}",
                if second { "second" } else { "other" },
                if kept { "kept" } else { "released" }
            )
        }),
        ("label child", |b, _| {
            let label = b.caption_label().map(|label| label.text());
            format!("{} {}", child_kind(b), text(label.as_deref()))
        }),
        ("underline child", |b, _| {
            let _ = b.set_label("_Go");
            let _ = b.set_use_underline(true);
            let caption = b.capture_caption();
            format!("{} {}", caption.text, caption.mnemonic_keyval)
        }),
        ("released unpressed", |b, _| {
            let _ = b.released();
            "-".to_owned()
        }),
        ("leave only", |b, _| {
            let _ = b.leave();
            let _ = b.leave();
            "-".to_owned()
        }),
    ]
}

#[test]
fn button_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("button boundaries");
        for (name, run) in boundaries() {
            let button = button();
            let notes = Notes::watch(button.widget());
            let log = Log::default();
            record_signals(&button, &log);
            let result = run(&button, &notes);
            let got = format!("{result}|{}|{}", notes.take(), log.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        sweep.finish();
    });
}

fn constructed(b: &Button) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        text(b.label_option().as_deref()),
        b.use_underline(),
        b.get_use_stock(),
        if b.get_image().is_some() {
            "image"
        } else {
            "null"
        },
        child_kind(b),
        if b.widget().can_focus() {
            "focus"
        } else {
            "nofocus"
        }
    )
}

#[test]
fn button_constructors_build_the_content_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("button constructors");
        let cases: Vec<(&str, Button)> = vec![
            ("new", Button::new_empty()),
            ("new_with_label", Button::new_with_label("Go")),
            ("new_with_label empty", Button::new_with_label("")),
            ("new_with_mnemonic", Button::new_with_mnemonic("_Go")),
            ("new_from_stock", Button::new_from_stock("gtk-ok").unwrap()),
            (
                "new_from_stock unknown",
                Button::new_from_stock("no-such-stock").unwrap(),
            ),
        ];
        for (name, button) in cases {
            sweep.check(
                name,
                "ctor",
                constructed(&button).as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        sweep.finish();
    });
}

fn action_case(
    button: &Button,
    action: ButtonAction,
    scene: &Scene,
) -> crate::gtk_k08_support::SignalCase {
    let (weak, connect_weak) = (button.downgrade(), button.downgrade());
    let trigger_weak = button.downgrade();
    let wait = action == ButtonAction::Activate;
    let context = scene.runtime().context();
    SignalCase {
        widget: button.widget().clone(),
        connect: Box::new(move |hook| {
            let button = connect_weak.upgrade()?;
            button.connect_action(action, move |_| hook()).ok()
        }),
        disconnect: Rc::new(move |id| {
            weak.upgrade()
                .is_some_and(|button| button.disconnect_action(id))
        }),
        trigger: Box::new(move || {
            if let Some(button) = trigger_weak.upgrade() {
                let _ = button.emit_action(action);
            }
            if wait {
                let start = std::time::Instant::now();
                while start.elapsed() < Duration::from_millis(300) {
                    let _ = context.iteration();
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }),
    }
}

#[test]
fn button_signals_dispatch_and_die_with_the_button_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("button signals");
        let actions = [
            ("pressed", ButtonAction::Pressed),
            ("released", ButtonAction::Released),
            ("enter", ButtonAction::Enter),
            ("leave", ButtonAction::Leave),
            ("activate", ButtonAction::Activate),
        ];
        for (name, action) in actions {
            let button = button();
            let _placed = scene.place(&OwnedWidget::new(button.clone()), Phase::Mapped);
            check_signal(
                &mut sweep,
                &table,
                name,
                &action_case(&button, action, &scene),
            );
        }
        let button = button();
        let _placed = scene.place(&OwnedWidget::new(button.clone()), Phase::Mapped);
        let (weak, connect_weak, trigger_weak) =
            (button.downgrade(), button.downgrade(), button.downgrade());
        let case = SignalCase {
            widget: button.widget().clone(),
            connect: Box::new(move |hook| {
                connect_weak
                    .upgrade()?
                    .connect_clicked(move |_| hook())
                    .ok()
            }),
            disconnect: Rc::new(move |id| {
                weak.upgrade()
                    .is_some_and(|button| button.disconnect_clicked(id))
            }),
            trigger: Box::new(move || {
                if let Some(button) = trigger_weak.upgrade() {
                    let _ = button.clicked();
                }
            }),
        };
        check_signal(&mut sweep, &table, "clicked", &case);
        sweep.finish();
    });
}
