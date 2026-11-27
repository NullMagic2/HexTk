//! Module: hex_toolkit.tests.verify_smoke.fixes.adds
//! Purpose: Regression tests for the adds group: a synchronous add into a realized parent
//! realizes and maps the child before returning, as gtk_widget_set_parent does; containers admit
//! and release children through parent transitions; translate_coordinates works in window
//! coordinates; an offscreen Revealer re-allocates with and without a child.
//! Created: 2026-11-17
//! Architecture: Xvfb scenarios add a subject to a container shown in a presented toplevel with
//! the container's synchronous API, check lifecycle order, requests and native windows, click it
//! through XTEST (xdotool), then remove it; offscreen scenarios repeat them on a raster host.

use crate::fixes::{Request, owner_name, press_counter, xdotool};
use crate::fixture::{
    NATIVE_TIMEOUT, bind_text_services, on_scenario_stack, open_runtime_display, presented_active,
    same_widget,
};
use hex_toolkit::Window;
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::combo_box::ComboBoxModel;
use hex_toolkit::dialog::Dialog;
use hex_toolkit::dialog_actions::DialogActionMetrics;
use hex_toolkit::dialog_buttons::DialogButtons;
use hex_toolkit::entry::Entry;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::gdk_window::{GdkGravity, GdkWindow};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::list_model::ListModel;
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::notebook::Notebook;
use hex_toolkit::popover::Popover;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::stack::Stack;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{
    Button, Label, WidgetNativeLifecycleKind, WidgetParentLifecycleKind, WidgetState,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window::OffscreenWindow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SUBJECT_NAME: &str = "adds-subject";
const INNER_NAME: &str = "adds-inner";
const FILLER_TEXT: &str = "filler";
const WINDOW_SIZE: (i32, i32) = (420, 340);
const COLUMN_SPACING: i16 = 6;
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
/// After the expected events, input that must not arrive gets this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
const PUMP_STEP: Duration = Duration::from_millis(5);
/// gtk_widget_set_parent: parent-set, hierarchy-changed (the new parent is anchored), the
/// parent notification, then realize under a realized parent and map under a mapped one.
const ADD_ORDER: [&str; 5] = [
    "parent-set",
    "hierarchy-changed",
    "notify::parent",
    "realize",
    "map",
];
/// gtk_widget_set_parent under a realized parent for a child that stays unmapped.
const REALIZE_ONLY_ORDER: [&str; 4] = [
    "parent-set",
    "hierarchy-changed",
    "notify::parent",
    "realize",
];
/// gtk_widget_unparent: unmap and unrealize first, then parent-set, hierarchy-changed and the
/// parent notification (thawed at the end of unparent).
const REMOVAL_ORDER: [&str; 5] = [
    "unmap",
    "unrealize",
    "parent-set",
    "hierarchy-changed",
    "notify::parent",
];
/// The parent signals of a widget parented or unparented outside any toplevel.
const DETACHED_PARENT_ORDER: [&str; 2] = ["parent-set", "notify::parent"];
/// Pixel offsets of the nested windowless and windowed layout in the translation tests.
const OUTER_BORDER: u16 = 7;
const INNER_BORDER: u16 = 5;
/// The dialog action area's bounds and metrics (pixel units).
const ACTION_BOUNDS: (i64, i64, u32, u32) = (0, 0, 300, 60);
const ACTION_METRICS: DialogActionMetrics = DialogActionMetrics {
    left_padding: 4,
    right_padding: 4,
    top_padding: 4,
    bottom_padding: 4,
    gap: 6,
};

/// Removes the subject through its container's own API.
type Remover = Box<dyn FnOnce()>;

/// Adds the subject through the container's synchronous API and returns its remover.
type Adder = Box<dyn FnOnce(&OwnedWidget) -> Remover>;

/// A container shown in the source Box before presentation, and how to add to it.
struct Placement {
    container: WidgetState,
    add: Adder,
}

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

/// A shown Box holding one Label, so it is mapped and has a request before the add.
fn filled_box() -> WidgetBox {
    let column = vertical_box();
    column.add(shown(Label::new(FILLER_TEXT))).unwrap();
    column
}

/// Ordered parent, notify::parent and native lifecycle emissions of one widget.
fn lifecycle_log(widget: &WidgetState) -> Rc<RefCell<Vec<&'static str>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    for (kind, name) in [
        (WidgetNativeLifecycleKind::Realize, "realize"),
        (WidgetNativeLifecycleKind::Map, "map"),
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
    let sink = log.clone();
    widget.connect_notify(Some("parent"), move |event| {
        if event.name == "parent" {
            sink.borrow_mut().push("notify::parent");
        }
    });
    log
}

fn take_log(log: &Rc<RefCell<Vec<&'static str>>>) -> Vec<&'static str> {
    std::mem::take(&mut *log.borrow_mut())
}

/// Asserts the request grew in at least one dimension (natural sizes).
fn assert_request_grew(before: Request, after: Request, what: &str) {
    assert!(
        after.width.natural > before.width.natural || after.height.natural > before.height.natural,
        "{what}: request grows after the add: {before:?} -> {after:?}"
    );
}

/// A shown, active Xvfb toplevel holding a source Box for the container under test.
struct AddWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    source: WidgetBox,
}

impl AddWindow {
    fn open() -> Self {
        let (runtime, init) = open_runtime_display("verify_smoke_fix_adds");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        let source = vertical_box();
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

    /// Shows the toplevel and waits until the container is mapped and the window active.
    fn present(&self, container: &WidgetState) {
        self.toplevel().show().unwrap();
        let (context, presented) = (self.runtime.context(), Cell::new(false));
        assert!(
            self.settle_until(
                || container.get_mapped() && presented_active(&context, &self.window, &presented)
            ),
            "the container maps in the presented toplevel"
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

    fn windows_viewable(&self) -> bool {
        let windows = self.owned_windows();
        !windows.is_empty()
            && windows
                .iter()
                .all(|window| window.is_logically_viewable().unwrap_or(false))
    }

    /// The widget's allocation center in toplevel window coordinates.
    fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        widget
            .translate_coordinates(
                &self.toplevel(),
                allocation.width / CENTER_DIVISOR,
                allocation.height / CENTER_DIVISOR,
            )
            .unwrap()
            .expect("the subject shares the toplevel")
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

impl Drop for AddWindow {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// Synchronous add into a presented container: realized and mapped at once in GTK order, shown
/// windows, a grown request and a click; then removal's unparent teardown.
fn native_add(
    subject: OwnedWidget,
    inner: Option<WidgetState>,
    place: impl FnOnce(&WidgetBox) -> Placement,
) {
    let fixture = AddWindow::open();
    let widget = subject.widget_state();
    widget.set_name(Some(SUBJECT_NAME)).unwrap();
    if let Some(inner) = &inner {
        inner.set_name(Some(INNER_NAME)).unwrap();
    }
    let placement = place(&fixture.source);
    let container = placement.container.clone();
    fixture.present(&container);
    let before = Request::of(&container);
    let log = lifecycle_log(&widget);
    let presses = press_counter(&widget);

    let remove = (placement.add)(&subject);
    assert!(
        widget.get_realized(),
        "the add realizes the subject at once"
    );
    assert!(widget.get_mapped(), "the add maps the subject at once");
    if let Some(inner) = &inner {
        assert!(inner.get_realized() && inner.get_mapped(), "inner widget");
    }
    assert_eq!(take_log(&log), ADD_ORDER, "GTK set_parent order");
    assert!(widget.container_parent().is_some(), "the parent link holds");
    assert_request_grew(before, Request::of(&container), "container");
    assert!(
        fixture.settle_until(|| widget.allocation().width > 1 && fixture.windows_viewable()),
        "the subject is allocated and its windows are shown: {:?}",
        widget.allocation()
    );
    let windows = fixture.owned_windows();
    let center = fixture.center_of(&widget);
    fixture.click_at(center);
    assert!(
        fixture.settle_until(|| presses.get() == 1),
        "the added subject receives the click at {center:?}: {} presses, allocation {:?}",
        presses.get(),
        widget.allocation()
    );
    fixture.settle_for(QUIET_PERIOD);
    assert_eq!(presses.get(), 1, "exactly one press");

    remove();
    assert!(
        !widget.get_mapped() && !widget.get_realized(),
        "removal unrealizes"
    );
    if let Some(inner) = &inner {
        assert!(!inner.get_mapped() && !inner.get_realized(), "inner widget");
    }
    assert_eq!(take_log(&log), REMOVAL_ORDER, "GTK unparent order");
    assert!(widget.container_parent().is_none(), "the link is released");
    assert!(windows.iter().all(GdkWindow::is_destroyed), "windows go");
    assert!(
        fixture.owned_windows().is_empty(),
        "no live window is owned"
    );
}

fn button_subject() -> (OwnedWidget, Option<WidgetState>) {
    let button = Button::new("press");
    button.widget().show_all().unwrap();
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

/// A filled Box in the source, adding with WidgetBox::add and removing by id.
fn box_placement(source: &WidgetBox) -> Placement {
    let target = filled_box();
    source.add(OwnedWidget::new(target.clone())).unwrap();
    Placement {
        container: target.widget(),
        add: Box::new(move |subject| {
            let id = target.add(subject.clone()).unwrap();
            Box::new(move || target.remove(id).unwrap())
        }),
    }
}

#[test]
fn box_add_realizes_maps_and_clicks_button_entry_and_event_box_under_xvfb() {
    on_scenario_stack(|| {
        for make in [button_subject, entry_subject, event_box_subject] {
            let (subject, inner) = make();
            native_add(subject, inner, box_placement);
        }
    });
}

#[test]
fn bin_add_realizes_and_maps_a_button_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = button_subject();
        native_add(subject, inner, |source| {
            let bin = EventBox::new();
            bin.set_visible_window(false).unwrap();
            source.add(shown(bin.clone())).unwrap();
            Placement {
                container: bin.widget(),
                add: Box::new(move |subject| {
                    bin.add(subject).unwrap();
                    let subject = subject.clone();
                    Box::new(move || bin.remove(&subject).unwrap())
                }),
            }
        });
    });
}

#[test]
fn stack_and_expander_admit_through_parent_transitions_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = button_subject();
        native_add(subject, inner, |source| {
            let stack = Stack::new();
            source.add(shown(stack.clone())).unwrap();
            Placement {
                container: stack.widget(),
                add: Box::new(move |subject| {
                    let id = stack.add(subject.clone()).unwrap();
                    Box::new(move || stack.remove(id).unwrap())
                }),
            }
        });
        let (subject, inner) = entry_subject();
        native_add(subject, inner, |source| {
            let expander = Expander::new(Some("more")).unwrap();
            expander.set_expanded(true).unwrap();
            source.add(shown(expander.clone())).unwrap();
            Placement {
                container: expander.widget(),
                add: Box::new(move |subject| {
                    let slot = ExpanderSlot::Content;
                    expander.set_child(slot, Some(subject.clone())).unwrap();
                    Box::new(move || expander.set_child(slot, None).unwrap())
                }),
            }
        });
    });
}

#[test]
fn header_bar_and_notebook_admit_through_parent_transitions_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = button_subject();
        native_add(subject, inner, |source| {
            let bar = HeaderBar::new().unwrap();
            source.add(shown(bar.clone())).unwrap();
            Placement {
                container: bar.widget(),
                add: Box::new(move |subject| {
                    let id = bar.pack_start(subject).unwrap();
                    Box::new(move || drop(bar.remove(id).unwrap()))
                }),
            }
        });
        let (subject, inner) = event_box_subject();
        native_add(subject, inner, |source| {
            let notebook = Notebook::new();
            source.add(shown(notebook.clone())).unwrap();
            Placement {
                container: notebook.widget(),
                add: Box::new(move |subject| {
                    let tab = shown(Label::new("tab"));
                    let id = notebook.append_page(subject, &tab).unwrap();
                    assert!(tab.widget_state().get_mapped(), "the tab maps at once");
                    Box::new(move || drop(notebook.remove_page(id).unwrap()))
                }),
            }
        });
    });
}

/// A non-current Notebook page is parented child-invisible: realized but not mapped.
#[test]
fn notebook_second_page_is_realized_but_not_mapped_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = AddWindow::open();
        let notebook = Notebook::new();
        notebook
            .append_page(&shown(Label::new("first")), &shown(Label::new("one")))
            .unwrap();
        fixture.source.add(shown(notebook.clone())).unwrap();
        fixture.present(&notebook.widget());
        let (subject, _) = button_subject();
        let widget = subject.widget_state();
        let log = lifecycle_log(&widget);
        let id = notebook
            .append_page(&subject, &shown(Label::new("two")))
            .unwrap();
        assert!(widget.get_realized() && !widget.get_mapped());
        assert_eq!(take_log(&log), REALIZE_ONLY_ORDER);
        notebook.set_current(id).unwrap();
        assert!(widget.get_mapped(), "selection maps at once");
        assert_eq!(take_log(&log), ["map"]);
        assert!(notebook.take_error().is_none());
        notebook.remove_page(id).unwrap();
        assert!(!widget.get_realized());
        assert_eq!(
            take_log(&log)[..],
            [
                "unmap",
                "unrealize",
                "parent-set",
                "hierarchy-changed",
                "notify::parent"
            ]
        );
    });
}

#[test]
fn search_bar_content_add_realizes_and_maps_under_xvfb() {
    on_scenario_stack(|| {
        let (subject, inner) = button_subject();
        native_add(subject, inner, |source| {
            let bar = SearchBar::new().unwrap();
            source.add(shown(bar.clone())).unwrap();
            bar.set_search_mode(true).unwrap();
            bar.content_box()
                .add(shown(Label::new(FILLER_TEXT)))
                .unwrap();
            Placement {
                container: bar.content_box().widget(),
                add: Box::new(move |subject| {
                    let id = bar.add(subject).unwrap();
                    Box::new(move || bar.remove(id).unwrap())
                }),
            }
        });
    });
}

/// The action area parents rebuilt buttons (realized and mapped in the mapped area) and
/// unparents the replaced ones; it places them by its own bounds, not by allocation.
#[test]
fn dialog_buttons_parent_and_unparent_their_buttons_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = AddWindow::open();
        let dialog = Dialog::new();
        let area = DialogButtons::new(&dialog);
        fixture.source.add(shown(area.clone())).unwrap();
        fixture.source.add(shown(Label::new(FILLER_TEXT))).unwrap();
        fixture.present(&area.widget());
        let bounds = PixelRect::new(
            ACTION_BOUNDS.0,
            ACTION_BOUNDS.1,
            ACTION_BOUNDS.2,
            ACTION_BOUNDS.3,
        )
        .unwrap();
        area.synchronize(bounds, ACTION_METRICS).unwrap();
        let first: Vec<WidgetState> = OwnedWidget::new(area.clone())
            .children()
            .unwrap()
            .iter()
            .map(OwnedWidget::widget_state)
            .collect();
        assert!(!first.is_empty(), "the default dialog has actions");
        for button in &first {
            assert!(
                button.get_realized() && button.get_mapped(),
                "parented at once"
            );
            assert!(button.container_parent().is_some());
        }
        let logs: Vec<_> = first.iter().map(lifecycle_log).collect();
        area.synchronize(bounds, ACTION_METRICS).unwrap();
        for (button, log) in first.iter().zip(&logs) {
            assert!(!button.get_realized() && !button.get_mapped(), "replaced");
            assert!(button.container_parent().is_none());
            assert_eq!(take_log(log), REMOVAL_ORDER);
        }
    });
}

/// MenuShell items appended to a popped-up menu are realized and mapped at once and take a
/// click; removing one unmaps and unrealizes it in GTK order.
#[test]
fn menu_item_appended_to_a_popped_up_menu_maps_and_activates_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = AddWindow::open();
        let anchor = Button::new("Anchor");
        fixture.source.add(shown(anchor.clone())).unwrap();
        fixture.present(&anchor.widget());
        let environment = MenuEnvironment::default();
        environment.set_window_environment(&fixture.runtime.window_environment());
        let menu = Menu::new(&environment).unwrap();
        bind_text_services(&menu.widget());
        let first = MenuItem::new_with_label("First").unwrap();
        first.widget().show().unwrap();
        menu.shell().append(&first).unwrap();
        let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
        bind_text_services(&toplevel.widget());
        menu.popup_at_widget(
            &anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        assert!(
            fixture.settle_until(|| first.widget().get_mapped()),
            "popup maps"
        );
        let before = Request::of(&menu.widget());

        let added = MenuItem::new_with_label("Added later").unwrap();
        added.widget().show().unwrap();
        let widget = added.widget();
        let log = lifecycle_log(&widget);
        let activations = Rc::new(Cell::new(0));
        let sink = activations.clone();
        added.connect_activate(move |_| sink.set(sink.get() + 1));
        menu.shell().append(&added).unwrap();
        assert!(
            widget.get_realized() && widget.get_mapped(),
            "mapped at once"
        );
        assert_eq!(take_log(&log), ADD_ORDER);
        assert_request_grew(before, Request::of(&menu.widget()), "menu");
        let target = added
            .button()
            .get_event_window()
            .expect("item event window");
        assert!(
            fixture.settle_until(|| widget.allocation().height > 1
                && target.is_logically_viewable().unwrap_or(false))
        );
        let row = widget.allocation();
        // The popup grows to the new row in a later layout frame (as GTK's queued resize) and
        // the server applies it after that; a click before then lands beside the small popup.
        assert!(
            fixture.settle_until(|| toplevel.widget().allocation().height >= row.y + row.height),
            "the popup grows to the added row"
        );
        fixture.settle_for(QUIET_PERIOD);
        let id = target.native_window().id().to_string();
        let (x, y) = (
            (row.width / CENTER_DIVISOR).to_string(),
            (row.height / CENTER_DIVISOR).to_string(),
        );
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
        assert!(
            fixture.settle_until(|| activations.get() > 0),
            "click activates"
        );
        fixture.settle_for(QUIET_PERIOD);
        assert_eq!(activations.get(), 1);

        menu.shell().remove(&added).unwrap();
        assert!(
            !widget.get_mapped() && !widget.get_realized(),
            "removal unrealizes"
        );
        let removal = take_log(&log);
        let tail = &removal[removal.len().saturating_sub(REMOVAL_ORDER.len())..];
        assert_eq!(tail, REMOVAL_ORDER, "{removal:?}");
        assert!(target.is_destroyed(), "its event window goes");
    });
}

/// set_relative_to parents the hidden popover to its anchor (gtk_widget_set_parent in
/// _gtk_window_add_popover): signals and realize, no map; clearing it unparents.
#[test]
fn popover_relative_to_parents_and_unparents_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = AddWindow::open();
        let anchor = Button::new("Anchor");
        fixture.source.add(shown(anchor.clone())).unwrap();
        fixture.present(&anchor.widget());
        let popover = Popover::new(None).unwrap();
        let widget = popover.widget();
        let log = lifecycle_log(&widget);
        popover.set_relative_to(Some(&anchor.widget())).unwrap();
        assert!(widget.container_parent().is_some());
        assert!(!widget.get_mapped(), "a hidden popover stays unmapped");
        assert_eq!(take_log(&log), REALIZE_ONLY_ORDER);
        popover.set_relative_to(None).unwrap();
        assert!(widget.container_parent().is_none() && !widget.get_realized());
        assert_eq!(
            take_log(&log),
            [
                "unrealize",
                "parent-set",
                "hierarchy-changed",
                "notify::parent"
            ]
        );
    });
}

/// A combo built around an Entry parents it through a transition: the Entry hears parent-set
/// and notify::parent (no hierarchy-changed outside a toplevel).
#[test]
fn combo_box_model_entry_hears_its_parent_signals() {
    on_scenario_stack(|| {
        let entry = Entry::new("typed").unwrap();
        let log = lifecycle_log(&entry.widget());
        let combo = ComboBoxModel::new_with_entry(ListModel::<String>::new(), entry.clone());
        let combo = combo.unwrap();
        assert_eq!(take_log(&log), DETACHED_PARENT_ORDER);
        let parent = entry.widget().container_parent().expect("parented");
        assert!(same_widget(&parent, &combo.widget()));
    });
}

/// An offscreen toplevel holding a source Box with a Label (an empty Box fails the render).
struct OffscreenAdds {
    host: OffscreenWindow,
    source: WidgetBox,
}

impl OffscreenAdds {
    fn open() -> Self {
        let host = OffscreenWindow::new().expect("offscreen window");
        bind_text_services(&host.widget());
        let source = filled_box();
        host.set_child(Some(&OwnedWidget::new(source.clone())))
            .unwrap();
        Self { host, source }
    }
}

impl Drop for OffscreenAdds {
    fn drop(&mut self) {
        self.host.widget().destroy();
    }
}

/// The offscreen scenario: render the placed container, add the subject synchronously and
/// check realize/map at once in GTK order, the request and a render; then remove it.
fn offscreen_add(
    subject: OwnedWidget,
    inner: Option<WidgetState>,
    place: impl FnOnce(&WidgetBox) -> Placement,
) {
    let fixture = OffscreenAdds::open();
    let widget = subject.widget_state();
    let placement = place(&fixture.source);
    let container = placement.container.clone();
    fixture.host.render().expect("host shows and renders");
    assert!(container.get_mapped(), "the container maps");
    let before = Request::of(&container);
    let log = lifecycle_log(&widget);

    let remove = (placement.add)(&subject);
    assert!(
        widget.get_realized() && widget.get_mapped(),
        "added at once"
    );
    if let Some(inner) = &inner {
        assert!(
            inner.get_realized() && inner.get_mapped(),
            "inner widget: realized {} mapped {} visible {} child-visible {} log {:?}",
            inner.get_realized(),
            inner.get_mapped(),
            inner.is_visible(),
            inner.is_child_visible(),
            log.borrow()
        );
    }
    assert_eq!(take_log(&log), ADD_ORDER, "GTK set_parent order");
    assert_request_grew(before, Request::of(&container), "container");
    fixture
        .host
        .render()
        .expect("host renders the added subject");
    assert!(widget.allocation().width > 1, "{:?}", widget.allocation());

    remove();
    assert!(
        !widget.get_mapped() && !widget.get_realized(),
        "removal unrealizes"
    );
    if let Some(inner) = &inner {
        assert!(!inner.get_mapped() && !inner.get_realized(), "inner widget");
    }
    assert_eq!(take_log(&log), REMOVAL_ORDER, "GTK unparent order");
    fixture
        .host
        .render()
        .expect("host renders without the subject");
}

#[test]
fn box_and_bin_adds_realize_and_map_offscreen() {
    on_scenario_stack(|| {
        for make in [button_subject, entry_subject, event_box_subject] {
            let (subject, inner) = make();
            offscreen_add(subject, inner, box_placement);
        }
        let (subject, inner) = button_subject();
        offscreen_add(subject, inner, |source| {
            let bin = EventBox::new();
            source.add(shown(bin.clone())).unwrap();
            Placement {
                container: bin.widget(),
                add: Box::new(move |subject| {
                    bin.add(subject).unwrap();
                    let subject = subject.clone();
                    Box::new(move || bin.remove(&subject).unwrap())
                }),
            }
        });
    });
}

#[test]
fn bug_two_containers_admit_and_release_through_parent_transitions_offscreen() {
    on_scenario_stack(|| {
        let (subject, inner) = button_subject();
        offscreen_add(subject, inner, |source| {
            let stack = Stack::new();
            source.add(shown(stack.clone())).unwrap();
            Placement {
                container: stack.widget(),
                add: Box::new(move |subject| {
                    let id = stack.add(subject.clone()).unwrap();
                    Box::new(move || stack.remove(id).unwrap())
                }),
            }
        });
        let (subject, inner) = button_subject();
        offscreen_add(subject, inner, |source| {
            let expander = Expander::new(Some("more")).unwrap();
            expander.set_expanded(true).unwrap();
            source.add(shown(expander.clone())).unwrap();
            Placement {
                container: expander.widget(),
                add: Box::new(move |subject| {
                    let slot = ExpanderSlot::Content;
                    expander.set_child(slot, Some(subject.clone())).unwrap();
                    Box::new(move || expander.set_child(slot, None).unwrap())
                }),
            }
        });
        let (subject, inner) = button_subject();
        offscreen_add(subject, inner, |source| {
            let bar = HeaderBar::new().unwrap();
            source.add(shown(bar.clone())).unwrap();
            Placement {
                container: bar.widget(),
                add: Box::new(move |subject| {
                    let id = bar.pack_end(subject).unwrap();
                    Box::new(move || drop(bar.remove(id).unwrap()))
                }),
            }
        });
        let (subject, inner) = entry_subject();
        offscreen_add(subject, inner, |source| {
            let notebook = Notebook::new();
            source.add(shown(notebook.clone())).unwrap();
            Placement {
                container: notebook.widget(),
                add: Box::new(move |subject| {
                    let id = notebook
                        .append_page(subject, &shown(Label::new("tab")))
                        .unwrap();
                    Box::new(move || drop(notebook.remove_page(id).unwrap()))
                }),
            }
        });
    });
}

/// The label of an expander title replaced while mapped is unparented and the new one parented.
#[test]
fn expander_label_replacement_unparents_and_parents_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenAdds::open();
        let expander = Expander::new(Some("old title")).unwrap();
        fixture.source.add(shown(expander.clone())).unwrap();
        fixture.host.render().unwrap();
        let old = expander
            .child(ExpanderSlot::Label)
            .expect("title label")
            .widget_state();
        assert!(old.get_mapped());
        let old_log = lifecycle_log(&old);
        let title = shown(Label::new("new title"));
        let new_log = lifecycle_log(&title.widget_state());
        expander.set_label_widget(Some(title.clone())).unwrap();
        assert_eq!(take_log(&old_log), REMOVAL_ORDER);
        assert_eq!(take_log(&new_log), ADD_ORDER);
        assert!(!old.get_realized() && title.widget_state().get_mapped());
        fixture.host.render().unwrap();
    });
}

/// A revealed Revealer re-allocates and re-renders offscreen, also after losing and regaining
/// its child (allocate_class used to need a native window and refused an empty layout).
#[test]
fn revealer_reallocates_and_rerenders_offscreen_with_and_without_child() {
    on_scenario_stack(|| {
        let fixture = OffscreenAdds::open();
        let revealer = Revealer::new();
        revealer.set_reveal_child(true).unwrap();
        let label = Label::new("revealed");
        revealer.set_child(Some(shown(label.clone()))).unwrap();
        fixture.source.add(shown(revealer.clone())).unwrap();
        fixture.host.render().expect("first render");
        assert!(revealer.widget().get_realized() && label.widget().get_mapped());
        label.set_text("revealed with a longer text").unwrap();
        revealer.widget().queue_resize().unwrap();
        let rendered = fixture.host.render();
        assert!(
            rendered.is_ok(),
            "re-allocation with a child: {rendered:?}, class error {:?}",
            revealer.take_class_error()
        );
        assert!(revealer.take_class_error().is_none());
        let child = revealer.child().expect("revealer child");
        revealer.remove(child.id).unwrap();
        assert!(!label.widget().get_realized());
        fixture
            .host
            .render()
            .expect("re-allocation without a child");
        assert!(revealer.take_class_error().is_none());
        revealer
            .set_child(Some(shown(Label::new("again"))))
            .unwrap();
        let again = revealer.child().expect("new child").widget;
        assert!(
            again.get_realized() && again.get_mapped(),
            "set_child maps at once"
        );
        fixture
            .host
            .render()
            .expect("re-allocation with a new child");
        assert!(revealer.take_class_error().is_none());
    });
}

/// GTK points: windowless allocations are window relative (translation subtracts them), and a
/// windowed EventBox adds its window position for its descendants.
fn assert_gtk_translations(
    root: &WidgetState,
    outer: &WidgetState,
    button: &WidgetState,
    event_box: &WidgetState,
    boxed: &WidgetState,
) {
    let (b, o, e, l) = (
        button.allocation(),
        outer.allocation(),
        event_box.allocation(),
        boxed.allocation(),
    );
    assert!(
        o.x > 0 && b.x > o.x,
        "nested offsets are non-zero: {o:?} {b:?}"
    );
    let translate = |from: &WidgetState, to: &WidgetState, x: i32, y: i32| {
        from.translate_coordinates(to, x, y)
            .unwrap()
            .expect("common ancestor")
    };
    assert_eq!(translate(button, root, 1, 2), (b.x + 1, b.y + 2));
    assert_eq!(translate(button, outer, 0, 0), (b.x - o.x, b.y - o.y));
    assert_eq!(translate(outer, button, 0, 0), (o.x - b.x, o.y - b.y));
    assert_eq!(translate(boxed, root, 0, 0), (e.x + l.x, e.y + l.y));
    assert_eq!(
        translate(boxed, button, 3, 4),
        (e.x + l.x + 3 - b.x, e.y + l.y + 4 - b.y)
    );
    assert_eq!(
        translate(button, boxed, 0, 0),
        (b.x - e.x - l.x, b.y - e.y - l.y)
    );
    assert_eq!(translate(event_box, root, 0, 0), (e.x, e.y));
}

/// Outer Box (bordered) > inner Box (bordered) > Button, and beside the inner Box a visible
/// EventBox holding a Label; returns the outer Box, inner Button, EventBox and Label.
fn translation_tree(source: &WidgetBox) -> (WidgetState, WidgetState, WidgetState, WidgetState) {
    let outer = filled_box();
    outer.set_border_width(OUTER_BORDER).unwrap();
    let inner = filled_box();
    inner.set_border_width(INNER_BORDER).unwrap();
    let button = Button::new("deep");
    button.widget().show_all().unwrap();
    inner.add(OwnedWidget::new(button.clone())).unwrap();
    outer.add(OwnedWidget::new(inner)).unwrap();
    let event_box = EventBox::new();
    event_box.set_visible_window(true).unwrap();
    let label = Label::new("boxed");
    event_box.add(&shown(label.clone())).unwrap();
    outer.add(shown(event_box.clone())).unwrap();
    source.add(OwnedWidget::new(outer.clone())).unwrap();
    (
        outer.widget(),
        button.widget().clone(),
        event_box.widget(),
        label.widget().clone(),
    )
}

#[test]
fn translate_coordinates_uses_window_coordinates_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenAdds::open();
        let (outer, button, event_box, label) = translation_tree(&fixture.source);
        fixture.host.render().unwrap();
        let root = fixture.host.widget();
        assert_gtk_translations(&root, &outer, &button, &event_box, &label);
        let lone = Label::new("unparented");
        assert_eq!(
            lone.widget().translate_coordinates(&root, 0, 0).unwrap(),
            None
        );
    });
}

/// Under Xvfb the EventBox window really sits at its allocation, and a click at the translated
/// center of the nested windowless Button reaches it.
#[test]
fn translate_coordinates_matches_native_windows_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = AddWindow::open();
        let (outer, button, event_box, label) = translation_tree(&fixture.source);
        fixture.present(&button);
        assert!(fixture.settle_until(|| label.allocation().width > 1));
        let root = fixture.toplevel();
        assert_gtk_translations(&root, &outer, &button, &event_box, &label);
        let window = event_box.get_window().expect("visible window");
        let position = fixture
            .runtime
            .context()
            .wait_future(window.get_position(), NATIVE_TIMEOUT)
            .expect("position query finishes")
            .expect("position of a live window");
        let allocation = event_box.allocation();
        assert_eq!(position, (f64::from(allocation.x), f64::from(allocation.y)));
        let presses = press_counter(&button);
        fixture.click_at(fixture.center_of(&button));
        assert!(
            fixture.settle_until(|| presses.get() == 1),
            "the click lands"
        );
        fixture.settle_for(QUIET_PERIOD);
        assert_eq!(presses.get(), 1);
    });
}
