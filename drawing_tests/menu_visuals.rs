//! Native Classic popup and row layout.
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem, SeparatorMenuItem};
use hex_toolkit::menu_button::{MenuButton, MenuButtonDirection};
use hex_toolkit::theme::{StyleEngine, Theme, set_theme};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;

fn options(env: &MenuEnvironment) -> (Menu, MenuItem, MenuItem) {
    let menu = Menu::new(env).unwrap();
    menu.set_reserve_toggle_size(false).unwrap();
    let open = MenuItem::new_with_label("Open…").unwrap();
    let close = MenuItem::new_with_label("Close").unwrap();
    for item in [
        &open,
        &SeparatorMenuItem::new().unwrap().menu_item(),
        &close,
    ] {
        menu.shell().append(item).unwrap();
        item.widget().show_all().unwrap();
    }
    (menu, open, close)
}

fn with_style(win: &Window, menu: &Menu, theme: Theme, body: impl FnOnce()) {
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    for w in std::iter::once(menu.widget()).chain(menu.shell().items().iter().map(MenuItem::widget))
    {
        w.get_style_context()
            .unwrap()
            .set_screen(Some(&screen), Some(&env));
    }
    menu.widget().show_all().unwrap();
    body();
}

#[test]
fn compact_rows_respect_the_frame_and_expand_for_long_captions() {
    for theme in [Theme::light(), Theme::dark()] {
        set_theme(theme.clone());
        let win = Window::new();
        let (menu, open, close) = options(&MenuEnvironment::default());
        with_style(&win, &menu, theme, || {
            let (_, nat) = menu.widget().get_preferred_size().unwrap();
            assert_eq!(nat.width, 158);
            let frame = GdkRectangle {
                x: 0,
                y: 0,
                width: nat.width,
                height: nat.height,
            };
            menu.allocate(frame, -1).unwrap();
            let first = open.widget().allocation();
            let last = close.widget().allocation();
            assert_eq!(first.width, frame.width - 2 * (6 + 1));
            assert_eq!(last.width, first.width);
            assert!(first.height >= 32 && last.y > first.y + first.height);
            assert_eq!(last.y + last.height, nat.height - 14);
            for item in [&open, &close] {
                menu.shell().select_item(item).unwrap();
                menu.allocate(frame, -1).unwrap();
                assert_eq!(open.widget().allocation(), first);
                assert_eq!(close.widget().allocation(), last);
            }
            let long =
                MenuItem::new_with_label("Open the current document in a new window").unwrap();
            menu.shell().append(&long).unwrap();
            long.widget().show_all().unwrap();
            assert!(menu.widget().get_preferred_width().unwrap().natural > nat.width);
        });
    }
}

#[test]
fn submenu_reverses_the_arrow_slot_without_changing_caption_width() {
    use WidgetLayoutDirection::*;
    let env = MenuEnvironment::default();
    let (menu, open, close) = options(&env);
    open.set_submenu(Some(&Menu::new(&env).unwrap())).unwrap();
    for theme in [Theme::light(), Theme::dark()] {
        set_theme(theme.clone());
        with_style(&Window::new(), &menu, theme, || {
            let child = |i: &MenuItem| i.button().get_child().unwrap().widget_state().allocation();
            let layout = |dir| {
                open.widget().set_direction(Some(dir)).unwrap();
                menu.allocate(
                    GdkRectangle {
                        x: 0,
                        y: 0,
                        width: 220,
                        height: 120,
                    },
                    -1,
                )
                .unwrap();
                child(&open)
            };
            let left = layout(LeftToRight);
            let plain = child(&close);
            let right = layout(RightToLeft);
            assert_eq!(left.width, right.width);
            assert_eq!(left.x, plain.x);
            assert_eq!(right.x + right.width, plain.x + plain.width);
            assert_eq!(right.x - left.x, 20); // 12 px arrow and 8 px text gap
        });
    }
}

#[test]
#[ignore = "requires a native display, run under xvfb-run"]
fn native_menu_tracks_button_only_on_vertical_opening() {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;
    use std::time::{Duration, Instant};
    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["menu-visual-test".into()];
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut args), timeout)
            .unwrap()
    );
    let win = Window::with_environment(&runtime.window_environment()).unwrap();
    win.set_accept_focus(false);
    win.set_default_size(268, 44);
    let env = MenuEnvironment::default();
    env.set_window_environment(&runtime.window_environment());
    let (menu, _, _) = options(&env);
    let btn = MenuButton::new();
    btn.set_caption("Options").unwrap();
    btn.set_popup(Some(&menu)).unwrap();
    win.set_child(Some(&OwnedWidget::new(btn.clone()))).unwrap();
    win.widget().show_all().unwrap();
    let wait = |condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < timeout,
                "popup did not reach expected map state"
            );
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait(&|| btn.widget().get_mapped());
    for dir in [
        MenuButtonDirection::Down,
        MenuButtonDirection::Right,
        MenuButtonDirection::Up,
    ] {
        btn.set_direction(dir).unwrap();
        btn.body().button().clicked().unwrap();
        assert_eq!(btn.take_error().map(|e| e.to_string()), None);
        wait(&|| menu.widget().get_mapped());
        let width = menu.widget().allocation().width;
        let trigger = btn.widget().allocation().width;
        assert!(trigger > 200);
        if dir == MenuButtonDirection::Right {
            assert!(width < trigger, "side menu inherited trigger width");
        } else {
            assert_eq!(width, trigger);
        }
        menu.popdown().unwrap();
        wait(&|| !menu.widget().get_mapped());
    }
}

#[test]
fn shortcut_keys_share_a_column_and_preserve_their_binding() {
    use hex_toolkit::accelerator::{AcceleratorLabelStyle::*, AcceleratorPolicy};
    use hex_toolkit::theme::AccentColor;

    let policy = AcceleratorPolicy::default();
    let (menu, open, close) = options(&MenuEnvironment::default());
    let a = open.accelerator_label().unwrap();
    let b = close.accelerator_label().unwrap();
    a.set_accel(policy.parse("<Control>i").unwrap()).unwrap();
    b.set_accel(policy.parse("<Control><Shift>w").unwrap()).unwrap();
    assert_eq!(a.style(), Segmented);
    let parts = |item: &MenuItem| {
        item.button().get_child().unwrap().all_children().unwrap()
            .into_iter().skip(1).map(|c| c.widget_state().allocation()).collect::<Vec<_>>()
    };
    with_style(&Window::new(), &menu, Theme::light(), || {
        let allocate = || {
            let (_, nat) = menu.widget().get_preferred_size().unwrap();
            menu.allocate(GdkRectangle { x: 0, y: 0, width: nat.width, height: nat.height }, -1).unwrap();
        };
        for style in [Segmented, AccentKey, Segmented] {
            a.set_style(style).unwrap();
            b.set_style(style).unwrap();
            allocate();
            let (first, last) = (parts(&open), parts(&close));
            assert_eq!((first.len(), last.len()), (2, 3));
            assert!(first[1].width > 0);
            assert_eq!((first[1].x, first[1].width), (last[2].x, last[2].width));
            a.set_key_accent(Some(AccentColor::TEAL)).unwrap();
            assert_eq!(a.key_accent(), Some(AccentColor::TEAL));
            assert_eq!(b.key_accent(), None);
            a.set_key_accent(None).unwrap();
            allocate();
            assert_eq!(first, parts(&open));
        }
        a.set_style(Hidden).unwrap();
        allocate();
        assert!(parts(&open).is_empty());
        a.set_style(Segmented).unwrap();
        allocate();
        assert_eq!(parts(&open).len(), 2);
        b.set_accel(policy.parse("<Control>BackSpace").unwrap()).unwrap();
        allocate();
        assert_eq!(parts(&open)[1].width, parts(&close)[1].width);
        assert!(parts(&close)[1].width > 26);
    });
}

#[test]
fn hiding_the_shortcut_keeps_the_action_live() {
    use hex_toolkit::accelerator::{AcceleratorGroup, AcceleratorLabelStyle, AcceleratorPolicy};
    use std::{cell::Cell, rc::Rc};

    let win = Window::new();
    win.widget().show().unwrap();
    let policy = AcceleratorPolicy::default();
    let group = AcceleratorGroup::new(&policy);
    win.add_accel_group(&group).unwrap();
    let env = MenuEnvironment::default();
    let key = policy.parse("<Control>o").unwrap();
    let path = "<AcceleratorLabel>/File/Open";
    env.accelerator_map().add_entry(path, key).unwrap();
    let (menu, open, _) = options(&env);
    menu.set_accel_group(Some(group)).unwrap();
    open.set_accel_path(Some(path)).unwrap();
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    open.connect_activate(move |_| seen.set(seen.get() + 1));
    let label = open.accelerator_label().unwrap();
    for style in [AcceleratorLabelStyle::Hidden, AcceleratorLabelStyle::AccentKey, AcceleratorLabelStyle::Segmented] {
        label.set_style(style).unwrap();
        assert!(win.activate_accelerator(key).unwrap());
    }
    assert_eq!(count.get(), 3);
}
