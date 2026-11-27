//! Module: hex_toolkit.tests.verify_smoke.fixes.removal
//! Purpose: Regression tests for the removal group: a synchronous container removal unmaps and
//! unrealizes the removed child before it returns, as gtk_widget_unparent does, below an Xvfb
//! toplevel and below an offscreen one; re-adding the child realizes and maps it again.
//! Created: 2026-11-17
//! Architecture: Each scenario puts one subject into a container inside a source Box, removes it
//! through that container's own API, checks lifecycle order and native windows at once, clicks
//! its old position through XTEST (xdotool) and re-adds it to a spare Box.

use crate::fixes::{owner_name, press_counter, xdotool};
use crate::fixture::{
    NATIVE_TIMEOUT, bind_text_services, on_scenario_stack, open_runtime_display, presented_active,
};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::Entry;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::{
    Button, Label, WidgetNativeLifecycleKind, WidgetParentLifecycleKind, WidgetState,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window::OffscreenWindow;
use hex_toolkit::{MainContext, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SUBJECT_NAME: &str = "removal-subject";
const INNER_NAME: &str = "removal-inner";
const SPARE_TEXT: &str = "spare";
const WINDOW_SIZE: (i32, i32) = (360, 280);
const COLUMN_SPACING: i16 = 6;
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
/// After the expected events, input that must not arrive gets this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
const PUMP_STEP: Duration = Duration::from_millis(5);
/// The lifecycle GTK runs for a removed realized child: gtk_widget_unrealize (unmap, then the
/// unrealize signal) before the parent link goes, then parent-set and hierarchy-changed.
const REMOVAL_ORDER: [&str; 4] = ["unmap", "unrealize", "parent-set", "hierarchy-changed"];

/// Removes the subject through its container's own API.
type Remover = Box<dyn FnOnce()>;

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

/// Ordered unmap, unrealize, parent-set and hierarchy-changed emissions of one widget.
fn lifecycle_log(widget: &WidgetState) -> Rc<RefCell<Vec<&'static str>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    for (kind, name) in [
        (WidgetNativeLifecycleKind::Unmap, "unmap"),
        (WidgetNativeLifecycleKind::Unrealize, "unrealize"),
    ] {
        let sink = log.clone();
        widget
            .connect_native_lifecycle(kind, false, move |_| sink.borrow_mut().push(name))
            .unwrap();
    }
    for (kind, name) in [
        (WidgetParentLifecycleKind::ParentSet, "parent-set"),
        (
            WidgetParentLifecycleKind::HierarchyChanged,
            "hierarchy-changed",
        ),
    ] {
        let sink = log.clone();
        widget
            .connect_parent_lifecycle(kind, false, move |_| sink.borrow_mut().push(name))
            .unwrap();
    }
    log
}

/// Asserts the removed subject and its inner widget are neither mapped nor realized.
fn assert_unrealized(subject: &WidgetState, inner: Option<&WidgetState>) {
    assert!(!subject.get_mapped(), "removal unmaps the subject at once");
    assert!(
        !subject.get_realized(),
        "removal unrealizes the subject at once"
    );
    if let Some(inner) = inner {
        assert!(!inner.get_mapped() && !inner.get_realized(), "inner widget");
    }
}

/// A shown, active Xvfb toplevel holding a source Box for the subject's container and an
/// empty spare Box that takes the subject back.
struct RemovalWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    source: WidgetBox,
    spare: WidgetBox,
}

impl RemovalWindow {
    fn open() -> Self {
        let (runtime, init) = open_runtime_display("verify_smoke_fix_removal");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        let column = vertical_box();
        let source = vertical_box();
        let spare = vertical_box();
        column.add(OwnedWidget::new(source.clone())).unwrap();
        column.add(OwnedWidget::new(spare.clone())).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        Self {
            runtime,
            _init: init,
            window,
            source,
            spare,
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

    /// Shows the toplevel and waits until the subject and all its windows are viewable.
    fn present(&self, subject: &WidgetState) {
        self.toplevel().show().unwrap();
        let (context, presented) = (self.runtime.context(), Cell::new(false));
        assert!(
            self.settle_until(
                || subject.get_mapped() && presented_active(&context, &self.window, &presented)
            ),
            "the subject maps in the presented toplevel"
        );
        assert!(
            self.settle_until(|| {
                let windows = self.owned_windows();
                !windows.is_empty()
                    && windows
                        .iter()
                        .all(|window| window.is_logically_viewable().unwrap_or(false))
            }),
            "the subject's windows are shown"
        );
    }

    /// Every live window below the toplevel window owned by the subject or its inner widget.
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
                let name = owner_name(&child);
                if matches!(name.as_deref(), Some(SUBJECT_NAME | INNER_NAME)) {
                    owned.push(child.clone());
                }
                pending.push(child);
            }
        }
        owned
    }

    /// The allocation center: every ancestor is windowless except a Viewport, so allocations
    /// are toplevel window coordinates (inside a Viewport, close to them at scroll origin).
    fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        (
            allocation.x + allocation.width / CENTER_DIVISOR,
            allocation.y + allocation.height / CENTER_DIVISOR,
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
}

impl Drop for RemovalWindow {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// The native scenario: present the placed subject, remove it, check lifecycle and windows at
/// once, click its old position, then re-add it with add_async and click it again.
fn native_removal(
    subject: OwnedWidget,
    inner: Option<WidgetState>,
    place: impl FnOnce(&WidgetBox, &OwnedWidget) -> Remover,
) {
    let fixture = RemovalWindow::open();
    let widget = subject.widget_state();
    widget.set_name(Some(SUBJECT_NAME)).unwrap();
    if let Some(inner) = &inner {
        inner.set_name(Some(INNER_NAME)).unwrap();
    }
    let remove = place(&fixture.source, &subject);
    fixture.present(&widget);
    let windows = fixture.owned_windows();
    let old_center = fixture.center_of(&widget);
    let log = lifecycle_log(&widget);
    let presses = press_counter(&widget);
    let toplevel_presses = press_counter(&fixture.toplevel());

    remove();
    assert_unrealized(&widget, inner.as_ref());
    assert_eq!(*log.borrow(), REMOVAL_ORDER, "GTK unparent order");
    assert!(
        widget.container_parent().is_none(),
        "the parent link is released"
    );
    for window in &windows {
        assert!(
            window.is_destroyed(),
            "removal destroys the subject's windows"
        );
        assert!(!window.is_logically_viewable().unwrap_or(false));
    }
    assert!(
        fixture.owned_windows().is_empty(),
        "no live window is owned"
    );

    fixture.click_at(old_center);
    assert!(
        fixture.settle_until(|| toplevel_presses.get() > 0),
        "the click at the old position reaches the toplevel"
    );
    fixture.settle_for(QUIET_PERIOD);
    assert_eq!(presses.get(), 0, "the removed subject sees no click");
    assert!(windows.iter().all(GdkWindow::is_destroyed), "after pumping");
    assert!(fixture.owned_windows().is_empty());

    fixture
        .runtime
        .context()
        .wait_future(fixture.spare.add_async(subject.clone()), NATIVE_TIMEOUT)
        .expect("re-adding finishes")
        .expect("spare Box takes the subject");
    assert!(
        fixture.settle_until(|| widget.get_realized() && widget.get_mapped()),
        "re-adding realizes and maps the subject"
    );
    if let Some(inner) = &inner {
        assert!(fixture.settle_until(|| inner.get_mapped()), "inner maps");
    }
    assert!(
        fixture.settle_until(|| {
            let windows = fixture.owned_windows();
            widget.allocation().width > 1
                && !windows.is_empty()
                && windows
                    .iter()
                    .all(|window| window.is_logically_viewable().unwrap_or(false))
        }),
        "re-adding allocates the subject and shows new windows"
    );
    let center = fixture.center_of(&widget);
    fixture.click_at(center);
    assert!(
        fixture.settle_until(|| presses.get() == 1),
        "the re-added subject receives the click at {center:?}: {} presses, allocation {:?}, \
         toplevel {} presses",
        presses.get(),
        widget.allocation(),
        toplevel_presses.get()
    );
    fixture.settle_for(QUIET_PERIOD);
}

fn button_subject() -> (OwnedWidget, Button) {
    let button = Button::new("press");
    button.widget().show_all().unwrap();
    (OwnedWidget::new(button.clone()), button)
}

/// An EventBox with a visible window holding a windowless Label.
fn event_box_subject() -> (OwnedWidget, WidgetState) {
    let event_box = EventBox::new();
    event_box.set_visible_window(true).unwrap();
    let label = Label::new("boxed");
    let inner = label.widget().clone();
    event_box.add(&shown(label)).unwrap();
    (shown(event_box), inner)
}

#[test]
fn box_removal_unrealizes_a_button_and_destroys_its_event_window_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, button) = button_subject();
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        button
            .connect_clicked(move |_| count.set(count.get() + 1))
            .unwrap();
        let label = button.get_child().map(|child| child.widget_state());
        native_removal(subject, label, |source, subject| {
            let id = source.add(subject.clone()).unwrap();
            let source = source.clone();
            Box::new(move || source.remove(id).unwrap())
        });
        assert_eq!(clicks.get(), 1, "only the click after re-adding counts");
    });
}

#[test]
fn event_box_removal_unrealizes_a_visible_window_child_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = event_box_subject();
        native_removal(subject, Some(inner), |source, subject| {
            let container = EventBox::new();
            container.set_visible_window(false).unwrap();
            container.add(subject).unwrap();
            source.add(shown(container.clone())).unwrap();
            let subject = subject.clone();
            Box::new(move || container.remove(&subject).unwrap())
        });
    });
}

#[test]
fn revealer_removal_unrealizes_a_mapped_child_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = event_box_subject();
        native_removal(subject, Some(inner), |source, subject| {
            let revealer = Revealer::new();
            revealer.set_reveal_child(true).unwrap();
            revealer.set_child(Some(subject.clone())).unwrap();
            source.add(shown(revealer.clone())).unwrap();
            Box::new(move || {
                let child = revealer.child().expect("revealer child");
                revealer.remove(child.id).unwrap();
            })
        });
    });
}

#[test]
fn notebook_page_removal_unrealizes_an_entry_and_its_text_area_under_xvfb() {
    on_scenario_stack(|| {
        let entry = Entry::new("page text").unwrap();
        let subject = shown(entry.clone());
        let removed = entry.clone();
        native_removal(subject, None, |source, subject| {
            let notebook = Notebook::new();
            let id = notebook
                .append_page(subject, &shown(Label::new("first")))
                .unwrap();
            let other = shown(Label::new("second page"));
            notebook
                .append_page(&other, &shown(Label::new("second")))
                .unwrap();
            source.add(shown(notebook.clone())).unwrap();
            Box::new(move || {
                notebook.remove_page(id).unwrap();
                assert_eq!(
                    removed.get_text().unwrap(),
                    "page text",
                    "removal keeps the text"
                );
            })
        });
        // The scene's teardown destroyed the re-added entry: GtkEntry's dispose swaps in an
        // empty buffer (gtk-k03 probe editable_sweep: a destroyed entry reads "").
        assert!(entry.widget().is_destroyed());
        assert_eq!(entry.get_text().unwrap(), "");
    });
}

#[test]
fn viewport_removal_unrealizes_a_button_child_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, button) = button_subject();
        let label = button.get_child().map(|child| child.widget_state());
        native_removal(subject, label, |source, subject| {
            let viewport = Viewport::new(None, None);
            viewport.set_child(Some(subject.clone())).unwrap();
            source.add(shown(viewport.clone())).unwrap();
            let subject = subject.clone();
            Box::new(move || viewport.remove(&subject).unwrap())
        });
    });
}

/// gtk_widget_reparent between realized parents only unmaps the child: its event window
/// survives the removal and moves to the new parent instead of being destroyed.
#[test]
fn reparent_keeps_the_event_window_of_a_realized_button_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = RemovalWindow::open();
        let (subject, button) = button_subject();
        let widget = subject.widget_state();
        widget.set_name(Some(SUBJECT_NAME)).unwrap();
        fixture.source.add(subject).unwrap();
        fixture.present(&widget);
        let event_window = button.get_event_window().expect("event window");
        let log = lifecycle_log(&widget);
        fixture
            .runtime
            .context()
            .wait_future(widget.reparent(&fixture.spare.widget()), NATIVE_TIMEOUT)
            .expect("reparent finishes")
            .expect("reparent succeeds");
        assert!(log.borrow().starts_with(&["unmap"]), "{:?}", log.borrow());
        assert!(!log.borrow().contains(&"unrealize"), "{:?}", log.borrow());
        assert!(widget.get_realized() && !event_window.is_destroyed());
        assert!(fixture.settle_until(|| widget.get_mapped()), "remaps");
        let kept = button.get_event_window().expect("event window");
        assert!(kept.native_window().id() == event_window.native_window().id());
    });
}

/// An offscreen toplevel holding a source Box and a spare Box, each with a Label: a Box whose
/// request drops to zero fails the offscreen render (an open bug outside removal).
struct OffscreenRemoval {
    host: OffscreenWindow,
    source: WidgetBox,
    spare: WidgetBox,
}

impl OffscreenRemoval {
    fn open() -> Self {
        let host = OffscreenWindow::new().expect("offscreen window");
        bind_text_services(&host.widget());
        let column = vertical_box();
        let source = vertical_box();
        let spare = vertical_box();
        source.add(shown(Label::new(SPARE_TEXT))).unwrap();
        spare.add(shown(Label::new(SPARE_TEXT))).unwrap();
        column.add(OwnedWidget::new(source.clone())).unwrap();
        column.add(OwnedWidget::new(spare.clone())).unwrap();
        host.set_child(Some(&OwnedWidget::new(column))).unwrap();
        Self {
            host,
            source,
            spare,
        }
    }
}

impl Drop for OffscreenRemoval {
    fn drop(&mut self) {
        self.host.widget().destroy();
    }
}

/// The offscreen scenario: the same removal checks, then re-adding through add_async (the
/// synchronous forms are covered by smoke_fix_adds) maps the subject again.
fn offscreen_removal(
    subject: OwnedWidget,
    inner: Option<WidgetState>,
    place: impl FnOnce(&WidgetBox, &OwnedWidget) -> Remover,
) {
    let fixture = OffscreenRemoval::open();
    let widget = subject.widget_state();
    let remove = place(&fixture.source, &subject);
    fixture.host.render().expect("host shows and renders");
    assert!(widget.get_realized() && widget.get_mapped(), "subject maps");
    let log = lifecycle_log(&widget);

    remove();
    assert_unrealized(&widget, inner.as_ref());
    assert_eq!(*log.borrow(), REMOVAL_ORDER, "GTK unparent order");
    assert!(widget.container_parent().is_none());
    let rendered = fixture.host.render();
    rendered.expect("host renders without the subject");

    MainContext::new()
        .wait_future(fixture.spare.add_async(subject.clone()), NATIVE_TIMEOUT)
        .expect("re-adding finishes")
        .expect("spare Box takes the subject");
    let rendered = fixture.host.render();
    rendered.expect("host renders the re-added subject");
    assert!(
        widget.get_realized() && widget.get_mapped(),
        "re-adding realizes and maps the subject"
    );
    if let Some(inner) = &inner {
        assert!(inner.get_realized() && inner.get_mapped(), "inner maps");
    }
}

#[test]
fn box_removal_unrealizes_a_button_offscreen() {
    on_scenario_stack(|| {
        let (subject, button) = button_subject();
        let label = button.get_child().map(|child| child.widget_state());
        offscreen_removal(subject, label, |source, subject| {
            let id = source.add(subject.clone()).unwrap();
            let source = source.clone();
            Box::new(move || source.remove(id).unwrap())
        });
    });
}

#[test]
fn event_box_and_revealer_removals_unrealize_their_child_offscreen() {
    on_scenario_stack(|| {
        let (subject, inner) = event_box_subject();
        offscreen_removal(subject, Some(inner), |source, subject| {
            let container = EventBox::new();
            container.add(subject).unwrap();
            source.add(shown(container.clone())).unwrap();
            let subject = subject.clone();
            Box::new(move || container.remove(&subject).unwrap())
        });
        let (subject, inner) = event_box_subject();
        offscreen_removal(subject, Some(inner), |source, subject| {
            let revealer = Revealer::new();
            revealer.set_reveal_child(true).unwrap();
            revealer.set_child(Some(subject.clone())).unwrap();
            source.add(shown(revealer.clone())).unwrap();
            Box::new(move || {
                let child = revealer.child().expect("revealer child");
                revealer.remove(child.id).unwrap();
            })
        });
    });
}

#[test]
fn notebook_page_and_viewport_removals_unrealize_their_child_offscreen() {
    on_scenario_stack(|| {
        let subject = shown(Entry::new("page text").unwrap());
        offscreen_removal(subject, None, |source, subject| {
            let notebook = Notebook::new();
            let id = notebook
                .append_page(subject, &shown(Label::new("first")))
                .unwrap();
            notebook
                .append_page(
                    &shown(Label::new("second page")),
                    &shown(Label::new("second")),
                )
                .unwrap();
            source.add(shown(notebook.clone())).unwrap();
            Box::new(move || {
                notebook.remove_page(id).unwrap();
            })
        });
        let (subject, button) = button_subject();
        let label = button.get_child().map(|child| child.widget_state());
        offscreen_removal(subject, label, |source, subject| {
            let viewport = Viewport::new(None, None);
            viewport.set_child(Some(subject.clone())).unwrap();
            source.add(shown(viewport.clone())).unwrap();
            let subject = subject.clone();
            Box::new(move || viewport.remove(&subject).unwrap())
        });
    });
}
