//! Module: hex_toolkit.tests.verify_v06_builder
//! Purpose: Verify GtkBuilder loading of realistic Glade-style UI files: widget trees,
//! properties, packing, models, menus and signal hookup.
//! Created: 2026-11-13
//! Architecture: External test binary; scenarios live in submodules under verify_v06_builder
//! and load the UI fixtures in verify_v06_builder/ui.

#[path = "verify_v06_builder/containers.rs"]
mod containers;

#[path = "verify_v06_builder/menus.rs"]
mod menus;

#[path = "verify_v06_builder/treeview.rs"]
mod treeview;
