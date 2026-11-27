//! Module: hex_toolkit.tests.verify_smoke.s02
//! Purpose: Group the second smoke batch (cell renderers through font choosers) by area.
//! Created: 2026-11-16
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s02::<group>::<test>.

#[path = "s02/cells.rs"]
mod cells;

#[path = "s02/colors.rs"]
mod colors;

#[path = "s02/combos.rs"]
mod combos;

#[path = "s02/containers.rs"]
mod containers;

#[path = "s02/dialogs.rs"]
mod dialogs;

#[path = "s02/inputs.rs"]
mod inputs;

#[path = "s02/fonts.rs"]
mod fonts;
