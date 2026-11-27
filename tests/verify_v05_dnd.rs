//! Module: hex_toolkit.tests.verify_v05_dnd
//! Purpose: Verify clipboard, selections and drag-and-drop against a real X server.
//! Created: 2026-11-13
//! Architecture: Each submodule drives the public crate API over Xvfb connections; the shared
//! fixture opens independent native displays and bounds every wait with a timeout.

#[path = "verify_v05_dnd/fixture.rs"]
mod fixture;

#[path = "verify_v05_dnd/clipboard.rs"]
mod v05_clipboard;
