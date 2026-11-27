//! Module: hex_toolkit.tests.verify_v09_entry.clicks
//! Purpose: Verify that pointer clicks on a shown Window reach the widget owning the event window.
//! Created: 2026-11-13
//! Architecture: A per-test runtime opens Xvfb through GtkInitialization and shows a vertical Box
//! with a Button, an EventBox holding a Label and a plain Label. xdotool presses and releases
//! through XTEST; events arrive only by iterating the runtime context, and each is routed to the
//! user data of its native window, as gtk_main_do_event does, then propagates normally.

use super::v09_layout::bind_text_services;
use super::*;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{GdkEventPoint, GdkEventType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{Button, Label, WeakWidgetState, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const COLUMN_SPACING: i16 = 4;
const BUTTON_LABEL: &str = "press";
const BUTTON_NAME: &str = "v09-click-button";
const BOXED_LABEL: &str = "boxed label";
const PLAIN_LABEL: &str = "plain label";
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
/// After the expected events, input that must not arrive gets this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);

/// One button event seen by a widget's event signal: its type, its coordinates in the event
/// window and whether the widget owns that window (GTK's event target).
#[derive(Clone, Copy, Debug)]
struct SeenEvent {
    kind: GdkEventType,
    point: GdkEventPoint,
    target: bool,
}

/// Records the button presses and releases a widget's event signal sees, never stopping them;
/// dropping the log disconnects it.
struct EventLog {
    widget: WidgetState,
    handler: HandlerId,
    seen: Rc<RefCell<Vec<SeenEvent>>>,
}

impl EventLog {
    fn attach(widget: &WidgetState) -> Self {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let record = seen.clone();
        let handler = widget
            .connect_event(move |event| {
                let kind = event.event.get_event_type();
                if matches!(
                    kind,
                    GdkEventType::ButtonPress | GdkEventType::ButtonRelease
                ) {
                    record.borrow_mut().push(SeenEvent {
                        kind,
                        point: event.event.get_coords().expect("button coordinates"),
                        target: event.target,
                    });
                }
                false
            })
            .unwrap();
        Self {
            widget: widget.clone(),
            handler,
            seen,
        }
    }

    fn seen(&self) -> Vec<SeenEvent> {
        self.seen.borrow().clone()
    }

    fn kinds(&self) -> Vec<GdkEventType> {
        self.seen.borrow().iter().map(|event| event.kind).collect()
    }

    fn released(&self) -> bool {
        self.kinds().contains(&GdkEventType::ButtonRelease)
    }
}

impl Drop for EventLog {
    fn drop(&mut self) {
        self.widget.disconnect_event(self.handler);
    }
}

/// A shown, active toplevel holding a Button, an EventBox with a Label and a plain Label.
struct ClickWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    button: Button,
    event_box: EventBox,
    boxed: Label,
    plain: Label,
}

impl ClickWindow {
    fn open() -> Self {
        let (runtime, init) = open_display();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window);
        let column = WidgetBox::new(BoxOrientation::Vertical, COLUMN_SPACING);
        let button = Button::new(BUTTON_LABEL);
        button.widget().set_name(Some(BUTTON_NAME)).unwrap();
        let event_box = EventBox::new();
        let boxed = Label::new(BOXED_LABEL);
        event_box.add(&OwnedWidget::new(boxed.clone())).unwrap();
        let plain = Label::new(PLAIN_LABEL);
        column.add(OwnedWidget::new(button.clone())).unwrap();
        column.add(OwnedWidget::new(event_box.clone())).unwrap();
        column.add(OwnedWidget::new(plain.clone())).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        for widget in [
            button.widget().clone(),
            boxed.widget().clone(),
            event_box.widget(),
            plain.widget().clone(),
            column.widget().clone(),
            window.widget(),
        ] {
            widget.show().unwrap();
        }
        let fixture = Self {
            runtime,
            _init: init,
            window,
            button,
            event_box,
            boxed,
            plain,
        };
        let toplevel = fixture.toplevel();
        let (context, presented) = (fixture.runtime.context(), std::cell::Cell::new(false));
        assert!(
            fixture
                .settle_until(|| toplevel.get_mapped()
                    && presented_active(&context, &fixture.window, &presented)),
            "toplevel maps and presentation activates it"
        );
        assert!(
            fixture.settle_until(|| {
                let (_, natural) = toplevel.get_preferred_size().unwrap();
                let allocation = toplevel.allocation();
                (allocation.width, allocation.height) == (natural.width, natural.height)
            }),
            "toplevel allocation {:?}",
            toplevel.allocation()
        );
        fixture
    }

    fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    fn settle_until(&self, condition: impl FnMut() -> bool) -> bool {
        settle_until(&self.runtime, condition)
    }

    /// Iterates the runtime context for the whole period, letting late input arrive.
    fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(settle_until(&self.runtime, || start.elapsed() >= period));
    }

    /// The widget's center in toplevel window coordinates.
    fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        widget
            .translate_coordinates(
                &self.toplevel(),
                allocation.width / CENTER_DIVISOR,
                allocation.height / CENTER_DIVISOR,
            )
            .unwrap()
            .expect("widget is inside the toplevel")
    }

    fn native_id(&self) -> String {
        let native = self.toplevel().get_window().expect("native window");
        native.native_window().id().to_string()
    }

    /// Presses button 1 at one toplevel point and releases it at another through XTEST.
    fn press_and_release(&self, press: (i32, i32), release: (i32, i32)) {
        let window = self.native_id();
        let (press_x, press_y) = (press.0.to_string(), press.1.to_string());
        let (release_x, release_y) = (release.0.to_string(), release.1.to_string());
        xdotool(&[
            "mousemove",
            "--window",
            &window,
            &press_x,
            &press_y,
            "mousedown",
            "1",
            "mousemove",
            "--window",
            &window,
            &release_x,
            &release_y,
            "mouseup",
            "1",
        ]);
    }

    fn click_at(&self, point: (i32, i32)) {
        self.press_and_release(point, point);
    }

    /// Counts clicked emissions of the Button.
    fn count_clicks(&self) -> Rc<Cell<u32>> {
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        self.button
            .connect_clicked(move |_| count.set(count.get() + 1))
            .unwrap();
        clicks
    }
}

impl Drop for ClickWindow {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

fn window_owner_name(window: &hex_toolkit::gdk_window::GdkWindow) -> Option<String> {
    let owner = window
        .get_user_data()?
        .downcast::<WeakWidgetState>()
        .ok()?
        .upgrade()?;
    Some(owner.get_name().to_string())
}

#[test]
fn click_on_a_button_emits_clicked_exactly_once() {
    on_scenario_stack(|| {
        let fixture = ClickWindow::open();
        let event_window = fixture.button.get_event_window().expect("event window");
        assert_eq!(
            window_owner_name(&event_window).as_deref(),
            Some(BUTTON_NAME)
        );
        let clicks = fixture.count_clicks();
        let log = EventLog::attach(fixture.button.widget());
        fixture.click_at(fixture.center_of(fixture.button.widget()));
        assert!(
            fixture.settle_until(|| clicks.get() == 1),
            "button events {:?}",
            log.seen()
        );
        fixture.settle_for(QUIET_PERIOD);
        assert_eq!(clicks.get(), 1);
        assert_eq!(
            log.kinds(),
            [GdkEventType::ButtonPress, GdkEventType::ButtonRelease]
        );
        assert!(
            log.seen().iter().all(|event| event.target),
            "the button owns its event window: {:?}",
            log.seen()
        );
    });
}

#[test]
fn press_on_a_button_and_release_outside_does_not_click() {
    on_scenario_stack(|| {
        let fixture = ClickWindow::open();
        let clicks = fixture.count_clicks();
        let log = EventLog::attach(fixture.button.widget());
        let inside = fixture.center_of(fixture.button.widget());
        let outside = fixture.center_of(fixture.plain.widget());
        fixture.press_and_release(inside, outside);
        assert!(
            fixture.settle_until(|| log.released()),
            "button events {:?}",
            log.seen()
        );
        fixture.settle_for(QUIET_PERIOD);
        assert_eq!(clicks.get(), 0, "a release outside the button is no click");
        // The implicit grab keeps the release on the button's event window, below the button.
        let release = log.seen()[1];
        assert_eq!(release.kind, GdkEventType::ButtonRelease);
        assert!(release.target);
        let height = fixture.button.widget().allocation().height;
        assert!(release.point.y > f64::from(height), "release {release:?}");
        // The aborted press leaves no state behind: the next full click emits once.
        fixture.click_at(inside);
        assert!(fixture.settle_until(|| clicks.get() == 1));
        fixture.settle_for(QUIET_PERIOD);
        assert_eq!(clicks.get(), 1);
    });
}

#[test]
fn clicks_on_windowless_labels_reach_the_widget_owning_the_window() {
    on_scenario_stack(|| {
        let fixture = ClickWindow::open();
        let box_log = EventLog::attach(&fixture.event_box.widget());
        let boxed_log = EventLog::attach(fixture.boxed.widget());
        let plain_log = EventLog::attach(fixture.plain.widget());
        let toplevel_log = EventLog::attach(&fixture.toplevel());
        // The EventBox window is the event window; unhandled, the press bubbles to the toplevel.
        let (x, y) = fixture.center_of(fixture.boxed.widget());
        fixture.click_at((x, y));
        assert!(
            fixture.settle_until(|| box_log.released() && toplevel_log.released()),
            "event box {:?}, toplevel {:?}",
            box_log.seen(),
            toplevel_log.seen()
        );
        let press = box_log.seen()[0];
        assert_eq!(press.kind, GdkEventType::ButtonPress);
        assert!(press.target, "the event box owns its window");
        let bounds = fixture.event_box.widget().allocation();
        assert_eq!(
            (press.point.x, press.point.y),
            (f64::from(x - bounds.x), f64::from(y - bounds.y))
        );
        assert!(toplevel_log.seen().iter().all(|event| !event.target));
        // A label on the toplevel's own window: the toplevel is the event widget.
        let (x, y) = fixture.center_of(fixture.plain.widget());
        fixture.click_at((x, y));
        let on_toplevel = || {
            toplevel_log
                .seen()
                .iter()
                .any(|event| event.target && event.kind == GdkEventType::ButtonRelease)
        };
        assert!(
            fixture.settle_until(on_toplevel),
            "toplevel {:?}",
            toplevel_log.seen()
        );
        let press = toplevel_log
            .seen()
            .into_iter()
            .find(|event| event.target && event.kind == GdkEventType::ButtonPress)
            .expect("a press on the toplevel window");
        assert_eq!((press.point.x, press.point.y), (f64::from(x), f64::from(y)));
        assert!(boxed_log.seen().is_empty(), "{:?}", boxed_log.seen());
        assert!(plain_log.seen().is_empty(), "{:?}", plain_log.seen());
    });
}
