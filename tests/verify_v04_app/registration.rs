//! Module: hex_toolkit.tests.verify_v04_app.registration
//! Purpose: Verify GApplication id rules, RequestName ownership, flags and primary startup.
//! Created: 2026-11-13
//! Architecture: Applications register on the private session bus from dbus-run-session; a
//! second connection checks ownership through the bus daemon, as another process would.

use super::harness::{QUIET, call, error_name, on_bus, path_for, pump_for, pump_until, unique_id};
use hex_toolkit::application::{
    self, Application, ApplicationError, ApplicationFlags, ApplicationRuntime,
};
use hex_toolkit::desktop_bus::BusValue;
use std::cell::Cell;
use std::rc::Rc;

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const NAME_HAS_NO_OWNER: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";

/// The daemon's current owner of name, or the error name of the failed lookup.
fn owner_of(application: &Application, name: &str) -> Result<String, String> {
    let name = name.to_owned();
    on_bus(application, move |bus| {
        let reply = call(
            bus,
            BUS,
            BUS_PATH,
            BUS,
            "GetNameOwner",
            vec![BusValue::String(name)],
        );
        match reply.body.as_slice() {
            [BusValue::String(owner)] if error_name(&reply).is_none() => Ok(owner.clone()),
            _ => Err(error_name(&reply).unwrap_or("").to_owned()),
        }
    })
}

#[test]
fn application_id_rules_follow_gio() {
    for valid in [
        "org.gtk.Test",
        "a.b",
        "org.example_app.Name-2",
        "_x.y",
        "A.B.C.D.E",
    ] {
        assert!(application::application_id_is_valid(valid), "{valid}");
    }
    let long = format!("a.{}", "b".repeat(254));
    for invalid in [
        "",
        "org",
        ".org.gtk",
        "org.gtk.",
        "org..gtk",
        "org.1gtk",
        "1org.gtk",
        "org.gtk/Test",
        "org.gtk Test",
        "org.gtk.Tést",
        ":1.42",
        long.as_str(),
    ] {
        assert!(!application::application_id_is_valid(invalid), "{invalid}");
    }
    let limit = format!("a.{}", "b".repeat(253));
    assert_eq!(limit.len(), 255);
    assert!(application::application_id_is_valid(&limit));
}

#[test]
fn constructor_accepts_none_and_rejects_invalid_ids() {
    let runtime = ApplicationRuntime::default();
    let anonymous = Application::new(None, &runtime).expect("anonymous application");
    assert_eq!(anonymous.application_id(), None);
    assert!(!anonymous.is_registered());
    assert!(!anonymous.is_started());
    assert_eq!(anonymous.get_flags(), ApplicationFlags::NONE);
    assert_eq!(anonymous.get_resource_base_path(), None);
    for invalid in ["", "noperiod", "org..x", "org.9x"] {
        assert!(matches!(
            Application::new(Some(invalid), &runtime),
            Err(ApplicationError::InvalidName)
        ));
    }
    let named = Application::new(Some("org.hexverify.Named"), &runtime).expect("named");
    assert_eq!(named.application_id(), Some("org.hexverify.Named"));
    assert_eq!(
        named.get_resource_base_path().as_deref(),
        Some("/org/hexverify/Named")
    );
    assert!(named.get_windows().is_empty());
    assert!(named.get_active_window().is_none());
    assert!(named.get_app_menu().is_none());
    assert!(named.get_menubar().is_none());
    drop(named);
    drop(anonymous);
}

#[test]
fn object_path_maps_dots_and_dashes() {
    assert_eq!(
        application::application_object_path(Some("org.gtk.my-app")),
        "/org/gtk/my_app"
    );
    assert_eq!(
        application::application_object_path(None),
        "/org/gtk/Application/anonymous"
    );
}

#[test]
fn primary_registration_owns_the_name_and_runs_startup_once() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("Primary");
    let application = Application::new(Some(&id), &runtime).expect("application");
    let startups = Rc::new(Cell::new(0));
    let counter = startups.clone();
    application.connect_startup(move |_| counter.set(counter.get() + 1));
    assert!(matches!(
        application.activate(),
        Err(ApplicationError::NotStarted)
    ));
    application.register().expect("register");
    assert!(application.is_registered());
    assert!(!application.is_remote());
    assert!(application.is_started());
    assert_eq!(startups.get(), 1);
    application.register().expect("second register is a no-op");
    application.startup();
    assert_eq!(startups.get(), 1);
    assert!(application.take_error().is_none());
    assert_eq!(
        application.get_dbus_object_path().as_deref(),
        Some(path_for(&id).as_str())
    );
    let unique = application.get_dbus_unique_name().expect("unique name");
    assert!(unique.starts_with(':'));
    assert_eq!(owner_of(&application, &id), Ok(unique));
    let flags = application.set_flags(ApplicationFlags::NON_UNIQUE);
    assert!(matches!(flags, Err(ApplicationError::StaleOperation)));
    assert_eq!(application.get_flags(), ApplicationFlags::NONE);

    let observer = Application::new(None, &ApplicationRuntime::default()).expect("observer");
    drop(application);
    let start = std::time::Instant::now();
    let released = loop {
        let owner = owner_of(&observer, &id);
        if owner == Err(NAME_HAS_NO_OWNER.to_owned()) {
            break true;
        }
        if start.elapsed() > super::harness::DEADLINE {
            break false;
        }
        pump_for(&observer, QUIET);
    };
    assert!(released, "dropping the application releases its bus name");
}

#[test]
fn non_unique_application_does_not_request_its_name() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("NonUnique");
    let application = Application::with_flags(Some(&id), ApplicationFlags::NON_UNIQUE, &runtime)
        .expect("application");
    application.register().expect("register");
    assert!(!application.is_remote());
    assert!(application.is_started());
    assert_eq!(
        owner_of(&application, &id),
        Err(NAME_HAS_NO_OWNER.to_owned())
    );
    let unique = application.get_dbus_unique_name().expect("unique name");
    let path = path_for(&id);
    let reply = on_bus(&application, move |bus| {
        call(bus, &unique, &path, "org.gtk.Actions", "List", Vec::new())
    });
    assert!(error_name(&reply).is_none(), "{reply:?}");
    let second = Application::with_flags(Some(&id), ApplicationFlags::NON_UNIQUE, &runtime)
        .expect("second instance");
    second.register().expect("second register");
    assert!(!second.is_remote(), "non-unique instances are all primary");
}

#[test]
fn anonymous_application_registers_at_the_anonymous_path() {
    let runtime = ApplicationRuntime::default();
    let application = Application::new(None, &runtime).expect("application");
    application.register().expect("register");
    assert!(!application.is_remote());
    assert_eq!(
        application.get_dbus_object_path().as_deref(),
        Some("/org/gtk/Application/anonymous")
    );
    let unique = application.get_dbus_unique_name().expect("unique");
    let reply = on_bus(&application, move |bus| {
        call(
            bus,
            &unique,
            "/org/gtk/Application/anonymous",
            "org.freedesktop.DBus.Peer",
            "Ping",
            Vec::new(),
        )
    });
    assert!(error_name(&reply).is_none());
}

#[test]
fn set_flags_before_registration_notifies_once() {
    let runtime = ApplicationRuntime::default();
    let application = Application::new(Some(&unique_id("Flags")), &runtime).expect("app");
    let notified = Rc::new(Cell::new(0));
    let counter = notified.clone();
    application.connect_changed(move |name| {
        if *name == "flags" {
            counter.set(counter.get() + 1);
        }
    });
    let flags = ApplicationFlags::HANDLES_OPEN.union(ApplicationFlags::NON_UNIQUE);
    application.set_flags(flags).expect("set flags");
    application.set_flags(flags).expect("same flags");
    assert_eq!(notified.get(), 1);
    assert_eq!(application.get_flags(), flags);
    assert!(flags.contains(ApplicationFlags::HANDLES_OPEN));
    assert!(!flags.contains(ApplicationFlags::IS_SERVICE));
    assert_eq!(ApplicationFlags::HANDLES_COMMAND_LINE.bits(), 8);
    assert_eq!(ApplicationFlags::REPLACE.bits(), 256);
}

#[test]
fn replacement_hands_the_name_over_and_name_lost_quits() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("Replace");
    let first = Application::with_flags(Some(&id), ApplicationFlags::ALLOW_REPLACEMENT, &runtime)
        .expect("first");
    first.register().expect("first registers");
    assert!(!first.is_remote());
    let second =
        Application::with_flags(Some(&id), ApplicationFlags::REPLACE, &runtime).expect("second");
    second.register().expect("second registers");
    assert!(
        !second.is_remote(),
        "REPLACE takes over an ALLOW_REPLACEMENT owner"
    );
    assert!(pump_until(&first, || first.quit_requested()));
    assert_eq!(
        owner_of(&second, &id),
        Ok(second.get_dbus_unique_name().expect("unique"))
    );
}

#[test]
fn name_lost_handler_returning_true_keeps_running() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("Keep");
    let first = Application::with_flags(Some(&id), ApplicationFlags::ALLOW_REPLACEMENT, &runtime)
        .expect("first");
    let lost = Rc::new(Cell::new(0));
    let counter = lost.clone();
    first.connect_name_lost(move |_| {
        counter.set(counter.get() + 1);
        true
    });
    first.register().expect("first registers");
    let second =
        Application::with_flags(Some(&id), ApplicationFlags::REPLACE, &runtime).expect("second");
    second.register().expect("second registers");
    assert!(pump_until(&first, || lost.get() == 1));
    pump_for(&first, QUIET);
    assert!(!first.quit_requested());
    assert_eq!(lost.get(), 1);
}

#[test]
fn replace_without_permission_becomes_remote() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("NoReplace");
    let first = Application::new(Some(&id), &runtime).expect("first");
    first.register().expect("first registers");
    let unique = first.get_dbus_unique_name().expect("unique");
    let thread_id = id.clone();
    let handle = std::thread::spawn(move || {
        let runtime = ApplicationRuntime::default();
        let second = Application::with_flags(Some(&thread_id), ApplicationFlags::REPLACE, &runtime)
            .expect("second");
        second.register().expect("second registers");
        (second.is_remote(), second.is_started())
    });
    assert!(pump_until(&first, || handle.is_finished()));
    assert_eq!(handle.join().expect("second thread"), (true, false));
    assert_eq!(owner_of(&first, &id), Ok(unique));
    assert!(!first.quit_requested());
}

#[test]
fn service_registration_fails_when_the_name_is_taken() {
    let runtime = ApplicationRuntime::default();
    let id = unique_id("Service");
    let first = Application::new(Some(&id), &runtime).expect("first");
    first.register().expect("first registers");
    let service = Application::with_flags(Some(&id), ApplicationFlags::IS_SERVICE, &runtime)
        .expect("service");
    assert!(service.register().is_err());
    assert!(!service.is_registered());
    assert!(!service.is_started());
}

#[test]
fn gtk_version_functions_match_the_declared_revision() {
    assert_eq!(application::get_major_version(), 3);
    assert_eq!(application::get_minor_version(), 24);
    assert_eq!(application::get_micro_version(), 52);
    assert_eq!(application::get_binary_age(), 2452);
    assert!(application::get_interface_age() <= application::get_micro_version());
    assert_eq!(application::check_version(3, 24, 52), None);
    assert_eq!(application::check_version(3, 0, 0), None);
    assert_eq!(application::check_version(3, 10, 4), None);
    assert_eq!(
        application::check_version(3, 24, 53),
        Some("GTK+ version too old (micro mismatch)")
    );
    assert_eq!(
        application::check_version(3, 25, 0),
        Some("GTK+ version too old (micro mismatch)")
    );
    assert_eq!(
        application::check_version(4, 0, 0),
        Some("GTK+ version too old (major mismatch)")
    );
    assert_eq!(
        application::check_version(2, 99, 99),
        Some("GTK+ version too new (major mismatch)")
    );
    assert!(application::check_version(3, u32::MAX, u32::MAX).is_some());
}

#[test]
fn debug_flags_are_scoped_to_the_runtime() {
    let runtime = ApplicationRuntime::default();
    let other = ApplicationRuntime::default();
    assert_eq!(application::get_debug_flags(&runtime), 0);
    application::set_debug_flags(&runtime, 0x24);
    assert_eq!(application::get_debug_flags(&runtime), 0x24);
    assert_eq!(runtime.get_debug_flags(), 0x24);
    assert_eq!(application::get_debug_flags(&other), 0);
    application::set_debug_flags(&runtime, u32::MAX);
    assert_eq!(runtime.get_debug_flags(), u32::MAX);
    application::set_debug_flags(&runtime, 0);
    assert_eq!(runtime.get_debug_flags(), 0);
}
