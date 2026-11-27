//! Module: hex_toolkit.tests.verify_smoke.fixture
//! Purpose: Share the offscreen host, notify recorders and Xvfb toplevel fixture of smoke tests.
//! Created: 2026-11-13
//! Architecture: Smoke batches put widgets in an OffscreenWindow to realize, map, unmap and
//! destroy them without a display; toplevels that need a native window open the xvfb-run DISPLAY
//! as the window environment's native services. NameLog records notify names from any signal.

use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::font::Font;
use hex_toolkit::font_chooser::{FontFace, FontMap};
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::text_run::TextShapingConfig;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{LabelRenderServices, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use hex_toolkit::{
    EventRuntime, GdkNativeDisplay, GdkNativeDisplayManager, MainContext, Window,
    WindowEnvironment, WindowNativeServices,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Upper bound for opening the display and for one settle loop.
pub const NATIVE_TIMEOUT: Duration = Duration::from_secs(5);
const PUMP_STEP: Duration = Duration::from_millis(5);
/// A system face registered under the CSS initial family, so every default font resolves to it.
const FIXTURE_FONT_PATH: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const FIXTURE_FONT_FAMILY: &str = "Sans";
const FIXTURE_FACE_NAME: &str = "Book";
const LATIN_SCRIPT: [u8; 4] = *b"Latn";
/// Debug widget trees of dialogs can exceed the 2 MiB default test stack.
const SCENARIO_STACK_BYTES: usize = 8 * 1024 * 1024;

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

/// The fixture face alone as a font map, for text services and font choosers.
pub fn fixture_font_map() -> FontMap {
    let bytes = std::fs::read(FIXTURE_FONT_PATH).expect("fixture font is readable");
    let font = Font::from_bytes(bytes.into()).expect("fixture font parses");
    let description = TextFontDescription {
        family: Some(FIXTURE_FONT_FAMILY.to_owned()),
        ..TextFontDescription::default()
    };
    let face = FontFace::new(Arc::new(font), description, FIXTURE_FACE_NAME).unwrap();
    FontMap::new(vec![face])
}

/// Explicit font services on a toplevel, inherited by every text widget below it.
pub fn bind_text_services(toplevel: &WidgetState) {
    toplevel
        .set_font_map(Some(&fixture_font_map()))
        .expect("toplevel takes a font map");
    let shaping = TextShapingConfig::new(LATIN_SCRIPT);
    toplevel
        .set_text_render_services(Some(Rc::new(LabelRenderServices::new(shaping))))
        .expect("toplevel takes text services");
}

/// Tags the expected widget with a unique name (gtk_widget_set_name) and reports whether the
/// candidate carries it; the toolkit exposes no public pointer identity for widget states.
pub fn same_widget(candidate: &WidgetState, expected: &WidgetState) -> bool {
    static NEXT_TAG: AtomicU64 = AtomicU64::new(0);
    let tag = NEXT_TAG.fetch_add(1, Ordering::Relaxed);
    let name = format!("smoke-identity-{tag}");
    expected.set_name(Some(&name)).expect("widget takes a name");
    &*candidate.get_name() == name.as_str()
}

/// Ordered notification names from any signal; clones share one log.
#[derive(Clone, Default)]
pub struct NameLog(Rc<RefCell<Vec<String>>>);

impl NameLog {
    pub fn push(&self, name: &str) {
        self.0.borrow_mut().push(name.to_owned());
    }

    pub fn count(&self, name: &str) -> usize {
        self.0.borrow().iter().filter(|seen| *seen == name).count()
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    /// The recorded names in emission order.
    pub fn names(&self) -> Vec<String> {
        self.0.borrow().clone()
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// Records every notify::name of a widget.
    pub fn watch_widget(widget: &WidgetState) -> Self {
        let log = Self::default();
        let sink = log.clone();
        widget.connect_notify(None, move |event| sink.push(event.name));
        log
    }
}

/// An offscreen toplevel that takes one child through show, realize, map, unmap and destroy.
pub struct OffscreenHost {
    host: OffscreenWindow,
}

impl OffscreenHost {
    /// The host carries the fixture font services, so text widgets measure and draw.
    pub fn new() -> Self {
        let host = OffscreenWindow::new().expect("offscreen window");
        bind_text_services(&host.widget());
        Self { host }
    }

    /// Shows the child inside the host and asserts it is realized and mapped.
    pub fn map(&self, child: &OwnedWidget) {
        let widget = child.widget_state();
        self.host.set_child(Some(child)).expect("host takes child");
        widget.show().expect("child shows");
        self.host.render().expect("host shows and renders");
        assert!(self.host.is_realized(), "offscreen host realizes");
        assert!(widget.get_realized(), "child realizes in the host");
        assert!(widget.get_mapped(), "child maps in the host");
    }

    /// Hides the host (unmapping the child), destroys the child and then the host.
    pub fn unmap_and_destroy(&self, child: &OwnedWidget) {
        let widget = child.widget_state();
        self.host.widget().hide().expect("host hides");
        assert!(!widget.get_mapped(), "child unmaps with the host");
        widget.destroy();
        assert!(widget.is_destroyed(), "child is destroyed");
        assert!(
            self.host.child().is_none(),
            "destroyed child leaves the host"
        );
        self.host.widget().destroy();
        assert!(!self.host.is_realized(), "destroyed host unrealizes");
    }

    /// The whole lifecycle of one widget in a fresh host.
    pub fn cycle(child: &OwnedWidget) {
        let host = Self::new();
        host.map(child);
        host.unmap_and_destroy(child);
    }
}

/// Opens the xvfb-run display through gtk_init_check on a fresh application runtime; the
/// initialization keeps the runtime's display services bound while it lives.
pub fn open_runtime_display(program: &str) -> (ApplicationRuntime, GtkInitialization) {
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let mut arguments = vec![program.to_owned()];
    let opened = runtime
        .context()
        .wait_future(init.init_check(&mut arguments), NATIVE_TIMEOUT)
        .expect("gtk_init_check finishes");
    assert!(opened, "Xvfb display must open");
    (runtime, init)
}

/// Owns the opened Xvfb display and its manager for the whole test, so windows keep their
/// screen; windows created in the environment realize natively.
pub struct NativeFixture {
    _manager: GdkNativeDisplayManager,
    _display: GdkNativeDisplay,
    pub context: MainContext,
    pub environment: WindowEnvironment,
}

impl NativeFixture {
    pub fn open() -> Self {
        let manager = GdkNativeDisplayManager::new();
        let context = MainContext::new();
        let name = std::env::var("DISPLAY").expect("xvfb-run sets DISPLAY");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let display = context
            .wait_future(
                manager.open_display(&name, cookie, NATIVE_TIMEOUT),
                NATIVE_TIMEOUT,
            )
            .expect("display opening finishes")
            .expect("Xvfb display opens");
        let environment = WindowEnvironment::new();
        environment.set_native_services(Some(WindowNativeServices {
            displays: manager.clone(),
            events: EventRuntime::new(context.clone()),
        }));
        Self {
            _manager: manager,
            _display: display,
            context,
            environment,
        }
    }

    pub fn display(&self) -> &GdkNativeDisplay {
        &self._display
    }

    pub fn manager(&self) -> &GdkNativeDisplayManager {
        &self._manager
    }

    pub fn window(&self) -> Window {
        Window::with_environment(&self.environment).expect("window joins environment")
    }

    pub fn pump_until(&self, condition: impl FnMut() -> bool) -> bool {
        pump_until(&self.context, condition)
    }

    pub fn cycle_toplevel(&self, widget: &WidgetState) {
        cycle_toplevel(&self.context, widget);
    }
}

/// gtk_window_present of the mapped toplevel, once (show alone never activates, gtk-k06); it
/// returns at once, so it runs as a context task, never cut short, bounded by the caller's wait.
pub fn presented_active(context: &MainContext, window: &Window, presented: &Cell<bool>) -> bool {
    if !presented.get() && window.widget().get_mapped() {
        if let Some(adapter) = window.native_adapter() {
            presented.set(true);
            context.spawn_local(async move {
                let _ = adapter.present().await;
            });
        }
    }
    window.is_active()
}

/// Iterates the context until the condition holds; false when the timeout passes first.
pub fn pump_until(context: &MainContext, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_TIMEOUT;
    loop {
        let _ = context.iteration();
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(PUMP_STEP);
    }
}

/// Shows a native toplevel, waits for its map, then hides and destroys it.
pub fn cycle_toplevel(context: &MainContext, widget: &WidgetState) {
    widget.show().expect("toplevel shows");
    assert!(pump_until(context, || widget.get_mapped()), "toplevel maps");
    assert!(widget.get_realized(), "toplevel realizes");
    widget.hide().expect("toplevel hides");
    assert!(
        pump_until(context, || !widget.get_mapped()),
        "toplevel unmaps"
    );
    widget.destroy();
    assert!(widget.is_destroyed(), "toplevel is destroyed");
}
