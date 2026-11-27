//! Module: hex_toolkit.tests.verify_smoke.s03
//! Purpose: Group the third smoke batch (GDK display objects, gestures, grids, icons) by area.
//! Created: 2026-11-16
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s03::<group>::<test>.

#[path = "s03/containers.rs"]
mod containers;

#[path = "s03/icons.rs"]
mod icons;

#[path = "s03/icon_view.rs"]
mod icon_view;

#[path = "s03/gestures.rs"]
mod gestures;

#[path = "s03/display.rs"]
mod display;

#[path = "s03/devices.rs"]
mod devices;

#[path = "s03/gdk_misc.rs"]
mod gdk_misc;
