//! Module: hex_toolkit.tests.verify_v09_entry
//! Purpose: Verify Entry key editing driven by real X11 input under Xvfb.
//! Created: 2026-11-13
//! Architecture: External scenarios use only the public crate API; the native submodule
//! realizes a toplevel Window with an Entry and types through XTEST.

#[path = "verify_v09_entry/native.rs"]
mod native;
