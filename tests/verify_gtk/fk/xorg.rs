//! Module: hex_toolkit.tests.verify_gtk.fk.xorg
//! Purpose: Host HexTk windows on the sandboxed dummy Xorg of the Gdk fake kit.
//! Created: 2026-12-04
//! Architecture: XorgScene starts FakeXorg (dummy video, inputtest devices, no /dev) with the
//! devices a test needs, opens a FakeSession on it and binds a WindowEnvironment to that
//! display; each pump hands the translated events to the runtime's main_do_event (as
//! k02/wm.rs). Windows are undecorated 640x480 toplevels at the origin with a drawing area
//! child, as the GTK probes under V/probes/fake-gtk/ (xorg-wrap.sh) place theirs. Drop destroys
//! the toplevels and closes the display before the server stops.

use crate::fakes::{FakeSession, FakeXorg, FakeXorgDevice, InputTest};
use hex_toolkit::context::EventRuntime;
use hex_toolkit::drawing_area::DrawingArea;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::window_group::{WindowEnvironment, WindowNativeServices};
use std::time::{Duration, Instant};

const SCREEN_WIDTH: i32 = 640;
const SCREEN_HEIGHT: i32 = 480;
const PUMP_STEP: Duration = Duration::from_millis(2);
/// Upper bound for a window to map on the fake server.
const MAP_WAIT: Duration = Duration::from_secs(5);

pub struct XorgScene {
    /// Pointer, button and scroll events seen by pump_for (type, source device, handled).
    pub trace: std::cell::RefCell<Vec<String>>,
    pub environment: WindowEnvironment,
    pub events: EventRuntime,
    pub session: FakeSession,
    pub xorg: FakeXorg,
}

impl XorgScene {
    pub fn start(devices: &[FakeXorgDevice]) -> Self {
        let xorg = FakeXorg::start_with(devices);
        let session = FakeSession::open_name(&xorg.name());
        let environment = WindowEnvironment::new();
        let events = EventRuntime::new(session.context.clone());
        environment.set_native_services(Some(WindowNativeServices {
            displays: session.manager.clone(),
            events: events.clone(),
        }));
        Self {
            trace: std::cell::RefCell::default(),
            environment,
            events,
            session,
            xorg,
        }
    }

    /// A shown, mapped, undecorated toplevel covering the screen with a drawing area child;
    /// configure runs on the area before anything is shown (as the probes add controllers).
    pub fn window(&self, configure: impl FnOnce(&Window, &DrawingArea)) -> (Window, DrawingArea) {
        let window = Window::with_environment(&self.environment).expect("the window joins");
        window.request_decorated(false).unwrap();
        window
            .set_default_size(SCREEN_WIDTH, SCREEN_HEIGHT)
            .unwrap();
        let area = DrawingArea::new();
        window
            .set_child(Some(&OwnedWidget::new(area.clone())))
            .unwrap();
        configure(&window, &area);
        area.widget().show().unwrap();
        window.widget().show().unwrap();
        let deadline = Instant::now() + MAP_WAIT;
        while !area.widget().get_mapped() {
            assert!(
                Instant::now() < deadline,
                "the window maps on the fake Xorg"
            );
            self.pump_for(Duration::from_millis(10));
        }
        self.pump_for(Duration::from_millis(100));
        (window, area)
    }

    /// gtk_main_do_event for every translated event, for the whole period.
    pub fn pump_for(&self, period: Duration) {
        let deadline = Instant::now() + period;
        loop {
            while let Ok(Some(event)) = self.session.run(self.session.manager.event_get()) {
                let handled = self.events.main_do_event(&event);
                self.note(&event, &handled);
            }
            let _ = self.session.context.iteration();
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(PUMP_STEP);
        }
    }

    fn note<E: std::fmt::Debug>(
        &self,
        event: &hex_toolkit::gdk_event::GdkEvent,
        handled: &Result<bool, E>,
    ) {
        use hex_toolkit::gdk_event::GdkEventType as T;
        let kind = event.get_event_type();
        if matches!(
            kind,
            T::MotionNotify | T::ButtonPress | T::ButtonRelease | T::Scroll
        ) {
            let source = event
                .get_source_device()
                .map(|device| device.get_name())
                .unwrap_or_default();
            self.trace
                .borrow_mut()
                .push(format!("{kind:?} {source} {handled:?}"));
        }
    }

    /// The native masks and geometry of the window and its area, for failure messages.
    pub fn diagnose(&self, window: &Window, area: &DrawingArea) -> String {
        let mut text = String::new();
        for (name, widget) in [("toplevel", window.widget()), ("area", area.widget())] {
            let Some(native) = widget.get_window() else {
                text.push_str(&format!("{name}: no window\n"));
                continue;
            };
            let geometry = self.session.run(native.get_geometry());
            let position = self.session.run(native.get_position());
            let x11 = self.session.run(native.get_native_events());
            text.push_str(&format!(
                "{name}: id {:x} events {:?} native {:?} geometry {:?} position {:?}\n",
                native.native_window().id(),
                native.get_events(),
                x11,
                geometry,
                position
            ));
        }
        text
    }

    /// Distinct trace lines with their counts, for failure messages.
    pub fn trace_summary(&self) -> String {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for line in self.trace.borrow().iter() {
            match counts.iter_mut().find(|(known, _)| known == line) {
                Some((_, count)) => *count += 1,
                None => counts.push((line.clone(), 1)),
            }
        }
        counts
            .iter()
            .map(|(line, count)| format!("{count}x {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn device<T>(&self, device: FakeXorgDevice, action: impl FnOnce(&mut InputTest) -> T) -> T {
        self.xorg.with_device(device, action)
    }
}

impl Drop for XorgScene {
    fn drop(&mut self) {
        for window in self.environment.list_toplevels() {
            window.widget().destroy();
        }
        self.session.display.close();
    }
}
