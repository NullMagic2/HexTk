//! Module: hex_toolkit.tests.verify_smoke.fixes.visibility
//! Purpose: Regression tests for the visibility group: show, hide, set_child_visible and
//! show_all map or unmap a child of a mapped parent before returning; translate_coordinates
//! walks window positions (scroll and border offsets) and refuses unrealized widgets; a Stack
//! orders child-notify, map/unmap and visible-child notifications as GTK does.
//! Created: 2026-11-17
//! Architecture: Xvfb scenarios change visibility inside a presented toplevel and check mapped
//! flags at once, native windows, requests and XTEST clicks (xdotool); translations are compared
//! with window origins queried from the X server and with clicks; offscreen scenarios repeat the
//! visibility and Stack checks on a raster host.

use crate::fixes::{Request, owner_name, press_counter, xdotool};
use crate::fixture::{
    NATIVE_TIMEOUT, bind_text_services, on_scenario_stack, open_runtime_display, presented_active,
};
use hex_toolkit::Window;
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::Entry;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::fixed::LayoutCanvas;
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::stack::Stack;
use hex_toolkit::text_view::{TextView, TextViewWindowType};
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::{
    Button, Label, WidgetNativeLifecycleKind, WidgetParentLifecycleKind, WidgetState,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window::OffscreenWindow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SUBJECT_NAME: &str = "visibility-subject";
const FILLER_TEXT: &str = "filler";
const WINDOW_SIZE: (i32, i32) = (480, 400);
const COLUMN_SPACING: i16 = 6;
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
/// After the expected events, input that must not arrive gets this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
const PUMP_STEP: Duration = Duration::from_millis(5);
/// ScrolledWindow and Viewport: a view smaller than its content, spacers around the Button.
const VIEW_SIZE: (i32, i32) = (200, 100);
const SPACER_SIZE: (i32, i32) = (800, 300);
const VIEW_SCROLL: (f64, f64) = (100.0, 250.0);
/// Layout: a canvas larger than its view, the Button placed far from the origin.
const LAYOUT_VIEW: (i32, i32) = (200, 120);
const LAYOUT_EXTENT: (u32, u32) = (1000, 600);
const LAYOUT_PLACE: (i32, i32) = (250, 300);
const LAYOUT_SCROLL: (f64, f64) = (200.0, 260.0);
/// TextView: left and top border windows push the text window holding the child.
const TEXT_VIEW_SIZE: (i32, i32) = (260, 160);
const TEXT_BORDER_LEFT: i32 = 40;
const TEXT_BORDER_TOP: i32 = 24;
const TEXT_CHILD_PLACE: (i32, i32) = (30, 20);
/// gtk_stack_add of a first page to a mapped Stack: set_parent realizes the child-invisible page,
/// position child-notify, then the selection maps it before the visible-child notifies.
const FIRST_PAGE_ORDER: [&str; 6] = [
    "parent-set:a",
    "realize:a",
    "child-notify::position:a",
    "map:a",
    "notify::visible-child",
    "notify::visible-child-name",
];
const SECOND_PAGE_ORDER: [&str; 3] = ["parent-set:b", "realize:b", "child-notify::position:b"];
/// Switch without animation: the new page maps, both notifies run, then the transition ends
/// and the outgoing page is made child-invisible (unmapped).
const SWITCH_ORDER: [&str; 4] = [
    "map:b",
    "notify::visible-child",
    "notify::visible-child-name",
    "unmap:a",
];
/// Hiding the selected page unmaps it in gtk_widget_hide, then notify::visible selects page a.
const HIDE_SELECTED_ORDER: [&str; 4] = [
    "unmap:b",
    "map:a",
    "notify::visible-child",
    "notify::visible-child-name",
];

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn vertical_box() -> WidgetBox {
    let column = WidgetBox::new(BoxOrientation::Vertical, COLUMN_SPACING);
    column.widget().show().unwrap();
    column
}

fn filled_box() -> WidgetBox {
    let column = vertical_box();
    column.add(shown(Label::new(FILLER_TEXT))).unwrap();
    column
}

fn shown_button(caption: &str) -> Button {
    let button = Button::new(caption);
    button.widget().show_all().unwrap();
    button
}

/// Ordered map and unmap emissions of one widget.
fn mapping_log(widget: &WidgetState) -> Rc<RefCell<Vec<&'static str>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    for (kind, name) in [
        (WidgetNativeLifecycleKind::Map, "map"),
        (WidgetNativeLifecycleKind::Unmap, "unmap"),
    ] {
        let sink = log.clone();
        widget
            .connect_native_lifecycle(kind, false, move |_| sink.borrow_mut().push(name))
            .unwrap();
    }
    log
}

fn take_log<T>(log: &Rc<RefCell<Vec<T>>>) -> Vec<T> {
    std::mem::take(&mut *log.borrow_mut())
}

/// A shown, active Xvfb toplevel holding a source Box.
struct VisibilityWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    source: WidgetBox,
}

impl VisibilityWindow {
    fn open() -> Self {
        let (runtime, init) = open_runtime_display("verify_smoke_fix_visibility");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        let source = filled_box();
        window
            .set_child(Some(&OwnedWidget::new(source.clone())))
            .unwrap();
        Self {
            runtime,
            _init: init,
            window,
            source,
        }
    }

    fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    fn settle_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let deadline = Instant::now() + NATIVE_TIMEOUT;
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
        condition()
    }

    fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
    }

    /// Shows the toplevel and waits until the widget is mapped, allocated and the window active.
    fn present(&self, widget: &WidgetState) {
        self.toplevel().show().unwrap();
        let (context, presented) = (self.runtime.context(), Cell::new(false));
        assert!(
            self.settle_until(|| widget.get_mapped()
                && widget.allocation().width > 1
                && presented_active(&context, &self.window, &presented)),
            "the widget maps in the presented toplevel"
        );
    }

    /// Every live window below the toplevel window owned by the subject.
    fn owned_windows(&self) -> Vec<GdkWindow> {
        let context = self.runtime.context();
        let mut pending = vec![self.toplevel().get_window().expect("native toplevel")];
        let mut owned = Vec::new();
        while let Some(window) = pending.pop() {
            let children = context
                .wait_future(window.get_children(), NATIVE_TIMEOUT)
                .expect("children query finishes")
                .expect("children of a live window");
            for child in children {
                if owner_name(&child).as_deref() == Some(SUBJECT_NAME) {
                    owned.push(child.clone());
                }
                pending.push(child);
            }
        }
        owned
    }

    fn windows_viewable(&self, viewable: bool) -> bool {
        let windows = self.owned_windows();
        !windows.is_empty()
            && windows
                .iter()
                .all(|window| window.is_logically_viewable().unwrap_or(false) == viewable)
    }

    fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        widget
            .translate_coordinates(
                &self.toplevel(),
                allocation.width / CENTER_DIVISOR,
                allocation.height / CENTER_DIVISOR,
            )
            .unwrap()
            .expect("the widget shares the realized toplevel")
    }

    fn origin(&self, window: &GdkWindow) -> (f64, f64) {
        let origin = self
            .runtime
            .context()
            .wait_future(window.get_origin(), NATIVE_TIMEOUT)
            .expect("origin query finishes")
            .expect("origin of a live window");
        (origin.x, origin.y)
    }

    /// The widget's allocation center in toplevel window coordinates according to the X server:
    /// its window's root origin minus the toplevel's, plus the allocation of a windowless widget.
    fn server_center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let toplevel = self.origin(&self.toplevel().get_window().expect("native toplevel"));
        let window = widget.get_window().expect("realized widget window");
        let own = self.origin(&window);
        let allocation = widget.allocation();
        let (mut x, mut y) = (own.0 - toplevel.0, own.1 - toplevel.1);
        if !widget.get_has_window() {
            x += f64::from(allocation.x);
            y += f64::from(allocation.y);
        }
        (
            x as i32 + allocation.width / CENTER_DIVISOR,
            y as i32 + allocation.height / CENTER_DIVISOR,
        )
    }

    fn click_at(&self, point: (i32, i32)) {
        let window = self.toplevel().get_window().expect("native toplevel");
        let id = window.native_window().id().to_string();
        let (x, y) = (point.0.to_string(), point.1.to_string());
        xdotool(&[
            "mousemove",
            "--window",
            &id,
            &x,
            &y,
            "mousedown",
            "1",
            "mouseup",
            "1",
        ]);
    }

    /// Clicks the point and checks the widget then counts exactly the expected presses.
    fn assert_presses_after_click(
        &self,
        point: (i32, i32),
        presses: &std::cell::Cell<u32>,
        expected: u32,
    ) {
        self.click_at(point);
        assert!(
            self.settle_until(|| presses.get() >= expected),
            "presses at {point:?}: {} (expected {expected})",
            presses.get()
        );
        self.settle_for(QUIET_PERIOD);
        assert_eq!(presses.get(), expected, "presses at {point:?}");
    }
}

impl Drop for VisibilityWindow {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

fn button_subject() -> (OwnedWidget, Option<WidgetState>) {
    let button = shown_button("press");
    let label = button.get_child().map(|child| child.widget_state());
    (OwnedWidget::new(button), label)
}

fn entry_subject() -> (OwnedWidget, Option<WidgetState>) {
    (shown(Entry::new("typed").unwrap()), None)
}

/// An EventBox with a visible window holding a windowless Label.
fn event_box_subject() -> (OwnedWidget, Option<WidgetState>) {
    let event_box = EventBox::new();
    event_box.set_visible_window(true).unwrap();
    let label = Label::new("boxed");
    let inner = label.widget().clone();
    event_box.add(&shown(label)).unwrap();
    (shown(event_box), Some(inner))
}

fn assert_mapped(widget: &WidgetState, inner: &Option<WidgetState>, mapped: bool, what: &str) {
    assert_eq!(widget.get_mapped(), mapped, "{what}: subject mapped");
    assert!(widget.get_realized(), "{what}: subject stays realized");
    if let Some(inner) = inner {
        assert_eq!(inner.get_mapped(), mapped, "{what}: inner widget mapped");
    }
}

/// hide/show/set_child_visible in a mapped Box: (un)mapped at once, windows hidden/shown, request
/// shrinks/grows back, clicks reach the subject only while mapped.
fn native_visibility(subject: OwnedWidget, inner: Option<WidgetState>) {
    let fixture = VisibilityWindow::open();
    let widget = subject.widget_state();
    widget.set_name(Some(SUBJECT_NAME)).unwrap();
    fixture.source.add(subject.clone()).unwrap();
    fixture.present(&widget);
    assert!(fixture.settle_until(|| fixture.windows_viewable(true)));
    let source = fixture.source.widget();
    let full = Request::of(&source);
    let presses = press_counter(&widget);
    let log = mapping_log(&widget);
    let center = fixture.center_of(&widget);

    widget.hide().unwrap();
    assert_mapped(&widget, &inner, false, "hide");
    assert_eq!(take_log(&log), ["unmap"]);
    assert!(fixture.windows_viewable(false), "hide hides the windows");
    let shrunk = Request::of(&source);
    assert!(
        shrunk.height.natural < full.height.natural,
        "the parent request shrinks: {full:?} -> {shrunk:?}"
    );
    fixture.settle_for(QUIET_PERIOD);
    assert!(!widget.get_mapped() && fixture.windows_viewable(false));
    fixture.assert_presses_after_click(center, &presses, 0);

    widget.show().unwrap();
    assert_mapped(&widget, &inner, true, "show");
    assert_eq!(take_log(&log), ["map"]);
    assert_eq!(Request::of(&source), full, "the parent request grows back");
    assert!(
        fixture.settle_until(|| widget.allocation().width > 1 && fixture.windows_viewable(true)),
        "shown windows are viewable"
    );
    fixture.assert_presses_after_click(fixture.center_of(&widget), &presses, 1);

    widget.set_child_visible(false).unwrap();
    assert_mapped(&widget, &inner, false, "set_child_visible(false)");
    assert_eq!(take_log(&log), ["unmap"]);
    assert!(fixture.windows_viewable(false));
    assert_eq!(
        Request::of(&source),
        full,
        "child visibility keeps the request"
    );
    fixture.settle_for(QUIET_PERIOD);
    assert!(!widget.get_mapped() && fixture.windows_viewable(false));
    fixture.assert_presses_after_click(fixture.center_of(&widget), &presses, 1);

    widget.set_child_visible(true).unwrap();
    assert_mapped(&widget, &inner, true, "set_child_visible(true)");
    assert_eq!(take_log(&log), ["map"]);
    assert!(fixture.settle_until(|| fixture.windows_viewable(true)));
    fixture.assert_presses_after_click(fixture.center_of(&widget), &presses, 2);

    widget.set_visible(false).unwrap();
    assert_mapped(&widget, &inner, false, "set_visible(false)");
    widget.set_visible(true).unwrap();
    assert_mapped(&widget, &inner, true, "set_visible(true)");
    assert_eq!(take_log(&log), ["unmap", "map"]);
    assert!(widget.take_visibility_error().is_none());
}

#[test]
fn hide_show_and_child_visibility_map_at_once_button_entry_event_box_under_xvfb() {
    on_scenario_stack(|| {
        for make in [button_subject, entry_subject, event_box_subject] {
            let (subject, inner) = make();
            native_visibility(subject, inner);
        }
    });
}

/// gtk_widget_show_all on a mapped container shows hidden descendants first, each mapping at
/// once below its mapped parent.
#[test]
fn show_all_on_a_mapped_container_maps_every_descendant_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let outer = filled_box();
        let inner = WidgetBox::new(BoxOrientation::Vertical, COLUMN_SPACING);
        let button = Button::new("all");
        let entry = Entry::new("all").unwrap();
        inner.add(OwnedWidget::new(button.clone())).unwrap();
        inner.add(OwnedWidget::new(entry.clone())).unwrap();
        outer.add(OwnedWidget::new(inner.clone())).unwrap();
        fixture.source.add(OwnedWidget::new(outer.clone())).unwrap();
        fixture.present(&outer.widget());
        let label = button.get_child().expect("button label").widget_state();
        let descendants = [
            inner.widget(),
            button.widget().clone(),
            label,
            entry.widget().clone(),
        ];
        assert!(descendants.iter().all(|widget| !widget.get_mapped()));

        outer.widget().show_all().unwrap();
        for widget in &descendants {
            assert!(
                widget.get_realized() && widget.get_mapped(),
                "show_all maps {} at once",
                widget.get_name()
            );
        }
        let presses = press_counter(button.widget());
        assert!(fixture.settle_until(|| button.widget().allocation().width > 1));
        let center = fixture.center_of(button.widget());
        fixture.assert_presses_after_click(center, &presses, 1);
    });
}

/// Revealer and Expander change their child's visibility through set_child_visible: the child
/// maps when revealed or expanded and unmaps when concealed, before the setter returns.
#[test]
fn revealer_and_expander_map_and_unmap_their_child_at_once_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let revealer = Revealer::new();
        revealer.set_transition_duration(0).unwrap();
        let revealed = shown_button("revealed");
        revealer
            .set_child(Some(OwnedWidget::new(revealed.clone())))
            .unwrap();
        fixture.source.add(shown(revealer.clone())).unwrap();
        let expander = Expander::new(Some("more")).unwrap();
        let expanded = shown_button("expanded");
        expander
            .set_child(
                ExpanderSlot::Content,
                Some(OwnedWidget::new(expanded.clone())),
            )
            .unwrap();
        fixture.source.add(shown(expander.clone())).unwrap();
        fixture.present(&expander.widget());
        let (revealed, expanded) = (revealed.widget().clone(), expanded.widget().clone());
        assert!(!revealed.get_mapped() && !expanded.get_mapped());

        revealer.set_reveal_child(true).unwrap();
        assert!(revealed.get_mapped(), "revealing maps the child at once");
        revealer.set_reveal_child(false).unwrap();
        assert!(
            !revealed.get_mapped(),
            "concealing unmaps the child at once"
        );
        expander.set_expanded(true).unwrap();
        assert!(expanded.get_mapped(), "expanding maps the child at once");
        let presses = press_counter(&expanded);
        assert!(fixture.settle_until(|| expanded.allocation().width > 1));
        fixture.assert_presses_after_click(fixture.center_of(&expanded), &presses, 1);
        expander.set_expanded(false).unwrap();
        assert!(
            !expanded.get_mapped(),
            "collapsing unmaps the child at once"
        );
    });
}

/// An offscreen toplevel holding a source Box with a Label.
struct OffscreenSource {
    host: OffscreenWindow,
    source: WidgetBox,
}

impl OffscreenSource {
    fn open() -> Self {
        let host = OffscreenWindow::new().expect("offscreen window");
        bind_text_services(&host.widget());
        let source = filled_box();
        host.set_child(Some(&OwnedWidget::new(source.clone())))
            .unwrap();
        Self { host, source }
    }
}

impl Drop for OffscreenSource {
    fn drop(&mut self) {
        self.host.widget().destroy();
    }
}

fn offscreen_visibility(subject: OwnedWidget, inner: Option<WidgetState>) {
    let fixture = OffscreenSource::open();
    let widget = subject.widget_state();
    fixture.source.add(subject.clone()).unwrap();
    fixture.host.render().expect("host renders");
    assert_mapped(&widget, &inner, true, "rendered");
    let source = fixture.source.widget();
    let full = Request::of(&source);
    let log = mapping_log(&widget);

    widget.hide().unwrap();
    assert_mapped(&widget, &inner, false, "hide");
    assert!(Request::of(&source).height.natural < full.height.natural);
    fixture.host.render().expect("renders without the subject");
    widget.show().unwrap();
    assert_mapped(&widget, &inner, true, "show");
    assert_eq!(Request::of(&source), full);
    fixture.host.render().expect("renders with the subject");
    widget.set_child_visible(false).unwrap();
    assert_mapped(&widget, &inner, false, "set_child_visible(false)");
    assert_eq!(Request::of(&source), full);
    widget.set_child_visible(true).unwrap();
    assert_mapped(&widget, &inner, true, "set_child_visible(true)");
    assert_eq!(take_log(&log), ["unmap", "map", "unmap", "map"]);
    fixture.host.render().expect("renders again");
    assert!(widget.take_visibility_error().is_none());
}

#[test]
fn hide_show_and_child_visibility_map_at_once_offscreen() {
    on_scenario_stack(|| {
        for make in [button_subject, entry_subject, event_box_subject] {
            let (subject, inner) = make();
            offscreen_visibility(subject, inner);
        }
        let fixture = OffscreenSource::open();
        let outer = filled_box();
        let button = Button::new("all");
        outer.add(OwnedWidget::new(button.clone())).unwrap();
        fixture.source.add(OwnedWidget::new(outer.clone())).unwrap();
        fixture.host.render().unwrap();
        assert!(!button.widget().get_mapped());
        outer.widget().show_all().unwrap();
        assert!(
            button.widget().get_mapped(),
            "show_all maps at once offscreen"
        );
    });
}

/// Records parent-set, realize/map/unmap of the pages named a and b, the Stack's child-notify
/// (with the page name) and its property notifies, in one ordered log.
fn stack_log(stack: &Stack, pages: [&WidgetState; 2]) -> Rc<RefCell<Vec<String>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    for (page, name) in pages.into_iter().zip(["a", "b"]) {
        page.set_name(Some(name)).unwrap();
        for (kind, event) in [
            (WidgetNativeLifecycleKind::Realize, "realize"),
            (WidgetNativeLifecycleKind::Map, "map"),
            (WidgetNativeLifecycleKind::Unmap, "unmap"),
        ] {
            let sink = log.clone();
            page.connect_native_lifecycle(kind, false, move |_| {
                sink.borrow_mut().push(format!("{event}:{name}"))
            })
            .unwrap();
        }
        let sink = log.clone();
        page.connect_parent_lifecycle(WidgetParentLifecycleKind::ParentSet, false, move |_| {
            sink.borrow_mut().push(format!("parent-set:{name}"))
        })
        .unwrap();
    }
    let sink = log.clone();
    let weak = stack.downgrade();
    stack.connect_child_property_notified(move |notification| {
        let page = weak.upgrade().and_then(|stack| {
            stack
                .snapshot()
                .children
                .iter()
                .find(|child| child.id == notification.child)
                .map(|child| child.widget.get_name().to_string())
        });
        sink.borrow_mut().push(format!(
            "child-notify::{}:{}",
            notification.property.name(),
            page.unwrap_or_default()
        ));
    });
    let sink = log.clone();
    stack.connect_property_notified(move |notification| {
        sink.borrow_mut()
            .push(format!("notify::{}", notification.property.name()))
    });
    log
}

/// Adds page a (selected) and page b to the mapped Stack, switches to b and hides b, checking
/// GTK's order of child-notify, map/unmap and visible-child notifies at each step.
fn stack_switch_order(stack: &Stack, settle: impl Fn()) {
    assert!(stack.widget().get_mapped(), "the Stack is mapped");
    let (a, b) = (shown(Label::new("page a")), shown(Label::new("page b")));
    let (page_a, page_b) = (a.widget_state(), b.widget_state());
    let log = stack_log(stack, [&page_a, &page_b]);
    stack.add(a).unwrap();
    assert_eq!(take_log(&log), FIRST_PAGE_ORDER);
    let second = stack.add(b).unwrap();
    assert_eq!(take_log(&log), SECOND_PAGE_ORDER);
    assert!(page_a.get_mapped() && !page_b.get_mapped());
    settle();
    stack.set_visible_child(second).unwrap();
    assert_eq!(take_log(&log), SWITCH_ORDER);
    assert!(page_b.get_mapped() && !page_a.get_mapped());
    settle();
    page_b.hide().unwrap();
    assert_eq!(take_log(&log), HIDE_SELECTED_ORDER);
    assert!(page_a.get_mapped() && !page_b.get_mapped());
    settle();
    assert!(take_log(&log).is_empty(), "nothing is left for later");
}

#[test]
fn stack_orders_child_notify_map_and_selection_notifies_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let stack = Stack::new();
        fixture.source.add(shown(stack.clone())).unwrap();
        fixture.present(&stack.widget());
        stack_switch_order(&stack, || fixture.settle_for(QUIET_PERIOD));
    });
}

#[test]
fn stack_orders_child_notify_map_and_selection_notifies_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenSource::open();
        let stack = Stack::new();
        fixture.source.add(shown(stack.clone())).unwrap();
        fixture.host.render().unwrap();
        stack_switch_order(&stack, || fixture.host.render().unwrap());
    });
}

/// The translated center matches the X server's window origins and a click there reaches it.
fn assert_translation_clicks(fixture: &VisibilityWindow, button: &WidgetState) -> (i32, i32) {
    let center = fixture.center_of(button);
    assert_eq!(center, fixture.server_center_of(button), "server agrees");
    let presses = press_counter(button);
    fixture.assert_presses_after_click(center, &presses, 1);
    center
}

/// A Button between spacers in a ScrolledWindow-held Viewport: scrolling both adjustments moves
/// the translated point by exactly the scroll offset (the bin window position).
#[test]
fn translate_coordinates_follows_a_scrolled_viewport_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled
            .widget()
            .set_size_request(VIEW_SIZE.0, VIEW_SIZE.1)
            .unwrap();
        let viewport = Viewport::new(None, None);
        let content = vertical_box();
        let spacer = || {
            let label = Label::new("spacer");
            label
                .widget()
                .set_size_request(SPACER_SIZE.0, SPACER_SIZE.1)
                .unwrap();
            shown(label)
        };
        content.add(spacer()).unwrap();
        let button = shown_button("deep");
        content.add(OwnedWidget::new(button.clone())).unwrap();
        content.add(spacer()).unwrap();
        viewport
            .set_child(Some(OwnedWidget::new(content.clone())))
            .unwrap();
        scrolled.set_child(Some(shown(viewport.clone()))).unwrap();
        fixture.source.add(shown(scrolled.clone())).unwrap();
        let button = button.widget().clone();
        fixture.present(&viewport.widget());
        let (horizontal, vertical) = (viewport.hadjustment(), viewport.vadjustment());
        let scrollable = fixture.settle_until(|| {
            let (h, v) = (horizontal.snapshot(), vertical.snapshot());
            h.upper - h.page_size >= VIEW_SCROLL.0 && v.upper - v.page_size >= VIEW_SCROLL.1
        });
        assert!(
            scrollable,
            "scrollable: {:?} {:?} viewport {:?} content {:?}",
            horizontal.snapshot(),
            vertical.snapshot(),
            viewport.widget().allocation(),
            content.widget().allocation()
        );
        let before = fixture.center_of(&button);
        assert_eq!(before, fixture.server_center_of(&button));

        horizontal.set_value(VIEW_SCROLL.0).unwrap();
        vertical.set_value(VIEW_SCROLL.1).unwrap();
        assert_eq!((horizontal.get_value(), vertical.get_value()), VIEW_SCROLL);
        let after = fixture.center_of(&button);
        assert_eq!(
            after,
            (
                before.0 - VIEW_SCROLL.0 as i32,
                before.1 - VIEW_SCROLL.1 as i32
            ),
            "the scroll offset moves the point"
        );
        let to_viewport = button
            .translate_coordinates(&viewport.widget(), 0, 0)
            .unwrap()
            .expect("realized");
        let from_viewport = viewport
            .widget()
            .translate_coordinates(&button, to_viewport.0, to_viewport.1)
            .unwrap();
        assert_eq!(
            from_viewport,
            Some((0, 0)),
            "round trip through the bin window"
        );
        assert_translation_clicks(&fixture, &button);
    });
}

/// A Button placed far into a Layout's canvas: the bin window offset counts after scrolling.
#[test]
fn translate_coordinates_follows_a_scrolled_layout_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let layout = LayoutCanvas::new(None, None).unwrap();
        layout
            .widget()
            .set_size_request(LAYOUT_VIEW.0, LAYOUT_VIEW.1)
            .unwrap();
        layout.set_size(LAYOUT_EXTENT.0, LAYOUT_EXTENT.1).unwrap();
        let button = shown_button("placed");
        layout
            .put(
                &OwnedWidget::new(button.clone()),
                LAYOUT_PLACE.0,
                LAYOUT_PLACE.1,
            )
            .unwrap();
        fixture.source.add(shown(layout.clone())).unwrap();
        let button = button.widget().clone();
        fixture.present(&layout.widget());
        assert!(fixture.settle_until(|| button.allocation().width > 1));
        let to_layout = button
            .translate_coordinates(&layout.widget(), 0, 0)
            .unwrap();
        assert_eq!(to_layout, Some(LAYOUT_PLACE));

        layout.get_hadjustment().set_value(LAYOUT_SCROLL.0).unwrap();
        layout.get_vadjustment().set_value(LAYOUT_SCROLL.1).unwrap();
        assert!(layout.take_scroll_error().is_none());
        let values = (
            layout.get_hadjustment().get_value(),
            layout.get_vadjustment().get_value(),
        );
        assert_eq!(values, LAYOUT_SCROLL, "the scroll is not clamped");
        let to_layout = button
            .translate_coordinates(&layout.widget(), 0, 0)
            .unwrap();
        assert_eq!(
            to_layout,
            Some((
                LAYOUT_PLACE.0 - LAYOUT_SCROLL.0 as i32,
                LAYOUT_PLACE.1 - LAYOUT_SCROLL.1 as i32
            ))
        );
        assert_translation_clicks(&fixture, &button);
    });
}

/// A Button in the text window of a TextView with left and top border windows: the text
/// window's offset inside the view counts.
#[test]
fn translate_coordinates_follows_a_text_view_child_window_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = VisibilityWindow::open();
        let view = TextView::new().unwrap();
        view.widget()
            .set_size_request(TEXT_VIEW_SIZE.0, TEXT_VIEW_SIZE.1)
            .unwrap();
        view.set_border_window_size(TextViewWindowType::Left, TEXT_BORDER_LEFT)
            .unwrap();
        view.set_border_window_size(TextViewWindowType::Top, TEXT_BORDER_TOP)
            .unwrap();
        let button = shown_button("inside");
        view.add_child_in_window(
            OwnedWidget::new(button.clone()),
            TextViewWindowType::Text,
            TEXT_CHILD_PLACE.0,
            TEXT_CHILD_PLACE.1,
        )
        .unwrap();
        fixture.source.add(shown(view.clone())).unwrap();
        let button = button.widget().clone();
        fixture.present(&view.widget());
        assert!(fixture.settle_until(|| button.allocation().width > 1));
        let to_view = button
            .translate_coordinates(&view.widget(), 0, 0)
            .unwrap()
            .expect("realized");
        assert!(
            to_view.0 >= TEXT_BORDER_LEFT + TEXT_CHILD_PLACE.0
                && to_view.1 >= TEXT_BORDER_TOP + TEXT_CHILD_PLACE.1,
            "the text window offset counts: {to_view:?}"
        );
        assert_translation_clicks(&fixture, &button);
    });
}

/// gtk_widget_translate_coordinates returns FALSE while either widget is unrealized, even with
/// a common ancestor; once realized the point is translated (and clicks land natively).
#[test]
fn translate_coordinates_refuses_unrealized_widgets() {
    on_scenario_stack(|| {
        let fixture = OffscreenSource::open();
        let detached = filled_box();
        let label = shown(Label::new("unrealized"));
        detached.add(label.clone()).unwrap();
        let label = label.widget_state();
        assert_eq!(
            label.translate_coordinates(&detached.widget(), 0, 0),
            Ok(None)
        );
        fixture
            .source
            .add(OwnedWidget::new(detached.clone()))
            .unwrap();
        fixture.host.render().unwrap();
        assert!(label.get_realized());
        let point = label
            .translate_coordinates(&fixture.host.widget(), 0, 0)
            .unwrap();
        assert!(point.is_some(), "realized widgets translate");

        let native = VisibilityWindow::open();
        let button = shown_button("later");
        native.source.add(OwnedWidget::new(button.clone())).unwrap();
        let button = button.widget().clone();
        assert!(!button.get_realized());
        assert_eq!(
            button.translate_coordinates(&native.toplevel(), 0, 0),
            Ok(None)
        );
        native.present(&button);
        assert_translation_clicks(&native, &button);
    });
}
