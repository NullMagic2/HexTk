//! Module: hex_toolkit.tests.verify_deep.d02.harness
//! Purpose: Share the lifecycle traces, widget builders and Xvfb scene of the d02 batch.
//! Created: 2026-11-17
//! Architecture: trace records every native lifecycle signal of a widget as "label:signal"
//! (realize, map, unmap, unrealize, show, hide, destroy, parent-set, hierarchy-changed,
//! screen-changed, map-event, unmap-event, notify::visible) into one NameLog, so tests assert
//! GTK's exact emission order across a tree. Stage opens the xvfb-run display through gtk_init
//! on a fresh runtime; toplevels created there realize natively and settle with bounded pumps.

use crate::fixture::{NameLog, bind_text_services, open_runtime_display};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::Container;
use hex_toolkit::context::EventRuntime;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{
    Button, WidgetEventKind, WidgetLifecycleKind, WidgetNativeLifecycleKind,
    WidgetParentLifecycleKind, WidgetState,
};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::time::{Duration, Instant};

/// Upper bound of one settle loop or native round trip.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(5);
/// After the expected change, events that must not arrive get this long to show up.
pub const QUIET_PERIOD: Duration = Duration::from_millis(200);
const PUMP_STEP: Duration = Duration::from_millis(3);
const PROGRAM_NAME: &str = "verify_deep";

const NATIVE_KINDS: [(WidgetNativeLifecycleKind, &str); 4] = [
    (WidgetNativeLifecycleKind::Realize, "realize"),
    (WidgetNativeLifecycleKind::Map, "map"),
    (WidgetNativeLifecycleKind::Unmap, "unmap"),
    (WidgetNativeLifecycleKind::Unrealize, "unrealize"),
];

const PARENT_KINDS: [(WidgetParentLifecycleKind, &str); 3] = [
    (WidgetParentLifecycleKind::ParentSet, "parent-set"),
    (
        WidgetParentLifecycleKind::HierarchyChanged,
        "hierarchy-changed",
    ),
    (WidgetParentLifecycleKind::ScreenChanged, "screen-changed"),
];

const EVENT_KINDS: [(WidgetEventKind, &str); 2] = [
    (WidgetEventKind::Map, "map-event"),
    (WidgetEventKind::Unmap, "unmap-event"),
];

/// The GTK signal name of a show, hide, destroy or grab-focus emission.
pub fn lifecycle_name(kind: WidgetLifecycleKind) -> &'static str {
    match kind {
        WidgetLifecycleKind::Show => "show",
        WidgetLifecycleKind::Hide => "hide",
        WidgetLifecycleKind::Destroy => "destroy",
        WidgetLifecycleKind::GrabFocus => "grab-focus",
    }
}

/// Records every lifecycle signal of a widget as "label:signal" in emission order.
pub fn trace(widget: &WidgetState, label: &str, log: &NameLog) {
    for (kind, name) in NATIVE_KINDS {
        let (sink, entry) = (log.clone(), format!("{label}:{name}"));
        widget
            .connect_native_lifecycle(kind, false, move |_| sink.push(&entry))
            .unwrap();
    }
    for (kind, name) in PARENT_KINDS {
        let (sink, entry) = (log.clone(), format!("{label}:{name}"));
        widget
            .connect_parent_lifecycle(kind, false, move |_| sink.push(&entry))
            .unwrap();
    }
    for (kind, name) in EVENT_KINDS {
        let (sink, entry) = (log.clone(), format!("{label}:{name}"));
        widget
            .connect_specific_event(kind, move |_| {
                sink.push(&entry);
                false
            })
            .unwrap();
    }
    let (sink, name) = (log.clone(), label.to_owned());
    widget
        .connect_lifecycle(move |event| {
            sink.push(&format!("{name}:{}", lifecycle_name(event.kind)));
        })
        .unwrap();
    let (sink, entry) = (log.clone(), format!("{label}:notify::visible"));
    widget.connect_notify(Some("visible"), move |_| sink.push(&entry));
}

struct ThreadWake(std::thread::Thread);

impl std::task::Wake for ThreadWake {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls a future on this thread without any main context, parking between wakes; the
/// display worker completes native requests. Panics after the settle deadline.
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let waker = std::task::Waker::from(std::sync::Arc::new(ThreadWake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + SETTLE_DEADLINE;
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        let now = Instant::now();
        assert!(now < deadline, "native operation timed out");
        std::thread::park_timeout(deadline - now);
    }
}

/// The recorded entries whose signal part is one of the listed names.
pub fn only(log: &NameLog, signals: &[&str]) -> Vec<String> {
    log.names()
        .into_iter()
        .filter(|entry| {
            entry
                .split_once(':')
                .is_some_and(|(_, signal)| signals.contains(&signal))
        })
        .collect()
}

/// Expected trace entries from "label:signal" literals.
pub fn entries(expected: &[&str]) -> Vec<String> {
    expected.iter().map(|entry| (*entry).to_owned()).collect()
}

/// A vertical GtkContainer named after its label.
pub fn container(name: &str) -> Container {
    let container = Container::new(BoxOrientation::Vertical);
    container.widget().set_name(Some(name)).unwrap();
    container
}

pub fn button(name: &str) -> Button {
    let button = Button::new(name);
    button.widget().set_name(Some(name)).unwrap();
    button
}

pub fn event_box(name: &str) -> EventBox {
    let event_box = EventBox::new();
    event_box.widget().set_name(Some(name)).unwrap();
    event_box
}

/// A shown container "outer" holding a shown container "inner" holding a shown button "leaf",
/// each traced into the log under its name.
pub struct Nest {
    pub outer: Container,
    pub inner: Container,
    pub leaf: Button,
}

impl Nest {
    pub fn new(log: &NameLog) -> Self {
        let (outer, inner, leaf) = (container("outer"), container("inner"), button("leaf"));
        inner.add(&OwnedWidget::new(leaf.clone())).unwrap();
        outer.add(&OwnedWidget::new(inner.clone())).unwrap();
        for widget in [outer.widget(), inner.widget(), leaf.widget().clone()] {
            widget.show().unwrap();
            trace(&widget, &widget.get_name(), log);
        }
        Self { outer, inner, leaf }
    }

    pub fn owned(&self) -> OwnedWidget {
        OwnedWidget::new(self.outer.clone())
    }

    pub fn widgets(&self) -> [WidgetState; 3] {
        [
            self.outer.widget(),
            self.inner.widget(),
            self.leaf.widget().clone(),
        ]
    }
}

/// The xvfb-run display opened through gtk_init; toplevels made here realize natively.
pub struct Stage {
    pub runtime: ApplicationRuntime,
    _init: GtkInitialization,
}

impl Stage {
    pub fn open() -> Self {
        let (runtime, init) = open_runtime_display(PROGRAM_NAME);
        Self {
            runtime,
            _init: init,
        }
    }

    /// A hidden toplevel named after its label with the fixture text services.
    pub fn window(&self, name: &str) -> Window {
        let window = Window::with_environment(&self.runtime.window_environment()).unwrap();
        window.widget().set_name(Some(name)).unwrap();
        bind_text_services(&window.widget());
        window
    }

    pub fn events(&self) -> EventRuntime {
        self.runtime.event_runtime().expect("gtk_init binds events")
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

    /// Iterates the runtime context for the whole period, letting late events arrive.
    pub fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
    }

    /// Blocks on one native future of this display, bounded by the settle deadline.
    pub fn wait<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.runtime
            .context()
            .wait_future(future, SETTLE_DEADLINE)
            .expect("native operation finishes")
    }
}
