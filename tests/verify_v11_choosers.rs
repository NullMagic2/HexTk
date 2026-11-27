//! Module: hex_toolkit.tests.verify_v11_choosers
//! Purpose: Verify chooser dialogs, places, application choosers, recent files and URI launching.
//! Created: 2026-11-13
//! Architecture: External acceptance tests that build XDG fixtures inside the isolated scratch
//! HOME and drive the public chooser API, its worker folder reads and MainContext turns.

#[path = "verify_v11_choosers/common.rs"]
mod common;

#[path = "verify_v11_choosers/file_chooser.rs"]
mod v11_file_chooser;
