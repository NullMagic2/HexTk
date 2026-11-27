//! Module: hex_toolkit.tests.verify_smoke.s04
//! Purpose: Group the fourth smoke batch (panes, lists, notebooks, popovers, menus, controls,
//! printing and the deprecated style classes) by area.
//! Created: 2026-11-16
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s04::<group>::<test>.

#[path = "s04/containers.rs"]
mod containers;

#[path = "s04/list_box.rs"]
mod list_box;

#[path = "s04/notebook.rs"]
mod notebook;

#[path = "s04/popovers.rs"]
mod popovers;

#[path = "s04/controls.rs"]
mod controls;

#[path = "s04/places.rs"]
mod places;

#[path = "s04/printing.rs"]
mod printing;

#[path = "s04/styles.rs"]
mod styles;
