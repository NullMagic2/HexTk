//! Shared MenuShell contract for standalone shells, popup menus and menu bars.
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::keysym::keyval_from_name;
use hex_toolkit::menu::{Menu, MenuBar, MenuEnvironment, MenuItem, MenuShell, SeparatorMenuItem};
use hex_toolkit::widget::WidgetStateFlags;
use std::cell::Cell;
use std::rc::Rc;

fn send(shell: &MenuShell, key: &str) -> bool {
    let mut ev = GdkEvent::new(GdkEventType::KeyPress);
    ev.set_payload(GdkEventPayload::Key {
        keyval: keyval_from_name(key),
        hardware_keycode: 0,
        group: 0,
        state: 0,
        time: 100,
        text: Vec::new(),
        is_modifier: false,
    })
    .unwrap();
    shell.handle_key_event(&ev).unwrap()
}

fn add(shell: &MenuShell, name: &str) -> MenuItem {
    let item = MenuItem::new_with_label(name).unwrap();
    shell.append(&item).unwrap();
    item
}

fn selected(shell: &MenuShell, expected: &MenuItem) {
    assert_eq!(shell.get_selected_item().unwrap().id(), expected.id());
    assert!(expected.is_selected());
    assert!(
        expected
            .widget()
            .get_state_flags()
            .contains(WidgetStateFlags::SELECTED)
    );
    assert_eq!(shell.items().iter().filter(|i| i.is_selected()).count(), 1);
}

#[test]
fn standalone_shell_owns_its_widget_tree_and_releases_it() {
    let shell = MenuShell::new(&MenuEnvironment::default());
    let item = add(&shell, "File");
    let weak = shell.downgrade();
    shell.widget().show_all().unwrap();
    assert!(item.widget().is_visible());
    assert!(
        shell
            .widget()
            .owned_body()
            .unwrap()
            .downcast_ref::<MenuShell>()
            .is_some()
    );
    assert!(send(&shell, "Down"));
    selected(&shell, &item);
    drop(shell);
    assert!(weak.upgrade().is_none());
    assert!(item.widget().is_destroyed());
}

#[test]
fn navigation_uses_live_rows_and_keeps_the_host_when_only_the_shell_is_retained() {
    let env = MenuEnvironment::default();
    let shells = [
        (MenuShell::new(&env), "Down", "Up"),
        (Menu::new(&env).unwrap().shell(), "Down", "Up"),
        (MenuBar::new(&env).shell(), "Right", "Left"),
    ];
    for (shell, next, previous) in shells {
        let first = add(&shell, "Open");
        shell
            .append(&SeparatorMenuItem::new().unwrap().menu_item())
            .unwrap();
        let disabled = add(&shell, "Unavailable");
        disabled.widget().set_sensitive(false).unwrap();
        let hidden = add(&shell, "Hidden");
        let middle = add(&shell, "Export");
        let last = add(&shell, "Close");
        shell.widget().show_all().unwrap();
        if let Some(menu) = shell.as_menu() {
            menu.toplevel().unwrap().widget().show_all().unwrap();
        }
        hidden.widget().set_child_visible(false).unwrap();
        assert!(send(&shell, next));
        selected(&shell, &first);
        assert!(send(&shell, next));
        selected(&shell, &middle);
        assert!(send(&shell, "Home"));
        selected(&shell, &first);
        assert!(send(&shell, previous));
        selected(&shell, &last);
        assert!(send(&shell, next));
        selected(&shell, &first);
        assert!(send(&shell, "KP_End"));
        selected(&shell, &last);
        assert!(send(&shell, "Escape"));
        assert!(!shell.is_active());
        assert!(!last.is_selected());
    }
}

#[test]
fn changes_in_row_eligibility_clear_selection_and_prevent_activation() {
    let menu = Menu::new(&MenuEnvironment::default()).unwrap();
    let shell = menu.shell();
    let row = add(&shell, "Save");
    let hits = Rc::new(Cell::new(0));
    let count = hits.clone();
    row.connect_activate(move |_| count.set(count.get() + 1));
    shell.widget().show_all().unwrap();
    menu.toplevel().unwrap().widget().show_all().unwrap();
    for change in 0..3 {
        shell.select_item(&row).unwrap();
        selected(&shell, &row);
        match change {
            0 => row.widget().set_sensitive(false).unwrap(),
            1 => row.widget().hide().unwrap(),
            _ => row.widget().set_child_visible(false).unwrap(),
        }
        assert!(shell.get_selected_item().is_none());
        assert!(!row.is_selected());
        shell.activate_item(&row, true).unwrap();
        assert_eq!(hits.get(), 0);
        row.widget().set_sensitive(true).unwrap();
        row.widget().show().unwrap();
        row.widget().set_child_visible(true).unwrap();
    }
    shell.select_first(true).unwrap();
    assert!(send(&shell, "Return"));
    assert_eq!(hits.get(), 1);
    assert!(!shell.is_active());
}

#[test]
fn selection_changed_by_a_deselect_callback_wins() {
    let bar = MenuBar::new(&MenuEnvironment::default());
    let shell = bar.shell();
    let file = add(&shell, "File");
    let edit = add(&shell, "Edit");
    let view = add(&shell, "View");
    bar.widget().show_all().unwrap();
    shell.select_item(&file).unwrap();
    let weak = shell.downgrade();
    let target = view.clone();
    let calls = Rc::new(Cell::new(0));
    let n = calls.clone();
    file.connect_deselect(move |_| {
        n.set(n.get() + 1);
        let shell = weak.upgrade().unwrap();
        assert!(shell.get_selected_item().is_none());
        shell.select_item(&target).unwrap();
    });
    shell.select_item(&edit).unwrap();
    assert_eq!(calls.get(), 1);
    selected(&shell, &view);
    shell.remove(&view).unwrap();
    assert!(!view.is_selected());
    assert!(view.parent_shell().is_none());
}

#[test]
fn movement_counts_selectable_rows_and_skips_no_op_transitions() {
    let shell = MenuBar::new(&MenuEnvironment::default()).shell();
    let first = add(&shell, "File");
    shell
        .append(&SeparatorMenuItem::new().unwrap().menu_item())
        .unwrap();
    let second = add(&shell, "Edit");
    let last = add(&shell, "View");
    shell.widget().show_all().unwrap();
    shell.select_first(true).unwrap();
    let before = shell.revision();
    shell.move_selected(0).unwrap();
    selected(&shell, &first);
    assert_eq!(shell.revision(), before);
    shell.move_selected(2).unwrap();
    selected(&shell, &last);
    shell.move_selected(-4).unwrap();
    selected(&shell, &second);
    shell.move_selected(i32::MIN).unwrap();
    selected(&shell, &last);
}

#[test]
fn focus_signal_disconnect_and_cancel_release_the_shell() {
    let shell = MenuShell::new(&MenuEnvironment::default());
    let row = add(&shell, "File");
    shell.widget().show_all().unwrap();
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    let id = shell.id();
    let handler = shell.connect_cycle_focus(move |event| {
        assert_eq!(event.shell.id(), id);
        c.set(c.get() + 1);
    });
    shell.select_first(true).unwrap();
    assert!(send(&shell, "F10"));
    assert!(shell.disconnect(handler));
    assert!(send(&shell, "F10"));
    assert_eq!(calls.get(), 1);
    assert!(send(&shell, "Escape"));
    assert!(!shell.is_active());
    assert!(!row.is_selected());
}

#[test]
#[ignore = "requires a native display, run under xvfb-run"]
fn native_file_export_cascade() {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;
    use hex_toolkit::widget_object::OwnedWidget;
    use std::time::{Duration, Instant};

    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["menu-shell-test".into()];
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut args), timeout)
            .unwrap()
    );
    let win = hex_toolkit::Window::with_environment(&runtime.window_environment()).unwrap();
    win.set_accept_focus(false); // Xvfb has no window manager to grant focus.
    win.set_default_size(600, 50);
    let env = MenuEnvironment::default();
    env.set_window_environment(&runtime.window_environment());
    env.set_popup_delay_milliseconds(0);
    let bar = MenuBar::new(&env);
    let file = Menu::new(&env).unwrap();
    let formats = Menu::new(&env).unwrap();
    let heading = add(&bar.shell(), "File");
    heading.set_submenu(Some(&file)).unwrap();
    let open = add(&file.shell(), "Open…");
    let export = add(&file.shell(), "Export as");
    export.set_submenu(Some(&formats)).unwrap();
    let png = add(&formats.shell(), "PNG image…");
    let jpeg = add(&formats.shell(), "JPEG image…");
    let hits = Rc::new(Cell::new(0));
    let count = hits.clone();
    jpeg.connect_activate(move |_| count.set(count.get() + 1));
    win.set_child(Some(&OwnedWidget::new(bar.clone()))).unwrap();
    win.widget().show_all().unwrap();
    for row in [&open, &export, &png, &jpeg] {
        row.widget().show_all().unwrap();
    }
    let wait = |what: &str, condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < timeout, "timed out waiting for {what}");
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait("menu bar", &|| heading.widget().get_mapped());
    bar.shell().select_first(true).unwrap();
    wait("File", &|| file.widget().get_mapped());
    assert!(send(&bar.shell(), "Down"));
    selected(&file.shell(), &open);
    assert!(send(&file.shell(), "Down"));
    wait("Export as", &|| formats.widget().get_mapped());
    // A submenu can be open from hover before any of its rows has focus.
    assert!(formats.shell().get_selected_item().is_none());
    assert!(send(&formats.shell(), "Escape"));
    wait("empty child dismissal", &|| !formats.widget().get_mapped());
    assert!(file.widget().get_mapped());
    selected(&file.shell(), &export);
    assert!(send(&file.shell(), "Right"));
    wait("entering Export as", &|| formats.widget().get_mapped());
    selected(&formats.shell(), &png);
    assert!(send(&formats.shell(), "Down"));
    selected(&bar.shell(), &heading);
    selected(&file.shell(), &export);
    selected(&formats.shell(), &jpeg);
    assert!(send(&formats.shell(), "Escape"));
    wait("child dismissal", &|| !formats.widget().get_mapped());
    assert!(file.widget().get_mapped());
    selected(&file.shell(), &export);
    assert_eq!(hits.get(), 0);
    assert!(send(&file.shell(), "Right"));
    wait("child reopening", &|| formats.widget().get_mapped());
    assert!(send(&formats.shell(), "Down"));
    assert!(send(&formats.shell(), "Return"));
    wait("cascade dismissal", &|| {
        !formats.widget().get_mapped() && !file.widget().get_mapped()
    });
    assert_eq!(hits.get(), 1);
    assert!(!bar.shell().is_active());
    assert!(win.get_group().get_current_grab().is_none());
}

#[test]
fn custom_shell_extends_base_selection_without_redispatch() {
    struct CustomShell(Cell<usize>);

    impl hex_toolkit::MenuShellClass for CustomShell {
        fn select_item(
            &self,
            shell: &MenuShell,
            item: &MenuItem,
        ) -> Result<(), hex_toolkit::ToolkitError> {
            self.0.set(self.0.get() + 1);
            shell.select_item_default(item)
        }
    }

    let policy = Rc::new(CustomShell(Cell::new(0)));
    let shell = MenuShell::with_class(&MenuEnvironment::default(), policy.clone());
    let first = add(&shell, "File");
    let other = MenuShell::new(&MenuEnvironment::default());
    let foreign = add(&other, "Edit");
    shell.widget().show_all().unwrap();
    shell.select_first(true).unwrap();
    shell.select_item(&first).unwrap();
    assert!(shell.select_item(&foreign).is_err());
    assert!(shell.append(&foreign).is_err());
    assert_eq!(policy.0.get(), 1);
    selected(&shell, &first);
    first.widget().destroy();
    assert!(shell.get_selected_item().is_none());
    assert!(shell.items().is_empty());
    assert!(shell.take_class_error().is_none());
}

#[test]
fn weak_handles_preserve_host_identity_without_an_ownership_cycle() {
    let env = MenuEnvironment::default();
    let shells = [
        (MenuBar::new(&env).shell(), true),
        (Menu::new(&env).unwrap().shell(), false),
    ];
    for (shell, bar) in shells {
        let weak = shell.downgrade();
        let row = add(&shell, "File");
        let retained = row.parent_shell().unwrap();
        drop(shell);
        assert_eq!(retained.as_menu_bar().is_some(), bar);
        assert_eq!(retained.as_menu().is_some(), !bar);
        assert_eq!(retained.id(), weak.upgrade().unwrap().id());
        drop(retained);
        assert!(weak.upgrade().is_none(), "leaked host, bar = {bar}");
        assert!(row.widget().is_destroyed());
    }
}
