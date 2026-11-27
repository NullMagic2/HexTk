//! Module: hex_toolkit.tests.verify_hex.h05.support
//! Purpose: Share the text batch's event log, reference font facts and Xvfb text scene.
//! Created: 2026-11-18
//! Architecture: Log records ordered names from any callback. DejaVu Sans is the fixed face for
//! exact geometry; its table values below were read by an independent raw sfnt reader, not by
//! the crate. Scene opens the xvfb-run display through gtk_init, shows one toplevel holding the
//! caller's widgets with explicit font services, and sends real XTEST keys through xdotool;
//! input arrives only by iterating the runtime context, and every wait is bounded.

use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::font::Font;
use hex_toolkit::font_chooser::{FontFace, FontMap};
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::text_run::TextShapingConfig;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::vector_path::PathPoint;
use hex_toolkit::widget::{LabelRenderServices, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::X11FocusTime;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEJAVU_PATH: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
/// DejaVu Sans head/hhea/maxp/post values and glyph facts (independent sfnt reader).
pub const DEJAVU_UNITS_PER_EM: u16 = 2048;
pub const DEJAVU_ASCENT: i16 = 1901;
pub const DEJAVU_DESCENT: i16 = -483;
pub const DEJAVU_GLYPH_COUNT: u16 = 6253;
pub const DEJAVU_UNDERLINE_POSITION: i16 = -40;
pub const DEJAVU_UNDERLINE_THICKNESS: i16 = 90;
pub const GLYPH_SPACE: u16 = 3;
pub const GLYPH_A: u16 = 36;
pub const GLYPH_T: u16 = 55;
pub const GLYPH_V: u16 = 57;
pub const GLYPH_LOWER_A: u16 = 68;
pub const GLYPH_LOWER_L: u16 = 79;
pub const GLYPH_ELLIPSIS: u16 = 2825;
pub const ADVANCE_SPACE: f64 = 651.0;
pub const ADVANCE_A: f64 = 1401.0;
pub const ADVANCE_T: f64 = 1251.0;
pub const ADVANCE_V: f64 = 1401.0;
pub const ADVANCE_LOWER_A: f64 = 1255.0;
pub const ADVANCE_LOWER_L: f64 = 569.0;
pub const ADVANCE_ELLIPSIS: f64 = 2048.0;
/// The 'l' outline is one rectangle: x 193..377, y 0..1556 font units.
pub const LOWER_L_INK: [f64; 4] = [193.0, 0.0, 377.0, 1556.0];
/// Legacy kern format-0 pairs: A-V and V-A -131, T-a -339.
pub const KERN_A_V: f64 = -131.0;
pub const KERN_T_LOWER_A: f64 = -339.0;
/// A font size of 64 makes one font unit exactly 1/32 logical unit.
pub const EXACT_SIZE: f64 = 64.0;
pub const EXACT_SCALE: f64 = EXACT_SIZE / DEJAVU_UNITS_PER_EM as f64;

/// Upper bound of one settle loop or native round trip.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(5);
/// After the expected input, events that must not arrive get this long to show up.
pub const QUIET_PERIOD: Duration = Duration::from_millis(200);
/// X core modifier bits of held keyboard modifiers with the xdotool key that sets each: Shift,
/// Control, Mod1 (Alt) and Mod4 (Super). Lock and NumLock latch and are left alone.
const HELD_MODIFIER_KEYS: [(u32, &str); 4] = [
    (1, "shift"),
    (1 << 2, "ctrl"),
    (1 << 3, "alt"),
    (1 << 6, "super"),
];
const PUMP_STEP: Duration = Duration::from_millis(3);
const PROGRAM_NAME: &str = "verify_hex_h05";
const FIXTURE_FAMILY: &str = "Sans";
const FIXTURE_FACE: &str = "Book";
const LATIN_SCRIPT: [u8; 4] = *b"Latn";
/// Widget trees of toplevels can exceed the 2 MiB default test stack.
const SCENARIO_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Ordered callback names; clones share one log.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, name: impl Into<String>) {
        self.0.borrow_mut().push(name.into());
    }

    pub fn names(&self) -> Vec<String> {
        self.0.borrow().clone()
    }

    /// The recorded names, then cleared.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.borrow().iter().any(|seen| seen == name)
    }
}

pub fn dejavu() -> Arc<Font> {
    let bytes = std::fs::read(DEJAVU_PATH).expect("DejaVu Sans is installed");
    Arc::new(Font::from_bytes(bytes.into()).expect("DejaVu Sans parses"))
}

pub fn dejavu_bytes() -> Vec<u8> {
    std::fs::read(DEJAVU_PATH).expect("DejaVu Sans is installed")
}

pub fn point(x: f64, y: f64) -> PathPoint {
    PathPoint::new(x, y).unwrap()
}

/// Logical units of a font-unit value at EXACT_SIZE.
pub fn exact(units: f64) -> f64 {
    units * EXACT_SCALE
}

/// Runs a scenario on a thread with a larger stack and propagates its panic.
pub fn on_scenario_stack(scenario: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(SCENARIO_STACK_BYTES)
        .spawn(scenario)
        .expect("spawn scenario thread");
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

/// DejaVu Sans alone as a font map under the CSS initial family.
pub fn font_map() -> FontMap {
    let description = TextFontDescription {
        family: Some(FIXTURE_FAMILY.to_owned()),
        ..TextFontDescription::default()
    };
    let face = FontFace::new(dejavu(), description, FIXTURE_FACE).unwrap();
    FontMap::new(vec![face])
}

/// Explicit font services on a toplevel, inherited by every text widget below it.
pub fn bind_text_services(toplevel: &WidgetState) {
    toplevel
        .set_font_map(Some(&font_map()))
        .expect("toplevel takes a font map");
    let shaping = TextShapingConfig::new(LATIN_SCRIPT);
    toplevel
        .set_text_render_services(Some(Rc::new(LabelRenderServices::new(shaping))))
        .expect("toplevel takes text services");
}

/// Runs xdotool (XTEST) against the xvfb-run display and asserts it succeeded.
pub fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// A shown, active, focused toplevel on Xvfb; dropping the scene destroys the toplevel.
pub struct Scene {
    pub runtime: ApplicationRuntime,
    _init: GtkInitialization,
    pub window: Window,
}

impl Scene {
    pub fn open(content: &OwnedWidget) -> Self {
        let runtime = ApplicationRuntime::default();
        let init = GtkInitialization::new(&runtime);
        let mut arguments = vec![PROGRAM_NAME.to_owned()];
        let opened = runtime
            .context()
            .wait_future(init.init_check(&mut arguments), SETTLE_DEADLINE)
            .expect("gtk_init_check finishes");
        assert!(opened, "Xvfb display must open");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        let toplevel = window.widget();
        bind_text_services(&toplevel);
        window.set_child(Some(content)).unwrap();
        toplevel.show_all().unwrap();
        let presented = std::cell::Cell::new(false);
        let scene = Self {
            runtime,
            _init: init,
            window,
        };
        assert!(
            scene.settle_until(|| toplevel.get_mapped()
                && presented_active(&scene.runtime.context(), &scene.window, &presented)),
            "toplevel maps and activates"
        );
        scene.focus_native();
        scene
    }

    pub fn toplevel(&self) -> WidgetState {
        self.window.widget()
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

    pub fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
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

    /// Focuses a widget inside the toplevel and waits until it reports focus.
    pub fn focus(&self, widget: &WidgetState) {
        assert!(widget.grab_focus().unwrap(), "widget takes focus");
        assert!(self.settle_until(|| widget.has_focus()), "focus settles");
    }

    /// Runs one xdotool key or type command with held keyboard modifiers lifted around it;
    /// held pointer buttons stay down (xdotool --clearmodifiers lifts them too).
    fn xtest_keys(&self, arguments: &[&str]) {
        let native = self.toplevel().get_window().expect("native window");
        let pointer = self
            .toplevel()
            .get_display()
            .unwrap()
            .native_display()
            .expect("native display")
            .get_default_seat()
            .expect("default seat")
            .get_pointer()
            .expect("master pointer");
        let state = self
            .runtime
            .context()
            .wait_future(pointer.query_state(&native), SETTLE_DEADLINE)
            .expect("pointer query finishes")
            .expect("pointer query succeeds");
        let held: Vec<&str> = HELD_MODIFIER_KEYS
            .iter()
            .filter(|(mask, _)| state.modifiers & mask != 0)
            .map(|(_, key)| *key)
            .collect();
        for key in &held {
            xdotool(&["keyup", key]);
        }
        xdotool(arguments);
        for key in held.iter().rev() {
            xdotool(&["keydown", key]);
        }
    }

    /// One key chord through XTEST, then settling until the condition holds.
    pub fn key_until(&self, chord: &str, condition: impl FnMut() -> bool) -> bool {
        self.xtest_keys(&["key", chord]);
        self.settle_until(condition)
    }

    /// One key chord through XTEST, then a quiet settle so its effects have landed.
    pub fn key(&self, chord: &str) {
        self.xtest_keys(&["key", chord]);
        self.settle_for(QUIET_PERIOD);
    }

    /// Types literal text through XTEST and settles until the condition holds.
    pub fn type_until(&self, text: &str, condition: impl FnMut() -> bool) -> bool {
        self.xtest_keys(&["type", "--delay", "5", text]);
        self.settle_until(condition)
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// gtk_window_present of the mapped toplevel, once: GTK focuses a presented shown window
/// directly without a window manager, while a show alone never activates (gtk-k06 Step 0).
fn presented_active(
    context: &hex_toolkit::context::MainContext,
    window: &Window,
    presented: &std::cell::Cell<bool>,
) -> bool {
    if !presented.get() && window.widget().get_mapped() {
        if let Some(adapter) = window.native_adapter() {
            presented.set(true);
            let _ = context.wait_future(adapter.present(), SETTLE_DEADLINE);
        }
    }
    window.is_active()
}
