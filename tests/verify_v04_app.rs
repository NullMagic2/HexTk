//! Module: hex_toolkit.tests.verify_v04_app
//! Purpose: Verify GtkApplication registration and bus-name ownership end to end.
//! Created: 2026-11-13
//! Architecture: Runs under dbus-run-session and xvfb-run; submodules share the harness.

#[path = "verify_v04_app/harness.rs"]
mod harness;

#[path = "verify_v04_app/registration.rs"]
mod v04_app_registration;
