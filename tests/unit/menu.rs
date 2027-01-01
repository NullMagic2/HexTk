use super::*;
use crate::context::{EventRuntime, MainContext};
use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GDK_BUTTON_PRIMARY};

#[test]
#[ignore = "requires a native display (e.g. xvfb-run)"]
fn refreshed_combo_rows_use_the_existing_menu_bin() {
    use crate::application::ApplicationRuntime;
    use crate::toolkit_init::GtkInitialization;
    use std::time::{Duration, Instant};

    let manager = crate::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["combo-test".into()];
    let check = init.init_check(&mut args);
    assert!(runtime.context().wait_future(check, timeout).unwrap());
    let window = crate::Window::with_environment(&runtime.window_environment()).unwrap();
    let combo = crate::combo_box::ComboBoxText::new().unwrap();
    combo.append_text("Old").unwrap();
    window.add_child(&OwnedWidget::new(combo.clone())).unwrap();
    window.widget().show_all().unwrap();
    let wait_for = |ready: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < timeout);
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait_for(&|| combo.widget().get_mapped());
    let menu = combo.combo_box().popup_menu().unwrap();
    combo.combo_box().popup().unwrap();
    wait_for(&|| menu.widget().get_realized());
    combo.combo_box().popdown().unwrap();
    wait_for(&|| !menu.widget().get_mapped());

    combo.remove_all();
    combo.append_text("First").unwrap();
    combo.append_text("Second").unwrap();
    let native = menu.native_ready().unwrap();
    let rows = menu.shell().items();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let parent = row.widget().get_parent_window().unwrap().unwrap();
        assert!(parent.shares_object_with(&native.bin.window));
    }
}

#[test]
fn combo_popup_grabs_parent_input_until_dismissed() {
    let parent = crate::window::Window::new();
    let combo = crate::combo_box::ComboBoxText::new().unwrap();
    combo.append_text("Off").unwrap();
    combo.append_text("Automatic").unwrap();
    combo.set_active(Some(1)).unwrap();
    parent.add_child(&OwnedWidget::new(combo.clone())).unwrap();
    parent.widget().show_all().unwrap();

    let menu = combo.combo_box().popup_menu().unwrap();
    let popup = menu.toplevel().unwrap();
    let original = popup.get_group();
    popup.set_transient_for(Some(&parent)).unwrap();
    menu.widget().show_all().unwrap();
    menu.shell().select_first(false).unwrap();
    let grab = parent.get_group().get_current_grab().unwrap();
    assert!(grab.widget_state().shares_state_with(&menu.widget()));

    menu.shell().cancel().unwrap();
    assert!(parent.get_group().get_current_grab().is_none());
    assert_eq!(combo.combo_box().get_active().unwrap(), Some(1));
    popup.set_transient_for(None).unwrap();
    assert!(popup.get_group().same_group(&original));
}

#[test]
fn outside_press_dismisses_nested_menu_without_waiting_for_release() {
    let env = MenuEnvironment::default();
    let bar = MenuBar::new(&env);
    let file = Menu::new(&env).unwrap();
    let recent = Menu::new(&env).unwrap();

    // Attach after selection so this headless test needs no popup timer.
    for (shell, label, submenu) in [
        (bar.shell(), "File", Some(&file)),
        (file.shell(), "Recent Files", Some(&recent)),
        (recent.shell(), "example.txt", None),
    ] {
        let item = MenuItem::new_with_label(label).unwrap();
        shell.append(&item).unwrap();
        shell.widget().show_all().unwrap();
        shell.select_item(&item).unwrap();
        if let Some(menu) = submenu {
            item.set_submenu(Some(menu)).unwrap();
            menu.shell().set_popup_parent(Some(&shell)).unwrap();
        }
    }

    let runtime = EventRuntime::new(MainContext::new());
    let outside = Button::new("Outside");
    let mut press = GdkEvent::new(GdkEventType::ButtonPress);
    press.set_payload(GdkEventPayload::Button {
        pointer: Default::default(),
        button: GDK_BUTTON_PRIMARY,
    }).unwrap();
    let _scope = bar.widget().scope_event_runtime(&runtime).unwrap();
    runtime.with_current_event(&outside.widget(), &press, || {
        assert!(recent.shell().handle_button_press(&press).unwrap());
    }).unwrap();

    for shell in [bar.shell(), file.shell(), recent.shell()] {
        assert!(!shell.is_active());
        assert!(shell.get_selected_item().is_none());
    }
    assert!(!file.widget().is_visible());
    assert!(!recent.widget().is_visible());
}

#[test]
fn nested_submenu_escape_left_rtl_and_arrow_release_guard() {
    let env = MenuEnvironment::default();
    env.set_popup_delay_milliseconds(0);
    let bar = MenuBar::new(&env);
    let file = Menu::new(&env).unwrap();
    let recent = Menu::new(&env).unwrap();

    let file_h = MenuItem::new_with_label("File").unwrap();
    let recent_h = MenuItem::new_with_label("Recent files").unwrap();
    let doc1 = MenuItem::new_with_label("Draft 03.txt").unwrap();
    let hits = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let h = hits.clone();
    doc1.connect_activate(move |_| h.set(h.get() + 1));

    bar.shell().append(&file_h).unwrap();
    file.shell().append(&recent_h).unwrap();
    recent.shell().append(&doc1).unwrap();
    for s in [bar.shell(), file.shell(), recent.shell()] { s.widget().show_all().unwrap(); }
    if let Some(t) = file.toplevel() { t.widget().show_all().unwrap(); }
    if let Some(t) = recent.toplevel() { t.widget().show_all().unwrap(); }

    // Select before attaching submenus so this headless unit test needs no native display.
    bar.shell().select_item(&file_h).unwrap();
    file_h.set_submenu(Some(&file)).unwrap();
    file.shell().set_popup_parent(Some(&bar.shell())).unwrap();
    file.shell().select_item(&recent_h).unwrap();
    recent_h.set_submenu(Some(&recent)).unwrap();
    recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
    recent.widget().set_visible(true).unwrap();
    recent.widget().set_mapped(true).unwrap();
    recent.shell().select_item(&doc1).unwrap();
    assert!(recent_h.submenu_is_mapped());

    let key_press = |name: &str| {
        let mut ev = GdkEvent::new(GdkEventType::KeyPress);
        ev.set_payload(GdkEventPayload::Key {
            keyval: crate::keysym::keyval_from_name(name),
            hardware_keycode: 0, group: 0, state: 0, time: 100, text: Vec::new(), is_modifier: false,
        }).unwrap();
        ev
    };

    // First Escape closes ONLY child submenu and restores arrow while keeping File active.
    assert!(recent.shell().handle_key_event(&key_press("Escape")).unwrap());
    assert!(!recent.widget().is_visible());
    assert!(!recent_h.submenu_is_mapped());
    assert!(bar.shell().is_active());
    assert_eq!(file.shell().get_selected_item().unwrap().id(), recent_h.id());

    // Left in LTR closes child submenu.
    recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
    recent.widget().set_visible(true).unwrap();
    recent.widget().set_mapped(true).unwrap();
    recent.shell().select_item(&doc1).unwrap();
    assert!(recent.shell().handle_key_event(&key_press("Left")).unwrap());
    assert!(!recent.widget().is_visible());

    // Right in RTL closes child submenu.
    recent.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
    recent.widget().set_visible(true).unwrap();
    recent.widget().set_mapped(true).unwrap();
    recent.shell().select_item(&doc1).unwrap();
    assert!(recent.shell().handle_key_event(&key_press("Right")).unwrap());
    assert!(!recent.widget().is_visible());

    // Second Escape dismisses File and deactivates MenuBar.
    assert!(file.shell().handle_key_event(&key_press("Escape")).unwrap());
    assert!(!bar.shell().is_active());

    // Press on parent submenu item must not activate first child on immediate release.
    file_h.set_submenu(None).unwrap();
    recent_h.set_submenu(None).unwrap();
    bar.shell().select_item(&file_h).unwrap();
    file_h.set_submenu(Some(&file)).unwrap();
    file.shell().set_popup_parent(Some(&bar.shell())).unwrap();
    file.shell().select_item(&recent_h).unwrap();
    recent_h.set_submenu(Some(&recent)).unwrap();
    recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
    // Model a successful popup without requiring a native display.
    recent.widget().set_visible(true).unwrap();
    recent.widget().set_mapped(true).unwrap();
    recent.shell().select_item(&doc1).unwrap();
    file.shell().0.pointer.set(MenuPointerState {
        button: GDK_BUTTON_PRIMARY, activation_time: 100, activated_submenu: true,
    });
    let rt = EventRuntime::new(MainContext::new());
    let _scope = bar.widget().scope_event_runtime(&rt).unwrap();
    let send = |kind, time| {
        let mut event = GdkEvent::new(kind);
        event.set_payload(GdkEventPayload::Button {
            pointer: crate::gdk_event::GdkPointerEvent { time, ..Default::default() },
            button: GDK_BUTTON_PRIMARY,
        }).unwrap();
        rt.with_current_event(&doc1.widget(), &event, || {
            recent.shell().deliver_menu_event(&event)
        }).unwrap().unwrap();
    };
    send(GdkEventType::ButtonRelease, 120);
    assert_eq!(hits.get(), 0, "release over overlapping first child must not fire activate");
    send(GdkEventType::ButtonPress, 150);
    send(GdkEventType::ButtonRelease, 170);
    assert_eq!(hits.get(), 1, "a direct click must still activate the child");
}
