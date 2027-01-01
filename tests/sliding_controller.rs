//! Verify the public SlidingController against real MenuItem state and input.
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload as P, GdkEventPoint, GdkEventType as E, GdkPointerEvent,
    GdkScrollDirection,
};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::{Menu, MenuEnvironment, MenuItem, SeparatorMenuItem, SlidingController};
use std::{cell::Cell, rc::Rc};

fn layout(row: &SlidingController) {
    row.widget().show_all().unwrap();
    row.widget()
        .size_allocate(GdkRectangle {
            x: 13,
            y: 5,
            width: 406,
            height: 41,
        })
        .unwrap();
}
fn send(row: &SlidingController, kind: E, payload: P) -> bool {
    let mut event = GdkEvent::new(kind);
    event.set_payload(payload).unwrap();
    row.widget().emit_event(&event, true)
}
fn click(row: &SlidingController, from: f64, to: f64) {
    let pointer = |x| GdkPointerEvent {
        position: GdkEventPoint { x, y: 20. },
        ..Default::default()
    };
    assert!(send(
        row,
        E::ButtonPress,
        P::Button {
            pointer: pointer(from),
            button: 1
        }
    ));
    assert!(send(
        row,
        E::MotionNotify,
        P::Motion {
            pointer: pointer(to),
            is_hint: false
        }
    ));
    assert!(send(
        row,
        E::ButtonRelease,
        P::Button {
            pointer: pointer(to),
            button: 1
        }
    ));
}
fn key(row: &SlidingController, name: &str) {
    assert!(
        send(
            row,
            E::KeyPress,
            P::Key {
                keyval: hex_toolkit::keysym::keyval_from_name(name),
                hardware_keycode: 0,
                group: 0,
                state: 0,
                time: 100,
                text: vec![],
                is_modifier: false
            }
        ),
        "unhandled {name}"
    );
}
fn wheel(row: &SlidingController, delta: f64) {
    assert!(send(
        row,
        E::Scroll,
        P::Scroll {
            pointer: Default::default(),
            direction: GdkScrollDirection::Smooth,
            delta: GdkEventPoint { x: 0., y: delta },
            is_stop: false
        }
    ));
}

#[test]
fn chosen_row_survives_reordering_and_tracks_eligibility() {
    let bar = SlidingController::new(&MenuEnvironment::default());
    let a = bar.append("One").unwrap();
    let b = bar.append("Two").unwrap();
    let c = bar.append("Three").unwrap();
    layout(&bar);
    assert_eq!(bar.selected().unwrap().id(), a.id());
    let hits = Rc::new(Cell::new(0));
    let n = hits.clone();
    bar.connect_changed(move |_| n.set(n.get() + 1));
    bar.select(&b).unwrap();
    bar.select(&b).unwrap();
    assert_eq!(hits.get(), 1);
    bar.shell().remove(&a).unwrap();
    assert_eq!(bar.selected().unwrap().id(), b.id());
    b.widget().set_sensitive(false).unwrap();
    assert_eq!(bar.selected().unwrap().id(), c.id());
    c.widget().hide().unwrap();
    assert!(bar.selected().is_none());
    assert!(bar.select(&a).is_err());
    assert!(bar.select(&b).is_err());
}

#[test]
fn attaching_a_menu_to_a_selected_segment_moves_the_selection() {
    let env = MenuEnvironment::default();
    let bar = SlidingController::new(&env);
    let a = bar.append("Files").unwrap();
    let b = bar.append("Recent").unwrap();
    let menu = Menu::new(&env).unwrap();
    a.set_submenu(Some(&menu)).unwrap();
    assert!(!a.is_selectable());
    assert_eq!(bar.selected().unwrap().id(), b.id());
    a.set_submenu(None).unwrap();
    bar.select(&a).unwrap();
    assert_eq!(bar.selected().unwrap().id(), a.id());
}

#[test]
fn only_populated_menus_reserve_a_chevron() {
    let env = MenuEnvironment::default();
    let commands = SlidingController::menu_bar(&env);
    let menu = Menu::new(&env).unwrap();
    let export = commands.append_menu("Export", &menu).unwrap();
    menu.shell()
        .append(&SeparatorMenuItem::new().unwrap().menu_item())
        .unwrap();
    menu.widget().show_all().unwrap();
    layout(&commands);
    let width = || commands.widget().get_preferred_size().unwrap().1.width;
    let empty = width();
    assert!(!export.is_selectable());
    let png = MenuItem::new_with_label("PNG").unwrap();
    menu.shell().append(&png).unwrap();
    png.widget().show_all().unwrap();
    assert!(export.is_selectable());
    assert!(width() > empty);
    png.widget().hide().unwrap();
    assert_eq!(width(), empty);
    png.widget().show().unwrap();
    menu.shell().remove(&png).unwrap();
    assert!(!export.is_selectable());
    assert_eq!(width(), empty);
    assert!(commands.selected().is_none());
}

#[test]
fn drag_wheel_and_keyboard_skip_disabled_choices() {
    let row = SlidingController::new(&MenuEnvironment::default());
    let a = row.append("One").unwrap();
    row.append("Two")
        .unwrap()
        .widget()
        .set_sensitive(false)
        .unwrap();
    let c = row.append("Three").unwrap();
    let d = row.append("Four").unwrap();
    layout(&row);
    click(&row, 50., 250.);
    assert_eq!(row.selected().unwrap().id(), c.id());
    key(&row, "Left");
    assert_eq!(row.selected().unwrap().id(), a.id());
    wheel(&row, 0.6);
    assert_eq!(row.selected().unwrap().id(), a.id());
    wheel(&row, 0.55);
    assert_eq!(row.selected().unwrap().id(), c.id());
    wheel(&row, 3.);
    assert_eq!(row.selected().unwrap().id(), d.id());
    row.widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    layout(&row);
    assert!(a.widget().allocation().x > d.widget().allocation().x);
    key(&row, "Right");
    assert_eq!(row.selected().unwrap().id(), c.id());
}

#[test]
fn direct_command_activates_once_and_never_on_drag_across_commands() {
    let row = SlidingController::menu_bar(&MenuEnvironment::default());
    let undo = row.append("Undo").unwrap();
    row.append("Redo").unwrap();
    layout(&row);
    let hits = Rc::new(Cell::new(0));
    let n = hits.clone();
    undo.connect_activate(move |_| n.set(n.get() + 1));
    click(&row, 50., 350.);
    assert_eq!(hits.get(), 0);
    click(&row, 50., 50.);
    assert_eq!(hits.get(), 1);
    assert!(row.selected().is_none());
    key(&row, "Return");
    assert_eq!(hits.get(), 2);
}

#[test]
#[ignore = "uses xdotool on an isolated X11 display"]
fn native_stacked_input() {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;
    use hex_toolkit::widget_object::OwnedWidget;
    use hex_toolkit::{box_layout::BoxOrientation, widget_box::WidgetBox};
    use std::time::{Duration, Instant};

    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["sliding-controller-test".into()];
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut args), timeout)
            .unwrap()
    );
    let win = hex_toolkit::Window::with_environment(&runtime.window_environment()).unwrap();
    win.set_accept_focus(false); // Xvfb has no window manager to grant focus.
    win.set_default_size(600, 152);
    let env = MenuEnvironment::default();
    env.set_window_environment(&runtime.window_environment());
    env.set_popup_delay_milliseconds(0);

    let selector = SlidingController::new(&env);
    for label in ["Library", "Edit", "Compare", "Slideshow"] {
        selector.append(label).unwrap();
    }
    let commands = SlidingController::menu_bar(&env);
    let undo = commands.append("Undo").unwrap();
    let menu = Menu::new(&env).unwrap();
    let png = MenuItem::new_with_label("PNG").unwrap();
    menu.shell().append(&png).unwrap();
    png.widget().show_all().unwrap();
    let export = commands.append_menu("Export", &menu).unwrap();
    let count = Rc::new(Cell::new(0));
    let n = count.clone();
    undo.connect_activate(move |_| n.set(n.get() + 1));
    let changes = Rc::new(Cell::new(0));
    let n = changes.clone();
    selector.connect_changed(move |_| n.set(n.get() + 1));
    let root = WidgetBox::new(BoxOrientation::Vertical, 0);
    for row in [&selector, &commands] {
        root.pack_start(OwnedWidget::new(row.clone()), true, true, 0)
            .unwrap();
    }
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    win.widget().show_all().unwrap();
    let wait = |what: &str, condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < timeout, "timed out waiting for {what}");
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    wait("mapping", &|| export.widget().get_mapped());
    let id = win
        .widget()
        .get_window()
        .unwrap()
        .native_window()
        .id()
        .to_string();
    let run = |args: &[&str]| {
        assert!(
            std::process::Command::new("xdotool")
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    run(&[
        "mousemove",
        "--window",
        &id,
        "36",
        "36",
        "click",
        "--repeat",
        "3",
        "--delay",
        "8",
        "5",
    ]);
    wait("wheel selection", &|| {
        selector.selected().unwrap().get_label().unwrap().unwrap() == "Slideshow"
    });
    assert_eq!(changes.get(), 1);
    run(&[
        "mousemove",
        "--window",
        &id,
        "532",
        "36",
        "mousedown",
        "1",
        "mousemove",
        "--window",
        &id,
        "220",
        "36",
        "mouseup",
        "1",
    ]);
    wait("drag to Edit", &|| {
        selector.selected().unwrap().get_label().unwrap().unwrap() == "Edit"
    });
    run(&["mousemove", "--window", &id, "90", "120", "click", "1"]);
    wait("direct command", &|| count.get() == 1);
    run(&["mousemove", "--window", &id, "470", "120", "click", "1"]);
    wait("opening Export", &|| menu.widget().get_mapped());
    assert_eq!(
        selector.selected().unwrap().get_label().unwrap().unwrap(),
        "Edit"
    );
    menu.shell().cancel().unwrap();
    wait("closing Export", &|| !menu.widget().get_mapped());
    assert_eq!(count.get(), 1);
    assert_eq!(changes.get(), 2);
    win.widget().destroy();
    assert_eq!(
        changes.get(),
        2,
        "teardown must not select a different context"
    );
}
