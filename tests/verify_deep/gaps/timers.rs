//! Module: hex_toolkit.tests.verify_deep.gaps.timers
//! Purpose: Verify that GTK 3.24 timeouts run on the default main context without the caller
//! binding a loop: gesture timers, tooltips, the SearchEntry delay, the Button activate
//! timeout and submenu delays; plus GtkListBox focus, gtk-keynav-cursor-only and exact GDK
//! event masks of widget child windows with real scroll routing.
//! Created: 2026-11-17
//! Architecture: Scenes come from the d01 harness (gtk_init on Xvfb through the public API,
//! XTEST input, settling by plain MainContext iterations) and the d05 menu scene; nothing here
//! creates or binds a MainLoop except the scenario that runs an Application's own loop.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, Scene, named_event_box};
use crate::deep_d05_harness::{MenuScene, append_item};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::application::{Application, ApplicationRuntime};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gesture::{GestureLongPress, GestureMultiPress};
use hex_toolkit::list_box::{ListBox, ListBoxRow};
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::search_entry::{SearchEntry, SearchEntryChangeReason};
use hex_toolkit::settings::SettingValue;
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::{Button, Label, WidgetEventKind, WidgetFocusDirection, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const BOX_WIDTH: i32 = 160;
const BOX_HEIGHT: i32 = 90;
const PRESS_X: i32 = 20;
const PRESS_Y: i32 = 30;
/// GTK's smallest long-press delay factor (default long-press time 500 ms).
const QUICK_LONG_PRESS: f64 = 0.5;
/// GtkSearchEntry's search-changed delay and GtkButton's ACTIVATE_TIMEOUT.
const SEARCH_DELAY: Duration = Duration::from_millis(150);
const ACTIVATE_TIMEOUT: Duration = Duration::from_millis(250);
/// GtkMenu's default gtk-menu-popup-delay.
const SUBMENU_DELAY: Duration = Duration::from_millis(225);
/// A plain source on the default loop, far below any settle deadline.
const PLAIN_TIMEOUT_MS: u64 = 20;
const ROW_HEIGHT: i32 = 30;
/// Rows map slowly under Xvfb (one native round trip set each), so the lists stay short.
const SCROLL_ROWS: usize = 5;
const VIEW_WIDTH: i32 = 150;
const VIEW_HEIGHT: i32 = 70;
const KEYNAV_CURSOR_ONLY: &str = "gtk-keynav-cursor-only";

fn owned<T: hex_toolkit::widget_object::WidgetObject + Clone + 'static>(widget: &T) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

fn focus_name(window: &Window) -> Option<String> {
    window
        .get_focus()
        .map(|focus| focus.widget_state().get_name().to_string())
}

/// Presses a key chord and waits until the named widget holds the window focus.
fn step(scene: &Scene, chord: &str, expected: &str) {
    scene.key(chord);
    assert!(
        scene.settle_until(|| focus_name(&scene.window).as_deref() == Some(expected)),
        "{chord} should focus {expected}, focus is {:?}",
        focus_name(&scene.window)
    );
}

fn named_button(name: &str) -> Button {
    let button = Button::new(name);
    button.widget().set_name(Some(name)).unwrap();
    button
}

/// A list box of labelled rows whose row widgets carry the given names.
fn named_rows(names: &[&str]) -> (ListBox, Vec<ListBoxRow>) {
    let list = ListBox::new();
    list.widget().set_name(Some("list")).unwrap();
    let rows = names
        .iter()
        .map(|name| {
            let label = Label::new(*name);
            label.widget().set_size_request(-1, ROW_HEIGHT).unwrap();
            let row = list.insert(owned(&label), -1).unwrap();
            row.widget().set_name(Some(name)).unwrap();
            row
        })
        .collect();
    (list, rows)
}

fn column(widgets: &[OwnedWidget]) -> WidgetBox {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    for widget in widgets {
        column.add(widget.clone()).unwrap();
    }
    column
}

fn same(left: &ListBoxRow, right: Option<ListBoxRow>) -> bool {
    right.is_some_and(|right| right.same_row(left))
}

#[test]
fn the_runtime_default_loop_runs_in_plain_context_iterations_and_other_loops() {
    let runtime = ApplicationRuntime::default();
    let context = runtime.context();
    let default = context
        .default_main_loop()
        .expect("the runtime binds gtk_main's loop");
    let fired = Rc::new(Cell::new(0));
    let sink = fired.clone();
    runtime
        .main_loop()
        .timeout_add(PLAIN_TIMEOUT_MS, move || {
            sink.set(sink.get() + 1);
            false
        })
        .unwrap();
    assert!(
        crate::fixture::pump_until(&context, || fired.get() == 1),
        "a plain context iteration dispatches the default loop's due timeout"
    );
    // Another loop on the context (an Application's) also runs and waits for those sources.
    let application = Application::new(None, &runtime).unwrap();
    let sink = fired.clone();
    default
        .timeout_add(PLAIN_TIMEOUT_MS, move || {
            sink.set(sink.get() + 1);
            false
        })
        .unwrap();
    let other = application.main_loop();
    let deadline = Instant::now() + crate::deep_d01_harness::SETTLE_DEADLINE;
    while fired.get() < 2 && Instant::now() < deadline {
        other.main_iteration_do(true).unwrap();
    }
    assert_eq!(
        fired.get(),
        2,
        "a blocking turn of another loop wakes for it"
    );
}

#[test]
fn a_long_press_fires_under_gtk_init_without_a_bound_loop() {
    on_scenario_stack(|| {
        let target = named_event_box("target", BOX_WIDTH, BOX_HEIGHT);
        let scene = Scene::open(&owned(&target));
        let long_press = GestureLongPress::new(&target.widget()).unwrap();
        long_press.set_delay_factor(QUICK_LONG_PRESS).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        long_press.connect_long_pressed(move |point| {
            sink.push(&format!("pressed:{}:{}", point.x, point.y));
        });
        let start = scene.point_in(&target.widget(), PRESS_X, PRESS_Y);
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| log.len() == 1),
            "the long-press timeout fires on the default loop: {:?}",
            log.names()
        );
        scene.release(PRIMARY_BUTTON);
        assert_eq!(log.names(), [format!("pressed:{PRESS_X}:{PRESS_Y}")]);
    });
}

#[test]
fn a_long_press_fires_while_an_application_loop_iterates() {
    on_scenario_stack(|| {
        let target = named_event_box("target", BOX_WIDTH, BOX_HEIGHT);
        let scene = Scene::open(&owned(&target));
        let application = Application::new(None, &scene.runtime).unwrap();
        let long_press = GestureLongPress::new(&target.widget()).unwrap();
        long_press.set_delay_factor(QUICK_LONG_PRESS).unwrap();
        let fired = Rc::new(Cell::new(false));
        let sink = fired.clone();
        long_press.connect_long_pressed(move |_| sink.set(true));
        scene.press_at(scene.center_of(&target.widget()), PRIMARY_BUTTON);
        let main_loop = application.main_loop();
        let deadline = Instant::now() + crate::deep_d01_harness::SETTLE_DEADLINE;
        while !fired.get() && Instant::now() < deadline {
            main_loop.main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(3));
        }
        scene.release(PRIMARY_BUTTON);
        assert!(
            fired.get(),
            "g_application_run's loop runs the gesture timeout"
        );
    });
}

#[test]
fn multi_press_stopped_fires_after_the_double_click_time() {
    on_scenario_stack(|| {
        let target = named_event_box("target", BOX_WIDTH, BOX_HEIGHT);
        let scene = Scene::open(&owned(&target));
        let gesture = GestureMultiPress::new(&target.widget()).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        gesture.connect_pressed(move |press| sink.push(&format!("pressed:{}", press.count)));
        let sink = log.clone();
        gesture.connect_released(move |press| sink.push(&format!("released:{}", press.count)));
        let sink = log.clone();
        gesture
            .gesture()
            .connect_stopped(move |_| sink.push("stopped"));
        scene.click(&target.widget());
        assert!(
            scene.settle_until(|| log.names().iter().any(|name| name == "stopped")),
            "the double-click timeout stops the gesture: {:?}",
            log.names()
        );
        assert_eq!(log.names(), ["pressed:1", "released:1", "stopped"]);
    });
}

#[test]
fn hovering_shows_the_gtk_init_display_tooltip_and_leaving_hides_it() {
    on_scenario_stack(|| {
        let tipped = named_button("tipped");
        let plain = named_button("plain");
        tipped.widget().set_tooltip_text(Some("the tip")).unwrap();
        let content = column(&[owned(&tipped), owned(&plain)]);
        let scene = Scene::open(&owned(&content));
        let events = scene.events();
        assert!(
            events.tooltip_service().is_none(),
            "nothing installed by hand"
        );
        let log = NameLog::default();
        let sink = log.clone();
        tipped
            .widget()
            .connect_query_tooltip(move |query| {
                sink.push(&format!("query:keyboard={}", query.keyboard));
                false
            })
            .unwrap();
        let display = scene.toplevel().get_display().unwrap();
        scene.move_to(scene.center_of(&plain.widget()));
        scene.settle_for(QUIET_PERIOD);
        scene.move_to(scene.center_of(&tipped.widget()));
        let visible = || {
            events
                .display_tooltip_service(&display)
                .is_some_and(|service| service.is_visible())
        };
        assert!(
            scene.settle_until(visible),
            "the hover timeout shows the display tooltip: {:?}",
            events
                .display_tooltip_service(&display)
                .and_then(|service| service.take_error())
        );
        let service = events.display_tooltip_service(&display).unwrap();
        assert!(
            service
                .tooltip_widget()
                .is_some_and(|widget| &*widget.get_name() == "tipped")
        );
        assert_eq!(service.tooltip().label().text(), "the tip");
        assert!(log.count("query:keyboard=false") >= 1, "{:?}", log.names());
        scene.move_to(scene.center_of(&plain.widget()));
        assert!(
            scene.settle_until(|| !service.is_visible()),
            "leaving for a widget without a tooltip hides it"
        );
    });
}

/// A SearchEntry on a monotonic clock recording when its text and search-changed happen.
struct SearchProbe {
    search: SearchEntry,
    changed_at: Rc<RefCell<Vec<Instant>>>,
    searched_at: Rc<RefCell<Vec<Instant>>>,
}

impl SearchProbe {
    fn new() -> Self {
        let origin = Instant::now();
        let search = SearchEntry::new(move || {
            u64::try_from(origin.elapsed().as_nanos()).expect("test clock fits")
        })
        .unwrap();
        search.widget().set_name(Some("search")).unwrap();
        let changed_at = Rc::new(RefCell::new(Vec::new()));
        let sink = changed_at.clone();
        search
            .entry()
            .editable()
            .connect_text_changed(move |_| sink.borrow_mut().push(Instant::now()));
        let searched_at = Rc::new(RefCell::new(Vec::new()));
        let sink = searched_at.clone();
        search.connect_search_changed(move |reason| {
            if matches!(reason, SearchEntryChangeReason::Deadline(_)) {
                sink.borrow_mut().push(Instant::now());
            }
        });
        Self {
            search,
            changed_at,
            searched_at,
        }
    }

    /// Waits for the delayed search-changed and returns its delay after the text change.
    fn delay(&self, scene: &Scene) -> Duration {
        assert!(
            scene.settle_until(|| self.searched_at.borrow().len() == 1),
            "search-changed follows the delay"
        );
        let changed = *self.changed_at.borrow().last().expect("text changed");
        self.searched_at.borrow()[0].duration_since(changed)
    }
}

#[test]
fn search_changed_fires_after_the_delay_of_typed_text() {
    on_scenario_stack(|| {
        let probe = SearchProbe::new();
        let scene = Scene::open(&owned(&probe.search));
        scene.focus_native();
        probe.search.widget().grab_focus().unwrap();
        scene.key("a");
        let delay = probe.delay(&scene);
        assert_eq!(probe.search.entry().get_text().unwrap(), "a");
        assert!(delay >= SEARCH_DELAY, "fired {delay:?} after the change");
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            probe.searched_at.borrow().len(),
            1,
            "one emission per change"
        );
    });
}

#[test]
fn search_changed_follows_text_set_before_the_entry_saw_any_event() {
    on_scenario_stack(|| {
        let probe = SearchProbe::new();
        let scene = Scene::open(&owned(&probe.search));
        probe.search.entry().set_text("query").unwrap();
        let delay = probe.delay(&scene);
        assert!(delay >= SEARCH_DELAY, "fired {delay:?} after the change");
    });
}

#[test]
fn a_programmatic_button_activation_clicks_after_the_activate_timeout() {
    on_scenario_stack(|| {
        let button = named_button("button");
        let scene = Scene::open(&owned(&button));
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let sink = clicks.clone();
        button
            .connect_clicked(move |_| sink.borrow_mut().push(Instant::now()))
            .unwrap();
        let started = Instant::now();
        assert!(button.widget().activate().unwrap());
        assert!(clicks.borrow().is_empty(), "the button is held down first");
        assert!(
            scene.settle_until(|| clicks.borrow().len() == 1),
            "the activate timeout releases it with a click"
        );
        let delay = clicks.borrow()[0].duration_since(started);
        assert!(
            delay >= ACTIVATE_TIMEOUT,
            "clicked {delay:?} after activate"
        );
    });
}

#[test]
fn hovering_an_item_pops_its_submenu_up_after_the_menu_delay() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["Plain", "More"]);
        let submenu = scene.new_menu();
        append_item(&submenu.shell(), "child");
        items[1].set_submenu(Some(&submenu)).unwrap();
        scene.popup_below_anchor(&menu);
        scene.hover_item(&items[0]);
        scene.scene.settle_for(QUIET_PERIOD);
        let hovered = Instant::now();
        scene.hover_item(&items[1]);
        scene.wait_shown(&submenu);
        let delay = hovered.elapsed();
        assert!(
            delay >= SUBMENU_DELAY,
            "submenu shown {delay:?} after hover"
        );
    });
}

#[test]
fn tab_enters_a_list_box_at_its_selected_row_and_walks_its_rows() {
    on_scenario_stack(|| {
        let before = named_button("before");
        let after = named_button("after");
        let (list, rows) = named_rows(&["r0", "r1"]);
        let content = column(&[owned(&before), owned(&list), owned(&after)]);
        let scene = Scene::open(&owned(&content));
        scene.focus_native();
        list.select_row(Some(&rows[1])).unwrap();
        before.widget().grab_focus().unwrap();
        step(&scene, "Tab", "r1");
        step(&scene, "Tab", "after");
        list.select_row(Some(&rows[0])).unwrap();
        step(&scene, "shift+Tab", "r0");
        step(&scene, "Tab", "r1");
        assert!(
            same(&rows[1], list.selected_row()),
            "focusing a row selects it"
        );
        step(&scene, "Up", "r0");
        // gtk_list_box_focus directly: Down moves to the next row, Up past the top rings the
        // bell and keeps the focus (keynav-failed TRUE).
        assert!(
            list.widget()
                .child_focus(WidgetFocusDirection::Down)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("r1"));
        rows[0].widget().grab_focus().unwrap();
        assert!(list.widget().child_focus(WidgetFocusDirection::Up).unwrap());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("r0"));
        step(&scene, "shift+Tab", "before");
    });
}

#[test]
fn tab_without_a_selection_enters_the_first_row_and_stops_on_row_headers() {
    on_scenario_stack(|| {
        let before = named_button("before");
        let after = named_button("after");
        let (list, _rows) = named_rows(&["r0", "r1"]);
        let header = named_button("header");
        let header_body = owned(&header);
        list.set_header_func(Some(Rc::new(
            move |row: &ListBoxRow, _: Option<&ListBoxRow>| {
                if row.index() == 1 && row.header().is_none() {
                    row.set_header(Some(header_body.clone())).unwrap();
                }
            },
        )))
        .unwrap();
        let content = column(&[owned(&before), owned(&list), owned(&after)]);
        let scene = Scene::open(&owned(&content));
        scene.focus_native();
        before.widget().grab_focus().unwrap();
        step(&scene, "Tab", "r0");
        step(&scene, "Tab", "header");
        step(&scene, "Tab", "r1");
        step(&scene, "shift+Tab", "header");
        step(&scene, "shift+Tab", "r0");
        step(&scene, "shift+Tab", "before");
        // Entering backward without a selection focuses the last row.
        list.unselect_all().unwrap();
        after.widget().grab_focus().unwrap();
        step(&scene, "shift+Tab", "r1");
    });
}

#[test]
fn keynav_cursor_only_lets_arrows_fail_like_tab() {
    on_scenario_stack(|| {
        let target = named_button("target");
        let (list, rows) = named_rows(&["r0"]);
        let content = column(&[owned(&target), owned(&list)]);
        let scene = Scene::open(&owned(&content));
        let widget: WidgetState = target.widget().clone();
        let settings = widget
            .bound_settings()
            .unwrap()
            .expect("gtk_init binds the display settings");
        for direction in [WidgetFocusDirection::Up, WidgetFocusDirection::Right] {
            assert!(
                widget.keynav_failed(direction).unwrap(),
                "{direction:?} bells"
            );
        }
        scene.focus_native();
        rows[0].widget().grab_focus().unwrap();
        assert!(
            list.widget().child_focus(WidgetFocusDirection::Up).unwrap(),
            "the list's top edge rings the bell and keeps the focus"
        );
        settings
            .set_property(KEYNAV_CURSOR_ONLY, SettingValue::Boolean(true))
            .unwrap();
        for direction in [
            WidgetFocusDirection::Up,
            WidgetFocusDirection::Down,
            WidgetFocusDirection::Left,
            WidgetFocusDirection::Right,
            WidgetFocusDirection::TabForward,
        ] {
            assert!(
                !widget.keynav_failed(direction).unwrap(),
                "{direction:?} moves on with cursor-only navigation"
            );
        }
        assert!(
            !list.widget().child_focus(WidgetFocusDirection::Up).unwrap(),
            "with cursor-only navigation the edge lets the focus leave"
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("r0"));
        settings
            .set_property(KEYNAV_CURSOR_ONLY, SettingValue::Boolean(false))
            .unwrap();
    });
}

#[test]
fn child_windows_select_exactly_the_events_their_widgets_ask_for() {
    on_scenario_stack(|| {
        let button = named_button("button");
        let (list, _rows) = named_rows(&["r0", "r1"]);
        let viewport = Viewport::new(None, None);
        let inner = Label::new("inside");
        viewport.set_child(Some(owned(&inner))).unwrap();
        let content = column(&[owned(&button), owned(&list), owned(&viewport)]);
        let scene = Scene::open(&owned(&content));
        assert!(scene.settle_until(|| viewport.get_bin_window().is_some()));
        let pointer = GdkEventMask::BUTTON_PRESS
            .union(GdkEventMask::BUTTON_RELEASE)
            .union(GdkEventMask::ENTER_NOTIFY)
            .union(GdkEventMask::LEAVE_NOTIFY);
        let input = button.get_event_window().expect("button input window");
        assert_eq!(
            input.get_events(),
            button.widget().get_events().union(pointer),
            "GtkButton's input window: the widget's events and its pointer events"
        );
        let list_window = list.widget().get_window().expect("list box window");
        assert_eq!(
            list_window.get_events(),
            list.widget()
                .get_events()
                .union(pointer)
                .union(GdkEventMask::POINTER_MOTION)
        );
        for window in [&input, &list_window] {
            assert!(!window.get_events().contains(GdkEventMask::SCROLL));
        }
        let outer = viewport.widget().get_window().expect("viewport window");
        assert_eq!(
            outer.get_events(),
            viewport.widget().get_events().union(GdkEventMask::SCROLL),
            "gtk_viewport_realize adds scroll to the outer window only"
        );
        assert_eq!(
            viewport.get_bin_window().unwrap().get_events(),
            viewport.widget().get_events()
        );
        assert_eq!(
            viewport.get_view_window().unwrap().get_events(),
            GdkEventMask::default()
        );
    });
}

#[test]
fn a_wheel_over_a_list_box_row_scrolls_the_viewport_without_reaching_the_list() {
    on_scenario_stack(|| {
        let names: Vec<String> = (0..SCROLL_ROWS).map(|row| format!("r{row}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (list, rows) = named_rows(&names);
        let viewport = Viewport::new(None, None);
        viewport.set_child(Some(owned(&list))).unwrap();
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled.add(owned(&viewport)).unwrap();
        scrolled
            .widget()
            .set_size_request(VIEW_WIDTH, VIEW_HEIGHT)
            .unwrap();
        let scene = Scene::open(&owned(&scrolled));
        let log = NameLog::default();
        for (label, widget) in [
            ("list", list.widget()),
            ("viewport", viewport.widget()),
            ("scrolled", scrolled.widget()),
        ] {
            let sink = log.clone();
            widget
                .connect_specific_event(WidgetEventKind::Scroll, move |_| {
                    sink.push(label);
                    false
                })
                .unwrap();
        }
        let adjustment = scrolled.vadjustment();
        assert!(scene.settle_until(|| adjustment.get_upper() > adjustment.get_page_size()));
        let start = adjustment.get_value();
        let point = scene.center_of(&rows[0].widget());
        scene.scroll_at(point, false);
        assert!(
            scene.settle_until(|| adjustment.get_value() > start),
            "the wheel scrolls the view: {:?}",
            log.names()
        );
        assert_eq!(
            log.names(),
            ["viewport", "scrolled"],
            "the list window selects no scroll; GDK picks the viewport's outer window"
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.len(), 2, "one wheel step, one scroll event");
    });
}
