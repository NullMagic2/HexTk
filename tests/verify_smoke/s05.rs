//! Module: hex_toolkit.tests.verify_smoke.s05
//! Purpose: Group the fifth smoke batch (ranges, scrolling, stacks, search, spin and switch
//! controls, status widgets, settings, style values, selection targets, text and recent files).
//! Created: 2026-11-16
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s05::<group>::<test>.

#[path = "s05/scrolling.rs"]
mod scrolling;

#[path = "s05/ranges.rs"]
mod ranges;

#[path = "s05/stacks.rs"]
mod stacks;

#[path = "s05/controls.rs"]
mod controls;

#[path = "s05/settings.rs"]
mod settings;

#[path = "s05/status_icon.rs"]
mod status_icon;

#[path = "s05/styles.rs"]
mod styles;

#[path = "s05/text.rs"]
mod text;

#[path = "s05/recent.rs"]
mod recent;
