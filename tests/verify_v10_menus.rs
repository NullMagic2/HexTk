//! Module: hex_toolkit.tests.verify_v10_menus
//! Purpose: Verify menus, popovers, menu buttons and combo boxes against GTK 3.24 on Xvfb.
//! Created: 2026-11-13
//! Architecture: External scenarios drive the public crate API. The harness opens a real X
//! display per test; submodules group menu item, shell, native popup, popover, menu button and
//! combo box contracts.

#[path = "verify_v10_menus/harness.rs"]
mod v10_harness;

#[path = "verify_v10_menus/smoke.rs"]
mod v10_smoke;

#[path = "verify_v10_menus/items.rs"]
mod v10_items;

#[path = "verify_v10_menus/native_caption.rs"]
mod v10_native_caption;
