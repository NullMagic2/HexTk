//! Module: hex_toolkit.tests.verify_v03_xembed
//! Purpose: Verify GtkPlug, GtkSocket, GtkStatusIcon and the tray worker on a real X server.
//! Created: 2026-11-13
//! Architecture: Each submodule drives the public API against Xvfb and the session bus that
//! the isolated test command provides; the harness owns display, environment and event pumping.

#[path = "verify_v03_xembed/harness.rs"]
mod v03_harness;

#[path = "verify_v03_xembed/plug_local.rs"]
mod v03_plug_local;
