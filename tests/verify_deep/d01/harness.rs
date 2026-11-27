//! Module: hex_toolkit.tests.verify_deep.d01.harness
//! Purpose: Share the Xvfb scene, XTEST input and emission traces of the d01 input batch.
//! Created: 2026-11-17
//! Architecture: A scene opens the xvfb-run display through gtk_init on a fresh runtime, shows
//! one toplevel Window holding the caller's widgets and waits for map, activation and the
//! natural allocation. xdotool drives XTEST input that arrives only by iterating the runtime
//! context, so every event takes GDK's real path. Plain context iterations also run the
//! runtime's default-loop timeouts (gestures, tooltips), as gtk_main_iteration does; the scene
//! binds no loop of its own. Traces record "label:stage".

use crate::fixture::{NameLog, bind_text_services, open_runtime_display, presented_active};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::context::EventRuntime;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_device::{GdkDevice, GdkDeviceWindow, GdkSeat};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkEventWindow};
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{WidgetEventKind, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::X11FocusTime;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Upper bound of one settle loop or native round trip.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(5);
/// After the expected input, events that must not arrive get this long to show up.
pub const QUIET_PERIOD: Duration = Duration::from_millis(250);
const PUMP_STEP: Duration = Duration::from_millis(3);
const PROGRAM_NAME: &str = "verify_deep";
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
pub const PRIMARY_BUTTON: u32 = 1;
pub const SECONDARY_BUTTON: u32 = 3;
/// X11 core buttons 4 and 5 are the wheel's up and down steps.
const WHEEL_UP_BUTTON: u32 = 4;
const WHEEL_DOWN_BUTTON: u32 = 5;
/// X core modifier bits of held keyboard modifiers with the xdotool key that sets each: Shift,
/// Control, Mod1 (Alt) and Mod4 (Super). Lock and NumLock latch and are left alone.
const HELD_MODIFIER_KEYS: [(u32, &str); 4] = [
    (1, "shift"),
    (1 << 2, "ctrl"),
    (1 << 3, "alt"),
    (1 << 6, "super"),
];

/// Runs xdotool (XTEST) against the xvfb-run display and asserts it succeeded.
pub fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// An EventBox with a widget name and a fixed size request, so it is hit-testable alone.
pub fn named_event_box(name: &str, width: i32, height: i32) -> EventBox {
    let event_box = EventBox::new();
    let widget = event_box.widget();
    widget.set_name(Some(name)).unwrap();
    widget.set_size_request(width, height).unwrap();
    event_box
}

/// A shown, active and allocated toplevel; dropping the scene destroys the toplevel.
pub struct Scene {
    pub runtime: ApplicationRuntime,
    _init: GtkInitialization,
    pub window: Window,
}

impl Scene {
    /// Shows the content in a fresh toplevel named "window"; event masks must be set before.
    pub fn open(content: &OwnedWidget) -> Self {
        let (runtime, init) = open_runtime_display(PROGRAM_NAME);
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        let toplevel = window.widget();
        toplevel.set_name(Some("window")).unwrap();
        bind_text_services(&toplevel);
        window.set_child(Some(content)).unwrap();
        toplevel.show_all().unwrap();
        let presented = Cell::new(false);
        let scene = Self {
            runtime,
            _init: init,
            window,
        };
        assert!(
            scene.settle_until(|| toplevel.get_mapped()
                && presented_active(&scene.runtime.context(), &scene.window, &presented)),
            "toplevel maps and presentation activates it"
        );
        assert!(
            scene.settle_until(|| {
                let (_, natural) = toplevel.get_preferred_size().unwrap();
                let allocation = toplevel.allocation();
                (allocation.width, allocation.height) == (natural.width, natural.height)
            }),
            "toplevel allocation {:?}",
            toplevel.allocation()
        );
        scene
    }

    pub fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    pub fn events(&self) -> EventRuntime {
        self.runtime.event_runtime().expect("gtk_init binds events")
    }

    /// The default seat of the scene's display.
    pub fn seat(&self) -> GdkSeat {
        self.toplevel()
            .get_display()
            .unwrap()
            .native_display()
            .expect("native display")
            .get_default_seat()
            .expect("default seat")
    }

    /// The master pointer of the default seat.
    pub fn pointer(&self) -> GdkDevice {
        self.seat().get_pointer().expect("master pointer")
    }

    /// The GDK event window identity of a widget's own native window, as GDK stamps events
    /// for it, with the seat's master devices as defaults.
    pub fn event_window(&self, widget: &WidgetState) -> GdkEventWindow {
        let native = widget.get_window().expect("realized widget");
        let window = GdkDeviceWindow::new(
            &native.get_display(),
            u64::from(native.native_window().id()),
        )
        .unwrap();
        let (screen, _, _) = self.pointer().get_position().unwrap();
        GdkEventWindow::new(
            window,
            screen,
            Some(self.pointer()),
            self.seat().get_keyboard(),
            0,
        )
        .unwrap()
    }

    /// Iterates the runtime context until the condition holds; false after the deadline.
    pub fn settle_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let start = Instant::now();
        while start.elapsed() < SETTLE_DEADLINE {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
        condition()
    }

    /// Iterates the runtime context for the whole period, letting late input arrive.
    pub fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
    }

    /// The point at (x, y) of a widget's allocation in toplevel window coordinates.
    pub fn point_in(&self, widget: &WidgetState, x: i32, y: i32) -> (i32, i32) {
        widget
            .translate_coordinates(&self.toplevel(), x, y)
            .unwrap()
            .expect("widget is inside the toplevel")
    }

    pub fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        self.point_in(
            widget,
            allocation.width / CENTER_DIVISOR,
            allocation.height / CENTER_DIVISOR,
        )
    }

    fn native_id(&self) -> String {
        let native = self.toplevel().get_window().expect("native window");
        native.native_window().id().to_string()
    }

    /// Warps the pointer to a toplevel point; the server reports motion and crossings.
    pub fn move_to(&self, point: (i32, i32)) {
        let window = self.native_id();
        let (x, y) = (point.0.to_string(), point.1.to_string());
        xdotool(&["mousemove", "--window", &window, &x, &y]);
    }

    pub fn press_at(&self, point: (i32, i32), button: u32) {
        self.move_to(point);
        xdotool(&["mousedown", &button.to_string()]);
    }

    pub fn release(&self, button: u32) {
        xdotool(&["mouseup", &button.to_string()]);
    }

    pub fn click_at(&self, point: (i32, i32), button: u32) {
        self.move_to(point);
        xdotool(&["click", &button.to_string()]);
    }

    pub fn click(&self, widget: &WidgetState) {
        self.click_at(self.center_of(widget), PRIMARY_BUTTON);
    }

    /// One wheel step over a toplevel point.
    pub fn scroll_at(&self, point: (i32, i32), up: bool) {
        let button = if up {
            WHEEL_UP_BUTTON
        } else {
            WHEEL_DOWN_BUTTON
        };
        self.click_at(point, button);
    }

    /// One key chord through XTEST to the X focus window. Held keyboard modifiers are lifted
    /// around it; held pointer buttons stay down (xdotool --clearmodifiers lifts them too).
    pub fn key(&self, chord: &str) {
        let held = self.held_modifier_keys();
        for key in &held {
            xdotool(&["keyup", key]);
        }
        xdotool(&["key", chord]);
        for key in held.iter().rev() {
            xdotool(&["keydown", key]);
        }
    }

    /// The xdotool names of the keyboard modifiers the X server reports held.
    fn held_modifier_keys(&self) -> Vec<&'static str> {
        let native = self.toplevel().get_window().expect("native window");
        let state = self
            .runtime
            .context()
            .wait_future(self.pointer().query_state(&native), SETTLE_DEADLINE)
            .expect("pointer query finishes")
            .expect("pointer query succeeds");
        HELD_MODIFIER_KEYS
            .iter()
            .filter(|(mask, _)| state.modifiers & mask != 0)
            .map(|(_, key)| *key)
            .collect()
    }

    /// Gives the native toplevel the X input focus and waits for toplevel focus.
    pub fn focus_native(&self) {
        let native = self.toplevel().get_window().expect("native window");
        self.runtime
            .context()
            .wait_future(native.focus(X11FocusTime::current_time()), SETTLE_DEADLINE)
            .expect("focus request finishes")
            .expect("focus request succeeds");
        assert!(
            self.settle_until(|| self.window.has_toplevel_focus()),
            "toplevel gains focus"
        );
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// The widget event signal that carries an event type, with the GTK signal name.
pub fn event_kind(event: &GdkEvent) -> Option<(WidgetEventKind, &'static str)> {
    use GdkEventType as T;
    use WidgetEventKind as K;
    Some(match event.get_event_type() {
        T::ButtonPress | T::DoubleButtonPress | T::TripleButtonPress => {
            (K::ButtonPress, "button-press-event")
        }
        T::ButtonRelease => (K::ButtonRelease, "button-release-event"),
        T::MotionNotify => (K::Motion, "motion-notify-event"),
        T::Scroll => (K::Scroll, "scroll-event"),
        T::KeyPress => (K::KeyPress, "key-press-event"),
        T::KeyRelease => (K::KeyRelease, "key-release-event"),
        T::EnterNotify => (K::Enter, "enter-notify-event"),
        T::LeaveNotify => (K::Leave, "leave-notify-event"),
        T::GrabBroken => (K::GrabBroken, "grab-broken-event"),
        T::FocusChange => match event.payload() {
            GdkEventPayload::Focus { in_: true } => (K::FocusIn, "focus-in-event"),
            _ => (K::FocusOut, "focus-out-event"),
        },
        _ => return None,
    })
}

/// The GTK signal name of a widget event kind.
pub fn signal_name(kind: WidgetEventKind) -> &'static str {
    use WidgetEventKind as K;
    match kind {
        K::ButtonPress => "button-press-event",
        K::ButtonRelease => "button-release-event",
        K::Motion => "motion-notify-event",
        K::Scroll => "scroll-event",
        K::KeyPress => "key-press-event",
        K::KeyRelease => "key-release-event",
        K::Enter => "enter-notify-event",
        K::Leave => "leave-notify-event",
        K::FocusIn => "focus-in-event",
        K::FocusOut => "focus-out-event",
        K::GrabBroken => "grab-broken-event",
        _ => "other-event",
    }
}

/// Records the four stages of each listed event kind on a widget as "label:event",
/// "label:<signal>", "label:<signal>-after" and "label:event-after"; no handler stops anything.
pub fn trace_stages(widget: &WidgetState, label: &str, kinds: &[WidgetEventKind], log: &NameLog) {
    let watched = kinds.to_vec();
    let sink = log.clone();
    let name = label.to_owned();
    widget
        .connect_event(move |event| {
            if event_kind(&event.event).is_some_and(|(kind, _)| watched.contains(&kind)) {
                sink.push(&format!("{name}:event"));
            }
            false
        })
        .unwrap();
    for &kind in kinds {
        let sink = log.clone();
        let name = label.to_owned();
        widget
            .connect_specific_event(kind, move |_| {
                sink.push(&format!("{name}:{}", signal_name(kind)));
                false
            })
            .unwrap();
        let sink = log.clone();
        let name = label.to_owned();
        widget
            .connect_specific_event_after(kind, move |_| {
                sink.push(&format!("{name}:{}-after", signal_name(kind)));
                false
            })
            .unwrap();
    }
    let watched = kinds.to_vec();
    let sink = log.clone();
    let name = label.to_owned();
    widget
        .connect_event_after(move |event| {
            if event_kind(&event.event).is_some_and(|(kind, _)| watched.contains(&kind)) {
                sink.push(&format!("{name}:event-after"));
            }
        })
        .unwrap();
}

/// Records "label:<signal>" for each event of the kinds a widget's specific signals see.
pub fn trace_signal(widget: &WidgetState, label: &str, kinds: &[WidgetEventKind], log: &NameLog) {
    for &kind in kinds {
        let sink = log.clone();
        let name = label.to_owned();
        widget
            .connect_specific_event(kind, move |_| {
                sink.push(&format!("{name}:{}", signal_name(kind)));
                false
            })
            .unwrap();
    }
}

/// The four stages of one kind on one widget, in GTK order, as trace_stages names them.
pub fn stages(label: &str, kind: WidgetEventKind) -> Vec<String> {
    let signal = signal_name(kind);
    vec![
        format!("{label}:event"),
        format!("{label}:{signal}"),
        format!("{label}:{signal}-after"),
        format!("{label}:event-after"),
    ]
}

/// The trace entries whose stage names the given signal.
pub fn only(log: &NameLog, signal: &str) -> Vec<String> {
    log.names()
        .into_iter()
        .filter(|name| name.split(':').nth(1) == Some(signal))
        .collect()
}
