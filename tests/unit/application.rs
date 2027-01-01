use super::*;
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn application_run_auto_initializes_gtk_even_without_display() {
    let manager = crate::gdk_desktop::GdkNativeDisplayManager::new();
    manager.program().set_allowed_backends("none").unwrap();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let app = Application::new(None, &runtime).unwrap();

    let activated = Rc::new(Cell::new(false));
    let initialized_during_activate = Rc::new(Cell::new(false));
    let app_clone = app.clone();
    let runtime_clone = runtime.clone();
    let activated_clone = activated.clone();
    let init_flag = initialized_during_activate.clone();
    app.connect_activate(move |_| {
        activated_clone.set(true);
        init_flag.set(
            crate::toolkit_init::GtkInitialization::new(&runtime_clone).is_initialized(),
        );
        app_clone.quit();
    });

    let status = app.run(&["hextk-test-app".to_owned()]).unwrap();
    assert_eq!(status, 0);
    assert!(activated.get());
    assert!(initialized_during_activate.get());
    assert!(crate::toolkit_init::GtkInitialization::new(&runtime).is_initialized());
}

#[test]
fn application_run_reuses_existing_gtk_initialization() {
    let manager = crate::gdk_desktop::GdkNativeDisplayManager::new();
    manager.program().set_allowed_backends("none").unwrap();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = crate::toolkit_init::GtkInitialization::new(&runtime);
    let mut args = vec!["hextk-preinit".to_owned()];
    let parsed = runtime
        .context()
        .wait_future(init.parse_args(&mut args), std::time::Duration::from_secs(5))
        .unwrap();
    assert!(parsed);
    assert!(init.is_initialized());

    let app = Application::new(None, &runtime).unwrap();
    let app_clone = app.clone();
    app.connect_activate(move |_| {
        app_clone.quit();
    });
    let status = app.run(&["hextk-preinit".to_owned()]).unwrap();
    assert_eq!(status, 0);
    assert!(init.is_initialized());
}
