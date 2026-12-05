//! Module: hex_toolkit.tests.verify_gtk.fk.testclick
//! Purpose: gtk_test_widget_click, gtk_test_widget_send_key and gtk_test_spin_button_click on
//! mapped and hidden widgets against GTK 3.24 with core device events.
//! Created: 2026-12-04
//! Architecture: GTK's helpers send core events with XSendEvent, read only by GDK's core device
//! manager (V/probes/fake-gtk/testclick.c under GDK_CORE_DEVICE_EVENTS=1: probes/testclick-*.out;
//! under XI2 nothing arrives). The twin opens a private Xvfb with gdk_disable_multidevice
//! (FakeSession::open_core). Press coordinates follow the theme and are not compared. GTK hangs
//! for an unrealized widget and crashes for a destroyed one; HexTk returns false there.

use crate::fakes::{FakeSession, FakeX};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::context::EventRuntime;
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_event::GdkEventType;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::toolkit_init::test_spin_button_click;
use hex_toolkit::widget::{Button, WidgetEventKind, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_inspection::{widget_click, widget_send_key};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::window_group::{WindowEnvironment, WindowNativeServices};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAPPED: &str = include_str!("probes/testclick-mapped.out");
const HIDDEN: &str = include_str!("probes/testclick-hidden.out");
const KEY_A: u32 = 0x61;
const KEY_B: u32 = 0x42;
const KEY_VOID_SYMBOL: u32 = 0xff_ffff;
const SHIFT_MASK: u32 = 1;
const EVENT_SETTLE: Duration = Duration::from_millis(200);
const STEP: Duration = Duration::from_millis(2);
/// The state bits the probe prints (modifiers without button masks).
const STATE_BITS: u32 = 0xff0f;

struct CoreScene {
    environment: WindowEnvironment,
    events: EventRuntime,
    session: FakeSession,
    _fake: FakeX,
}

impl CoreScene {
    fn start() -> Self {
        let fake = FakeX::plain();
        let session = FakeSession::open_core(&fake);
        let environment = WindowEnvironment::new();
        let events = EventRuntime::new(session.context.clone());
        environment.set_native_services(Some(WindowNativeServices {
            displays: session.manager.clone(),
            events: events.clone(),
        }));
        Self {
            environment,
            events,
            session,
            _fake: fake,
        }
    }

    fn pump_for(&self, period: Duration) {
        let deadline = Instant::now() + period;
        loop {
            while let Ok(Some(event)) = self.session.run(self.session.manager.event_get()) {
                let _ = self.events.main_do_event(&event);
            }
            let _ = self.session.context.iteration();
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(STEP);
        }
    }
}

impl Drop for CoreScene {
    fn drop(&mut self) {
        for window in self.environment.list_toplevels() {
            window.widget().destroy();
        }
        self.session.display.close();
    }
}

struct Ui {
    window: Window,
    button: Button,
    entry: Entry,
    spin: SpinButton,
}

#[derive(Default)]
struct Counts {
    clicks: Cell<u32>,
    presses: Cell<u32>,
    releases: Cell<u32>,
    keys: Cell<u32>,
}

fn build(scene: &CoreScene, log: &Rc<RefCell<Vec<String>>>, counts: &Rc<Counts>) -> Ui {
    let window = Window::with_environment(&scene.environment).unwrap();
    window.set_default_size(300, 200).unwrap();
    let column = WidgetBox::new(BoxOrientation::Vertical, 4);
    let button = Button::new_with_label("Press");
    let entry = Entry::new("").unwrap();
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.set_value(2.0).unwrap();
    let sink = counts.clone();
    button
        .connect_clicked(move |_| sink.clicks.set(sink.clicks.get() + 1))
        .unwrap();
    for (kind, word) in [
        (WidgetEventKind::ButtonPress, "press"),
        (WidgetEventKind::ButtonRelease, "release"),
    ] {
        let (log, sink) = (log.clone(), counts.clone());
        button
            .widget()
            .connect_specific_event(kind, move |event| {
                let event = &event.event;
                let state = event.get_state().unwrap_or(0) & STATE_BITS;
                let button = event.get_button().unwrap_or(0);
                let tail = if word == "press" { " x y" } else { "" };
                log.borrow_mut().push(format!(
                    "event {word} button={button} state=0x{state:x}{tail} send={}",
                    u8::from(event.send_event())
                ));
                let counter = if word == "press" {
                    &sink.presses
                } else {
                    &sink.releases
                };
                counter.set(counter.get() + 1);
                false
            })
            .unwrap();
    }
    for kind in [WidgetEventKind::KeyPress, WidgetEventKind::KeyRelease] {
        let (log, sink) = (log.clone(), counts.clone());
        entry
            .widget()
            .connect_specific_event(kind, move |event| {
                let event = &event.event;
                let word = if event.get_event_type() == GdkEventType::KeyPress {
                    "press"
                } else {
                    "release"
                };
                log.borrow_mut().push(format!(
                    "event key {word} keyval=0x{:x} state=0x{:x} send={}",
                    event.get_keyval().unwrap_or(0),
                    event.get_state().unwrap_or(0) & STATE_BITS,
                    u8::from(event.send_event())
                ));
                sink.keys.set(sink.keys.get() + 1);
                false
            })
            .unwrap();
    }
    column.add(OwnedWidget::new(button.clone())).unwrap();
    column.add(OwnedWidget::new(entry.clone())).unwrap();
    column.add(OwnedWidget::new(spin.clone())).unwrap();
    window.set_child(Some(&OwnedWidget::new(column))).unwrap();
    Ui {
        window,
        button,
        entry,
        spin,
    }
}

fn show(scene: &CoreScene, ui: &Ui) {
    for widget in [
        ui.button.widget().clone(),
        ui.entry.widget(),
        ui.spin.widget(),
    ] {
        widget.show().unwrap();
    }
    ui.window.widget().show_all().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ui.spin.widget().get_mapped() {
        assert!(Instant::now() < deadline, "the window maps");
        scene.pump_for(Duration::from_millis(10));
    }
    scene.pump_for(Duration::from_millis(300));
}

fn click(scene: &CoreScene, widget: &WidgetState, button: u32, modifiers: u32) -> i32 {
    let ok = scene
        .session
        .run(widget_click(widget, button, modifiers))
        .unwrap_or(false);
    scene.pump_for(EVENT_SETTLE);
    i32::from(ok)
}

fn key(scene: &CoreScene, widget: &WidgetState, keyval: u32, modifiers: u32) -> i32 {
    let ok = scene
        .session
        .run(widget_send_key(widget, keyval, modifiers))
        .unwrap_or(false);
    scene.pump_for(EVENT_SETTLE);
    i32::from(ok)
}

fn spin_click(scene: &CoreScene, spin: &SpinButton, button: u32, up: bool) -> i32 {
    let ok = scene.session.run(test_spin_button_click(spin, button, up));
    scene.pump_for(EVENT_SETTLE);
    i32::from(ok)
}

/// testclick.c rows(): every helper with the probe's arguments, printed as the probe does.
fn rows(scene: &CoreScene, ui: &Ui, phase: &str, log: &Rc<RefCell<Vec<String>>>, counts: &Counts) {
    let reset = |counts: &Counts| {
        counts.clicks.set(0);
        counts.presses.set(0);
        counts.releases.set(0);
        counts.keys.set(0);
    };
    let button = ui.button.widget().clone();
    for (button_number, modifiers, label) in [
        (1, 0, "widget_click 1"),
        (3, SHIFT_MASK, "widget_click 3 shift"),
        (0, 0, "widget_click 0"),
    ] {
        reset(counts);
        let ok = click(scene, &button, button_number, modifiers);
        log.borrow_mut().push(format!(
            "{phase} {label}|ret={ok} clicked={} press={} release={}",
            counts.clicks.get(),
            counts.presses.get(),
            counts.releases.get()
        ));
    }
    let entry = ui.entry.widget();
    if entry.get_mapped() {
        let _ = entry.grab_focus();
    }
    let _ = ui.entry.set_text("");
    for (keyval, modifiers, label) in [
        (KEY_A, 0, "send_key a"),
        (KEY_B, SHIFT_MASK, "send_key shift B"),
        (KEY_VOID_SYMBOL, 0, "send_key voidsymbol"),
    ] {
        reset(counts);
        let ok = key(scene, &entry, keyval, modifiers);
        log.borrow_mut().push(format!(
            "{phase} {label}|ret={ok} keys={} text={}",
            counts.keys.get(),
            ui.entry.get_text().unwrap_or_default()
        ));
    }
    ui.spin.set_value(2.0).unwrap();
    for (button_number, up, label) in [
        (1, true, "spin_click 1 up"),
        (1, false, "spin_click 1 down"),
        (3, true, "spin_click 3 up"),
    ] {
        let ok = spin_click(scene, &ui.spin, button_number, up);
        log.borrow_mut().push(format!(
            "{phase} {label}|ret={ok} value={}",
            ui.spin.value()
        ));
    }
    ui.spin.set_value(10.0).unwrap();
    let ok = spin_click(scene, &ui.spin, 1, true);
    log.borrow_mut().push(format!(
        "{phase} spin_click at upper|ret={ok} value={}",
        ui.spin.value()
    ));
}

/// Probe lines without the press coordinates (theme-dependent) and the mode line.
fn expected(table: &str) -> Vec<String> {
    table
        .lines()
        .filter(|line| !line.starts_with("core|"))
        .map(|line| match line.split_once(" x=") {
            Some((head, rest)) => {
                let send = rest.split_once(" send=").map_or("", |(_, send)| send);
                format!("{head} x y send={send}")
            }
            None => line.to_owned(),
        })
        .collect()
}

#[test]
fn test_helpers_click_type_and_spin_mapped_and_hidden_widgets_like_gtk() {
    let scene = CoreScene::start();
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let counts = Rc::new(Counts::default());

    let mapped = build(&scene, &log, &counts);
    show(&scene, &mapped);
    rows(&scene, &mapped, "mapped", &log, &counts);
    let got_mapped = log.take();
    mapped.window.widget().destroy();
    scene.pump_for(Duration::from_millis(100));

    let hidden = build(&scene, &log, &counts);
    show(&scene, &hidden);
    for widget in [
        hidden.button.widget().clone(),
        hidden.entry.widget(),
        hidden.spin.widget(),
    ] {
        widget.hide().unwrap();
    }
    scene.pump_for(EVENT_SETTLE);
    rows(&scene, &hidden, "hidden", &log, &counts);
    let got_hidden = log.take();

    // GTK hangs (unrealized) or crashes (destroyed) here; HexTk sends nothing.
    let unrealized = build(&scene, &log, &counts);
    let unrealized_button = unrealized.button.widget().clone();
    assert_eq!(click(&scene, &unrealized_button, 1, 0), 0);
    assert_eq!(key(&scene, &unrealized.entry.widget(), KEY_A, 0), 0);
    assert_eq!(spin_click(&scene, &unrealized.spin, 1, true), 0);
    hidden.window.widget().destroy();
    scene.pump_for(Duration::from_millis(100));
    let destroyed = hidden.button.widget().clone();
    assert_eq!(click(&scene, &destroyed, 1, 0), 0);
    assert_eq!(spin_click(&scene, &hidden.spin, 1, true), 0);
    assert_eq!(counts.clicks.get(), 0);
    assert!(
        log.take().is_empty(),
        "no events reach unrealized or destroyed widgets"
    );

    assert_eq!(got_mapped, expected(MAPPED), "mapped widgets");
    assert_eq!(got_hidden, expected(HIDDEN), "hidden widgets");
}
