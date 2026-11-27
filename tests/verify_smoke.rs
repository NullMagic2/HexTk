//! Module: hex_toolkit.tests.verify_smoke
//! Purpose: Run broad, shallow class smoke tests for classes without other test evidence.
//! Created: 2026-11-13
//! Architecture: One binary shared by smoke batches; each batch owns one submodule whose name
//! starts with its batch prefix, and every batch reuses the shared fixture module.

#[path = "verify_smoke/fixture.rs"]
mod fixture;

#[path = "verify_smoke/s01.rs"]
mod smoke_s01;

#[path = "verify_smoke/s02.rs"]
mod smoke_s02;

#[path = "verify_smoke/s03.rs"]
mod smoke_s03;

#[path = "verify_smoke/s04.rs"]
mod smoke_s04;

#[path = "verify_smoke/s05.rs"]
mod smoke_s05;

#[path = "verify_smoke/s06.rs"]
mod smoke_s06;

#[path = "verify_smoke/fixes.rs"]
mod fixes;

#[path = "verify_smoke/fixes/buttons.rs"]
mod smoke_fix_buttons;

#[path = "verify_smoke/fixes/fonts.rs"]
mod smoke_fix_fonts;

#[path = "verify_smoke/fixes/trees.rs"]
mod smoke_fix_trees;

#[path = "verify_smoke/fixes/removal.rs"]
mod smoke_fix_removal;

#[path = "verify_smoke/fixes/menus.rs"]
mod smoke_fix_menus;

#[path = "verify_smoke/fixes/adds.rs"]
mod smoke_fix_adds;

#[path = "verify_smoke/fixes/text.rs"]
mod smoke_fix_text;

#[path = "verify_smoke/fixes/props.rs"]
mod smoke_fix_props;

#[path = "verify_smoke/fixes/visibility.rs"]
mod smoke_fix_visibility;

#[path = "verify_smoke/fixes/entry.rs"]
mod smoke_fix_entry;

#[path = "verify_smoke/fixes/glyphs.rs"]
mod smoke_fix_glyphs;

#[path = "verify_smoke/fixes/coords.rs"]
mod smoke_fix_coords;
