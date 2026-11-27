//! Module: hex_toolkit.tests.verify_v02_window
//! Purpose: Verify GtkWindow, dialogs, HeaderBar and Assistant behavior on a real X server.
//! Created: 2026-11-13
//! Architecture: External test binary of the v02-window verification wave; submodules own one
//! area each and share the native Xvfb fixture and xprop probes in the support module.

#[path = "verify_v02_window/support.rs"]
mod support;

#[path = "verify_v02_window/native.rs"]
mod v02_window_native;
