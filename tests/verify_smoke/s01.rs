//! Module: hex_toolkit.tests.verify_smoke.s01
//! Purpose: Group the first smoke batch (about dialog through cell renderers) by area.
//! Created: 2026-11-13
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s01::<group>::<test>.

#[path = "s01/accessibility.rs"]
mod accessibility;

#[path = "s01/accelerators.rs"]
mod accelerators;

#[path = "s01/actions.rs"]
mod actions;

#[path = "s01/cells.rs"]
mod cells;

#[path = "s01/dialogs.rs"]
mod dialogs;

#[path = "s01/widgets.rs"]
mod widgets;
